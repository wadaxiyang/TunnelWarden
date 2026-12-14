//! Serializable application views; network state comes only from the runtime.
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TunnelStatus {
    Stopped,
    Connecting,
    Running,
    Retrying,
    Error,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuntimeTunnel {
    pub id: Uuid,
    pub status: TunnelStatus,
    pub last_error: Option<String>,
    /// Unix milliseconds derived from the monotonic retry deadline.
    pub next_retry_at: Option<u64>,
    pub retry_attempts: u32,
    pub diagnostics: Option<TunnelDiagnostics>,
    pub last_fault: Option<TunnelFault>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TunnelDiagnostics {
    pub connection_id: String,
    pub connection_uptime_seconds: u64,
    pub last_response_ago_seconds: Option<u64>,
    pub last_rtt_ms: Option<u64>,
    pub consecutive_failures: u32,
    pub probe_error: Option<String>,
    pub pending_requests: u64,
    pub active_streams: u64,
    pub requests_started: u64,
    pub requests_failed_or_cancelled: u64,
    pub sent_bytes: String,
    pub received_bytes: String,
}

impl TunnelDiagnostics {
    pub(crate) fn capture(session: &oryxis_ssh::ForwardSession) -> Option<Self> {
        let health = session.health()?;
        let activity = session.activity();
        let (sent, received) = session.traffic_bytes();
        Some(Self {
            connection_id: health.connection_id.to_string(),
            connection_uptime_seconds: health.uptime_seconds,
            last_response_ago_seconds: health.last_response_ago_seconds,
            last_rtt_ms: health.last_rtt_ms,
            consecutive_failures: health.consecutive_failures,
            probe_error: health.terminal_error.or(health.last_probe_error),
            pending_requests: activity.pending_requests,
            active_streams: activity.active_streams,
            requests_started: activity.requests_started,
            requests_failed_or_cancelled: activity.requests_failed_or_cancelled,
            sent_bytes: sent.to_string(),
            received_bytes: received.to_string(),
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TunnelFault {
    pub timestamp: String,
    pub reason: String,
    pub diagnostics: Option<TunnelDiagnostics>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuntimeSnapshot {
    pub tunnels: Vec<RuntimeTunnel>,
}

/// Window appearance. `0` on the numeric presentation fields means the display scale chooses.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AppearancePref {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub language: crate::i18n::Language,
    pub auto_reconnect: bool,
    pub launch_at_login: bool,
    pub close_to_tray: bool,
    pub appearance: AppearancePref,
    /// Body text in px at a text scale of 1. `0` follows the display scale.
    pub font_size: u16,
    /// Icon scale in percent. `0` follows the display scale.
    pub icon_scale_pct: u16,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            language: crate::i18n::Language::System,
            auto_reconnect: true,
            launch_at_login: false,
            close_to_tray: true,
            appearance: AppearancePref::System,
            font_size: 0,
            icon_scale_pct: 0,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct HostKeyPrompt {
    pub id: Uuid,
    pub host_id: Uuid,
    pub hostname: String,
    pub port: u16,
    pub key_type: String,
    pub fingerprint: String,
    pub old_fingerprint: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct KeyPassphrasePrompt {
    pub id: Uuid,
    pub host_id: Uuid,
    pub host_name: String,
    pub identity_file: String,
    pub error: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct HostTestResult {
    pub elapsed_ms: u64,
    pub message: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct HostDto {
    pub id: Uuid,
    pub name: String,
    pub hostname: String,
    pub ssh_port: u16,
    pub username: String,
    pub auth_method: oryxis_core::models::connection::AuthMethod,
    pub identity_file: String,
    pub jump_chain: Vec<Uuid>,
    pub keepalive_seconds: u32,
    #[serde(default)]
    pub has_password: bool,
}
// Deliberately no Debug: a mutation may contain a credential.
#[derive(Deserialize)]
pub struct SaveHost {
    pub profile: HostDto,
    pub password: Option<String>,
    #[serde(default)]
    pub clear_password: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TunnelDto {
    pub id: Uuid,
    pub name: String,
    pub kind: oryxis_core::models::port_forward_rule::ForwardKind,
    pub host_id: Uuid,
    pub listen_address: String,
    pub listen_port: u16,
    pub target_host: String,
    pub target_port: u16,
    pub auto_start: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LogEntry {
    pub id: Uuid,
    pub timestamp: String,
    pub level: String,
    pub tunnel_id: Option<Uuid>,
    pub message: String,
    #[serde(default)]
    pub session_id: String,
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub fields: std::collections::BTreeMap<String, String>,
}
#[derive(Clone, Debug, Default, Deserialize)]
pub struct LogFilter {
    pub tunnel_id: Option<Uuid>,
    pub level: Option<String>,
}

/// Native presentation telemetry only. A new attachment resets the counters;
/// started_at lets a sampler discard a previous attachment's baseline.
#[derive(Clone, Debug)]
pub struct TunnelTraffic {
    pub id: Uuid,
    pub started_at: std::time::Instant,
    pub sent_bytes: u64,
    pub received_bytes: u64,
}

/// Demand-driven UI sample of an active attachment, not persisted configuration.
/// Decimal strings preserve the full byte counts and opaque attachment identity
/// across JavaScript's integer precision boundary. Times use a monotonic clock.
#[derive(Clone, Debug, Serialize)]
pub struct TrafficSample {
    pub attachment: String,
    pub sampled_ms: f64,
    pub elapsed_ms: f64,
    pub sent_bytes: String,
    pub received_bytes: String,
}
