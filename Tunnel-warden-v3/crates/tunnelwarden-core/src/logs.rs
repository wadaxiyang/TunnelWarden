//! Bounded structured application logs. Never accepts credential payloads.
use crate::dto::{LogEntry, LogFilter};
use crate::journal::Journal;
use std::{
    collections::{BTreeMap, HashSet, VecDeque},
    path::PathBuf,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::sync::broadcast;
use tracing::{
    Subscriber,
    field::{Field, Visit},
};
use tracing_subscriber::{
    Layer,
    layer::{Context, SubscriberExt},
    registry::LookupSpan,
};
use uuid::Uuid;
pub struct LogBook {
    state: Mutex<LogState>,
    events: broadcast::Sender<LogEntry>,
    session_id: String,
}
struct LogState {
    entries: VecDeque<LogEntry>,
    journal: Option<Journal>,
    repeated: u64,
    last_emitted: Instant,
}
impl Default for LogBook {
    fn default() -> Self {
        let (events, _) = broadcast::channel(256);
        Self {
            state: Mutex::new(LogState {
                entries: VecDeque::new(),
                journal: None,
                repeated: 0,
                last_emitted: Instant::now(),
            }),
            events,
            session_id: Uuid::new_v4().to_string(),
        }
    }
}
impl LogBook {
    pub fn open(path: PathBuf) -> Self {
        let book = Self::default();
        let journal = Journal::open(path);
        let (history, _) = journal.read();
        let mut state = book.state.lock().unwrap_or_else(|e| e.into_inner());
        state.entries = history
            .into_iter()
            .rev()
            .take(1000)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        state.journal = Some(journal);
        drop(state);
        book
    }
    pub fn session_id(&self) -> &str {
        &self.session_id
    }

    pub fn push(&self, level: &str, tunnel_id: Option<Uuid>, message: impl Into<String>) {
        self.record(
            level,
            tunnel_id,
            "application",
            message.into(),
            BTreeMap::new(),
        );
    }
    fn record(
        &self,
        level: &str,
        tunnel_id: Option<Uuid>,
        source: &str,
        message: String,
        fields: BTreeMap<String, String>,
    ) {
        let entry = LogEntry {
            id: Uuid::new_v4(),
            timestamp: chrono::Utc::now().to_rfc3339(),
            level: level.into(),
            tunnel_id,
            message: sanitize(&message),
            session_id: self.session_id.clone(),
            source: source.to_string(),
            fields: fields
                .into_iter()
                .take(24)
                .map(|(k, v)| {
                    let value = if [
                        "password",
                        "secret",
                        "token",
                        "private_key",
                        "key_material",
                        "private_pem",
                    ]
                    .iter()
                    .any(|s| k.to_ascii_lowercase().contains(s))
                    {
                        "[REDACTED]".into()
                    } else {
                        sanitize(&v)
                    };
                    (k, value)
                })
                .collect(),
        };
        let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        if state.entries.back().is_some_and(|last| {
            last.session_id == entry.session_id
                && last.level == entry.level
                && last.tunnel_id == entry.tunnel_id
                && last.source == entry.source
                && last.message == entry.message
                && stable_fields(&last.fields).eq(stable_fields(&entry.fields))
        }) && state.last_emitted.elapsed() < Duration::from_secs(30)
        {
            state.repeated += 1;
            return;
        }
        self.flush_repeated(&mut state);
        self.append(&mut state, entry);
    }
    fn append(&self, state: &mut LogState, entry: LogEntry) {
        if let Some(journal) = state.journal.as_mut() {
            journal.append(&entry);
        }
        if state.entries.len() == 1000 {
            state.entries.pop_front();
        }
        state.entries.push_back(entry.clone());
        state.last_emitted = Instant::now();
        let _ = self.events.send(entry);
    }
    fn flush_repeated(&self, state: &mut LogState) {
        if state.repeated == 0 {
            return;
        }
        if let Some(mut summary) = state.entries.back().cloned() {
            summary.id = Uuid::new_v4();
            summary.timestamp = chrono::Utc::now().to_rfc3339();
            summary
                .fields
                .insert("suppressed_repeats".into(), state.repeated.to_string());
            summary.message = format!(
                "{} (repeated {} additional times)",
                summary.message, state.repeated
            );
            self.append(state, summary);
        }
        state.repeated = 0;
    }
    /// Export the bounded disk history, including prior process sessions and
    /// in-memory records if disk writes failed. Report partial records explicitly.
    pub fn archive(&self) -> (Vec<LogEntry>, Vec<String>) {
        let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        self.flush_repeated(&mut state);
        let (mut entries, mut issues) = state
            .journal
            .as_ref()
            .map(Journal::read)
            .unwrap_or_default();
        if let Some(error) = state.journal.as_ref().and_then(|j| j.error.as_ref()) {
            issues.push(format!("Journal write failure: {error}"));
        }
        let mut seen: HashSet<_> = entries.iter().map(|e| e.id).collect();
        entries.extend(state.entries.iter().filter(|e| seen.insert(e.id)).cloned());
        (entries, issues)
    }
    pub fn get(&self, filter: Option<LogFilter>) -> Vec<LogEntry> {
        let filter = filter.unwrap_or_default();
        self.state
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .entries
            .iter()
            .filter(|e| {
                filter.tunnel_id.is_none_or(|id| e.tunnel_id == Some(id))
                    && filter.level.as_ref().is_none_or(|l| *l == e.level)
            })
            .cloned()
            .collect()
    }
    pub fn subscribe(&self) -> broadcast::Receiver<LogEntry> {
        self.events.subscribe()
    }
}

fn stable_fields(fields: &BTreeMap<String, String>) -> impl Iterator<Item = (&String, &String)> {
    fields
        .iter()
        .filter(|(key, _)| !matches!(key.as_str(), "task_id" | "elapsed_ms"))
}

fn sanitize(text: &str) -> String {
    // Redact BEFORE truncation so multiline keys cannot be split past a matcher.
    let text = crate::session_redact::redact_command(text);
    if text.len() <= 2048 {
        return text;
    }
    let mut end = 2048;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{} [truncated]", &text[..end])
}

/// Application-specific bridge; Oryxis already emits the underlying events.
/// Do not enable wire/packet tracing: credentials and payloads are never needed.
pub struct DiagnosticLayer(pub Arc<LogBook>);
#[derive(Default, Clone)]
struct Fields(BTreeMap<String, String>);
impl Visit for Fields {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        self.0.insert(field.name().into(), format!("{value:?}"));
    }
    fn record_str(&mut self, field: &Field, value: &str) {
        self.0.insert(field.name().into(), value.into());
    }
}
impl<S: Subscriber + for<'a> LookupSpan<'a>> Layer<S> for DiagnosticLayer {
    fn enabled(&self, meta: &tracing::Metadata<'_>, _: Context<'_, S>) -> bool {
        let target = meta.target();
        (target.starts_with("tunnelwarden") || target.starts_with("oryxis_ssh"))
            && *meta.level() <= tracing::Level::INFO
            || target.starts_with("russh") && *meta.level() <= tracing::Level::WARN
    }
    fn on_new_span(
        &self,
        attrs: &tracing::span::Attributes<'_>,
        id: &tracing::Id,
        ctx: Context<'_, S>,
    ) {
        let mut fields = Fields::default();
        attrs.record(&mut fields);
        if let Some(span) = ctx.span(id) {
            span.extensions_mut().insert(fields);
        }
    }
    fn on_record(&self, id: &tracing::Id, values: &tracing::span::Record<'_>, ctx: Context<'_, S>) {
        if let Some(span) = ctx.span(id)
            && let Some(fields) = span.extensions_mut().get_mut::<Fields>()
        {
            values.record(fields);
        }
    }
    fn on_event(&self, event: &tracing::Event<'_>, ctx: Context<'_, S>) {
        let mut fields = Fields::default();
        if let Some(scope) = ctx.event_scope(event) {
            for span in scope.from_root() {
                if let Some(values) = span.extensions().get::<Fields>() {
                    fields.0.extend(values.0.clone());
                }
            }
        }
        event.record(&mut fields);
        let message = fields
            .0
            .remove("message")
            .unwrap_or_else(|| event.metadata().name().to_string());
        let tunnel = fields.0.get("tunnel_id").and_then(|s| s.parse().ok());
        self.0.record(
            &event.metadata().level().to_string().to_lowercase(),
            tunnel,
            event.metadata().target(),
            message,
            fields.0,
        );
    }
}

pub fn install(book: Arc<LogBook>) -> Result<(), String> {
    tracing::subscriber::set_global_default(
        tracing_subscriber::registry().with(DiagnosticLayer(book)),
    )
    .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tracing_context_redaction_dedup_and_previous_sessions_survive_export() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("events.jsonl");
        let logs = Arc::new(LogBook::open(path.clone()));
        let tunnel = Uuid::new_v4();
        let subscriber = tracing_subscriber::registry().with(DiagnosticLayer(logs.clone()));
        tracing::subscriber::with_default(subscriber, || {
            let span =
                tracing::info_span!("forward", tunnel_id = %tunnel, host_id = "fixture-host");
            let _guard = span.enter();
            tracing::error!(target: "oryxis_ssh::engine::forwarding", stage = "channel_open", password = "fixture-secret", "failed password=another-secret");
            tracing::debug!(target: "russh", "wire payload must not be recorded");
        });
        for _ in 0..5 {
            logs.push("error", Some(tunnel), "same failure");
        }
        let (archive, issues) = logs.archive();
        assert!(issues.is_empty());
        assert_eq!(archive.len(), 3);
        assert_eq!(archive[0].tunnel_id, Some(tunnel));
        assert_eq!(archive[0].fields["host_id"], "fixture-host");
        assert_eq!(archive[2].fields["suppressed_repeats"], "4");
        let json = serde_json::to_string(&archive).unwrap();
        assert!(!json.contains("fixture-secret"));
        assert!(!json.contains("another-secret"));
        assert!(!json.contains("wire payload"));
        let previous_run = logs.session_id().to_string();
        drop(logs);
        let reopened = LogBook::open(path);
        reopened.push("info", None, "new process");
        let (archive, _) = reopened.archive();
        assert_eq!(archive.len(), 4);
        assert_eq!(archive[0].session_id, previous_run);
        assert_ne!(archive[3].session_id, previous_run);
    }

    #[test]
    fn unavailable_disk_preserves_memory_and_reports_write_failure() {
        let dir = tempfile::tempdir().unwrap();
        let parent = dir.path().join("not-a-directory");
        std::fs::write(&parent, b"fixture").unwrap();
        let logs = LogBook::open(parent.join("events.jsonl"));
        logs.push("error", None, "fixture failure");
        let (entries, issues) = logs.archive();
        assert_eq!(entries.len(), 1);
        assert!(issues.iter().any(|s| s.contains("Journal write failure")));
    }
    #[test]
    fn logs_are_bounded_and_filters_are_applied() {
        let logs = LogBook::default();
        let id = Uuid::new_v4();
        for n in 0..1010 {
            logs.push("info", None, format!("entry {n}"));
        }
        logs.push("error", Some(id), "fixture error");
        assert_eq!(logs.get(None).len(), 1000);
        let filtered = logs.get(Some(LogFilter {
            tunnel_id: Some(id),
            level: Some("error".into()),
        }));
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].message, "fixture error");
    }
}
