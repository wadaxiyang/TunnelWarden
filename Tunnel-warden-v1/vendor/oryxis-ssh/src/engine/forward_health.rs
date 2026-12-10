// Copyright (C) 2026 Wilson Glasser and Oryxis contributors
// SPDX-License-Identifier: AGPL-3.0-or-later
// Adapted 2026-11-30 for TunnelWarden from engine/net_quality.rs
// (spawn_quality_probe) and engine/transport.rs at Oryxis
// 16ad2af83b424780ff60b6420a6c20a3b30c7143. Retain send_ping + NetQuality;
// standalone forwards need consecutive-failure evidence,
// shared lifetime and a terminal unhealthy latch consumed by the app's existing
// liveness/retry loop. No reconnect decisions or payload inspection live here.
// Modified 2026-12-01: probe the authenticated handle independently of channel setup.
use super::{ClientHandler, SshError, net_quality::NetQuality};
use std::{
    future::Future,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{sync::watch, task::JoinHandle, time::Instant};
use tracing::Instrument;
use uuid::Uuid;

pub const FORWARD_PROBE_INTERVAL: Duration = Duration::from_secs(15);
pub const FORWARD_PROBE_TIMEOUT: Duration = Duration::from_secs(10);
pub const FORWARD_FAILURE_LIMIT: u32 = 3;
pub const FORWARD_OPERATION_TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Clone, Debug)]
pub struct ForwardHealthSnapshot {
    pub connection_id: Uuid,
    pub uptime_seconds: u64,
    pub last_response_ago_seconds: Option<u64>,
    pub last_rtt_ms: Option<u64>,
    pub consecutive_failures: u32,
    pub last_probe_error: Option<String>,
    pub terminal_error: Option<String>,
}

#[derive(Default)]
struct ProbeState {
    last_reply: Option<Instant>,
    failures: u32,
    last_error: Option<String>,
    terminal_error: Option<String>,
}

pub(crate) struct ForwardHealth {
    id: Uuid,
    started_at: Instant,
    quality: Arc<NetQuality>,
    state: Arc<Mutex<ProbeState>>,
    task: JoinHandle<()>,
}

impl ForwardHealth {
    pub(crate) fn new(handle: Arc<russh::client::Handle<ClientHandler>>) -> Arc<Self> {
        let id = Uuid::new_v4();
        let quality = Arc::new(NetQuality::new());
        let state = Arc::new(Mutex::new(ProbeState::default()));
        let task_quality = quality.clone();
        let task_state = state.clone();
        let task = tokio::spawn(async move {
            loop {
                // sleep, not a catch-up interval: waking from system sleep
                // must not manufacture three failures without three probes.
                tokio::time::sleep(FORWARD_PROBE_INTERVAL).await;
                let start = Instant::now();
                let outcome = tokio::time::timeout(FORWARD_PROBE_TIMEOUT, handle.send_ping()).await;
                // A closing session may drop the ping reply sender as it exits.
                let outcome = if handle.is_closed() { Ok(Err(russh::Error::Disconnect)) } else { outcome };
                let mut state = task_state.lock().unwrap_or_else(|e| e.into_inner());
                if state.terminal_error.is_some() { return; }
                match outcome {
                    Ok(Ok(())) => {
                        task_quality.record_rtt(start.elapsed());
                        if state.failures != 0 {
                            tracing::info!(stage = "health_probe", failures = state.failures, "SSH probe recovered without reconnecting");
                        }
                        state.failures = 0;
                        state.last_reply = Some(Instant::now());
                        state.last_error = None;
                    }
                    result => {
                        task_quality.record_timeout();
                        state.failures = state.failures.saturating_add(1);
                        let closed = matches!(&result, Ok(Err(_)));
                        let reason = match result {
                            Ok(Err(e)) => format!("SSH probe failed: {e}"),
                            _ => format!("ssh_ping timed out after {}s", FORWARD_PROBE_TIMEOUT.as_secs()),
                        };
                        tracing::warn!(stage = "ssh_ping", consecutive_failures = state.failures, error = %reason, "SSH health probe failed");
                        state.last_error = Some(reason.clone());
                        if closed || state.failures >= FORWARD_FAILURE_LIMIT {
                            state.terminal_error = Some(reason);
                            return;
                        }
                    }
                }
            }
        }.instrument(tracing::info_span!("forward_health", connection_id = %id)));
        Arc::new(Self {
            id,
            started_at: Instant::now(),
            quality,
            state,
            task,
        })
    }

    pub(crate) fn snapshot(&self) -> ForwardHealthSnapshot {
        let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        ForwardHealthSnapshot {
            connection_id: self.id,
            uptime_seconds: self.started_at.elapsed().as_secs(),
            last_response_ago_seconds: state.last_reply.map(|at| at.elapsed().as_secs()),
            last_rtt_ms: self
                .quality
                .snapshot()
                .last_rtt
                .map(|d| d.as_millis() as u64),
            consecutive_failures: state.failures,
            last_probe_error: state.last_error.clone(),
            terminal_error: state.terminal_error.clone().or_else(|| {
                self.task
                    .is_finished()
                    .then(|| "SSH health task exited unexpectedly".into())
            }),
        }
    }
    pub(crate) fn invalidate(&self, reason: &str) {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .terminal_error = Some(reason.into());
    }
}

impl Drop for ForwardHealth {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// The timeout pattern from engine/session.rs (exec_capture_on), extended to
/// cover lock acquisition and the existing forward cancellation channel too.
/// Only connection SETUP is bounded; idle/long-lived streams remain valid.
pub(crate) async fn forward_operation<T>(
    phase: &'static str,
    cancel: &mut watch::Receiver<bool>,
    operation: impl Future<Output = Result<T, SshError>>,
) -> Result<T, SshError> {
    if *cancel.borrow() {
        return Err(SshError::Channel(format!("{phase} cancelled")));
    }
    let started = Instant::now();
    let result = tokio::select! {
        biased;
        _ = cancel.changed() => Err(SshError::Channel(format!("{phase} cancelled"))),
        result = tokio::time::timeout(FORWARD_OPERATION_TIMEOUT, operation) => {
            result.unwrap_or_else(|_| Err(SshError::Channel(format!("{phase} timed out after {}s", FORWARD_OPERATION_TIMEOUT.as_secs()))))
        }
    };
    if let Err(ref error) = result {
        if *cancel.borrow() || cancel.has_changed().is_err() {
            tracing::info!(
                stage = phase,
                elapsed_ms = started.elapsed().as_millis() as u64,
                "Forward request cancelled"
            );
        } else {
            tracing::error!(stage = phase, elapsed_ms = started.elapsed().as_millis() as u64, %error, "Forward request did not complete");
        }
    }
    result
}
