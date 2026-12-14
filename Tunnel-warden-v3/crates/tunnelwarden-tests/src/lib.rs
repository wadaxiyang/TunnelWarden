// Copyright (C) 2026 Wilson Glasser and Oryxis contributors
// SPDX-License-Identifier: AGPL-3.0-or-later
// Fixture host key and loopback server setup adapted 2026-11-30 from
// crates/oryxis-ssh/src/sftp_harness.rs and partial_auth_tests.rs at
// 16ad2af83b424780ff60b6420a6c20a3b30c7143. TunnelWarden additions exercise
// real SSH forwarding, blackholes, blocked requests and runtime recovery.
// This workspace crate has NO production code or dependencies.
#![cfg(test)]

use oryxis_core::models::{
    connection::{AuthMethod, Connection},
    port_forward_rule::{ForwardKind, PortForwardRule},
};
use oryxis_ssh::{ForwardConn, HostKeyStatus, SshEngine};
use russh::{
    Channel,
    server::{self, Auth, ChannelOpenHandle, Msg, Session},
};
use std::{
    collections::HashSet,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::watch,
    task::{JoinHandle, JoinSet},
};
use tracing::Instrument;
use tunnelwarden_core::{
    dto::{RuntimeTunnel, TunnelStatus},
    runtime::{DialFuture, ForwardDialer, TunnelRuntimeManager},
};
use uuid::Uuid;

fn logs() -> &'static Arc<tunnelwarden_core::logs::LogBook> {
    static LOGS: std::sync::OnceLock<Arc<tunnelwarden_core::logs::LogBook>> =
        std::sync::OnceLock::new();
    LOGS.get_or_init(|| {
        let book = Arc::new(tunnelwarden_core::logs::LogBook::default());
        tunnelwarden_core::logs::install(book.clone()).unwrap();
        book
    })
}

const HOST_KEY: &str = "-----BEGIN OPENSSH PRIVATE KEY-----
b3BlbnNzaC1rZXktdjEAAAAABG5vbmUAAAAEbm9uZQAAAAAAAAABAAAAMwAAAAtzc2gtZW
QyNTUxOQAAACBlvoDcBf/w9DbcBLuL2Rj1Lvv7QsEoUz4BIn2EjAQ7tgAAAJDSAIzt0gCM
7QAAAAtzc2gtZWQyNTUxOQAAACBlvoDcBf/w9DbcBLuL2Rj1Lvv7QsEoUz4BIn2EjAQ7tg
AAAEAfVzLcxRas90R8PzqxnURWULsvE8T9Z/naok4PjYsemmW+gNwF//D0NtwEu4vZGPUu
+/tCwShTPgEifYSMBDu2AAAAB2hhcm5lc3MBAgMEBQY=
-----END OPENSSH PRIVATE KEY-----
";

struct Handler {
    pending: Vec<(Channel<Msg>, ChannelOpenHandle)>,
    binds: Arc<Mutex<HashSet<u32>>>,
    owned: Vec<u32>,
    tasks: JoinSet<()>,
}
impl Drop for Handler {
    fn drop(&mut self) {
        for port in &self.owned {
            self.binds.lock().unwrap().remove(port);
        }
    }
}
impl server::Handler for Handler {
    type Error = russh::Error;
    async fn auth_password(&mut self, _: &str, _: &str) -> Result<Auth, Self::Error> {
        Ok(Auth::Accept)
    }
    async fn channel_open_direct_tcpip(
        &mut self,
        channel: Channel<Msg>,
        host: &str,
        _: u32,
        _: &str,
        _: u32,
        reply: ChannelOpenHandle,
        _: &mut Session,
    ) -> Result<(), Self::Error> {
        if host == "stall" {
            self.pending.push((channel, reply));
            return Ok(());
        }
        if host == "refused" {
            reply.reject(russh::ChannelOpenFailure::ConnectFailed).await;
            return Ok(());
        }
        let after_eof = host == "after-eof";
        let download = host == "download";
        reply.accept().await;
        self.tasks.spawn(async move {
            let mut stream = channel.into_stream();
            if download {
                for _ in 0..4096 {
                    if stream.write_all(&[1; 1024]).await.is_err() {
                        return;
                    }
                }
                let _ = stream.shutdown().await;
                return;
            }
            if after_eof {
                let mut request = Vec::new();
                stream.read_to_end(&mut request).await.unwrap();
                tokio::time::sleep(Duration::from_millis(20)).await;
                stream.write_all(&request).await.unwrap();
                stream.shutdown().await.unwrap();
                return;
            }
            let mut bytes = [0; 1024];
            while let Ok(n) = stream.read(&mut bytes).await {
                if n == 0 || stream.write_all(&bytes[..n]).await.is_err() {
                    break;
                }
            }
        });
        Ok(())
    }
    async fn tcpip_forward(
        &mut self,
        address: &str,
        port: &mut u32,
        _: &mut Session,
    ) -> Result<bool, Self::Error> {
        if address == "stall-request" {
            std::future::pending::<()>().await;
        }
        let inserted = self.binds.lock().unwrap().insert(*port);
        if inserted {
            self.owned.push(*port);
        }
        Ok(inserted)
    }
    async fn cancel_tcpip_forward(
        &mut self,
        address: &str,
        port: u32,
        _: &mut Session,
    ) -> Result<bool, Self::Error> {
        if address == "stall-cancel" {
            std::future::pending::<()>().await;
        }
        self.owned.retain(|p| *p != port);
        Ok(self.binds.lock().unwrap().remove(&port))
    }
}

struct Fixture {
    port: u16,
    handles: Arc<Mutex<Vec<server::Handle>>>,
    gates: Arc<Mutex<Vec<watch::Sender<bool>>>>,
    binds: Arc<Mutex<HashSet<u32>>>,
    tasks: Vec<JoinHandle<()>>,
}
impl Drop for Fixture {
    fn drop(&mut self) {
        for task in &self.tasks {
            task.abort();
        }
    }
}
impl Fixture {
    async fn start() -> Self {
        logs();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let server_port = listener.local_addr().unwrap().port();
        let config = Arc::new(server::Config {
            keys: vec![russh::keys::PrivateKey::from_openssh(HOST_KEY).unwrap()],
            auth_rejection_time: Duration::ZERO,
            // The fixture must allow the long-idle/resume scenario; russh's
            // server default intentionally disconnects idle clients at 600s.
            inactivity_timeout: None,
            ..Default::default()
        });
        let binds = Arc::new(Mutex::new(HashSet::new()));
        let handles = Arc::new(Mutex::new(Vec::new()));
        let server_handles = handles.clone();
        let server_binds = binds.clone();
        let server_task = tokio::spawn(async move {
            let mut clients = JoinSet::new();
            loop {
                tokio::select! {
                    accepted = listener.accept() => {
                        let Ok((socket, _)) = accepted else { break; };
                        let config = config.clone(); let binds = server_binds.clone(); let handles = server_handles.clone();
                        clients.spawn(async move {
                            let handler = Handler { pending: vec![], binds, owned: vec![], tasks: JoinSet::new() };
                            if let Ok(running) = server::run_stream(config, socket, handler).await {
                                handles.lock().unwrap().push(running.handle());
                                let _ = running.await;
                            }
                        });
                    }
                    _ = clients.join_next(), if !clients.is_empty() => {}
                }
            }
        });
        let proxy = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = proxy.local_addr().unwrap().port();
        let gates = Arc::new(Mutex::new(Vec::new()));
        let proxy_gates = gates.clone();
        let proxy_task = tokio::spawn(async move {
            let mut clients = JoinSet::new();
            loop {
                tokio::select! {
                    accepted = proxy.accept() => {
                        let Ok((client, _)) = accepted else { break; };
                        let (gate, rx) = watch::channel(false);
                        proxy_gates.lock().unwrap().push(gate);
                        clients.spawn(async move {
                            let server = TcpStream::connect(("127.0.0.1", server_port)).await.unwrap();
                            let (cr, cw) = client.into_split(); let (sr, sw) = server.into_split();
                            tokio::select! { _ = relay(cr, sw, rx.clone()) => {}, _ = relay(sr, cw, rx) => {} }
                        });
                    }
                    _ = clients.join_next(), if !clients.is_empty() => {}
                }
            }
        });
        Self {
            port,
            handles,
            gates,
            binds,
            tasks: vec![server_task, proxy_task],
        }
    }
    fn block(&self, index: usize, blocked: bool) {
        self.gates.lock().unwrap()[index].send(blocked).unwrap();
    }
    async fn remote_channel(&self, port: u16) -> russh::ChannelStream<Msg> {
        let handle = self.handles.lock().unwrap().last().unwrap().clone();
        tokio::time::timeout(
            Duration::from_secs(5),
            handle.channel_open_forwarded_tcpip("127.0.0.1", port as u32, "127.0.0.1", 12345),
        )
        .await
        .unwrap()
        .unwrap()
        .into_stream()
    }
    fn dialer(&self) -> Arc<Dialer> {
        Arc::new(Dialer {
            port: self.port,
            attempts: AtomicU64::new(0),
        })
    }
}

async fn relay(
    mut from: impl AsyncRead + Unpin,
    mut to: impl AsyncWrite + Unpin,
    mut gate: watch::Receiver<bool>,
) {
    let mut bytes = [0; 8192];
    while let Ok(n) = from.read(&mut bytes).await {
        if n == 0 {
            break;
        }
        // Preserve bytes while blocked: models TCP retransmission/stall, then
        // network recovery, without corrupting SSH framing on resume.
        while *gate.borrow() {
            if gate.changed().await.is_err() {
                return;
            }
        }
        if to.write_all(&bytes[..n]).await.is_err() {
            break;
        }
    }
}

struct Dialer {
    port: u16,
    attempts: AtomicU64,
}
impl ForwardDialer for Dialer {
    fn connect(&self, _: Uuid, _: bool) -> DialFuture {
        self.attempts.fetch_add(1, Ordering::Relaxed);
        let port = self.port;
        Box::pin(async move { connect(port).await })
    }
}
async fn connect(port: u16) -> Result<ForwardConn, String> {
    let mut host = Connection::new("fixture", "127.0.0.1");
    host.port = port;
    host.username = Some("fixture".into());
    host.auth_method = AuthMethod::Password;
    SshEngine::new()
        .with_host_key_check(Arc::new(|_, _, _, _| HostKeyStatus::Known))
        .with_keepalive(None)
        .connect_forward_conn(&host, Some("fixture"), None, None)
        .await
        .map_err(|e| e.to_string())
}
async fn rule(kind: ForwardKind, host: Uuid, target: &str) -> PortForwardRule {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let mut rule = PortForwardRule::new("fixture", kind, host);
    rule.listen_host = "127.0.0.1".into();
    rule.listen_port = port;
    rule.target_host = target.into();
    rule.target_port = 1234;
    rule
}
async fn wait_status(
    runtime: &TunnelRuntimeManager,
    id: Uuid,
    status: TunnelStatus,
) -> RuntimeTunnel {
    tokio::time::timeout(Duration::from_secs(12), async {
        loop {
            let state = runtime
                .snapshot()
                .tunnels
                .into_iter()
                .find(|s| s.id == id)
                .unwrap();
            if state.status == status {
                return state;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("Expected {status:?}, got {:?}", runtime.snapshot()))
}
async fn elapse(seconds: u64) {
    tokio::time::pause();
    for _ in 0..seconds.div_ceil(5) {
        tokio::time::advance(Duration::from_secs(5)).await;
        tokio::time::resume();
        // Give real loopback I/O and crypto tasks time to settle between steps.
        tokio::time::sleep(Duration::from_millis(80)).await;
        tokio::time::pause();
    }
    tokio::time::resume();
}
async fn echo(port: u16) {
    tokio::time::timeout(Duration::from_secs(5), async {
        let mut stream = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        stream.write_all(b"alive").await.unwrap();
        let mut bytes = [0; 5];
        stream.read_exact(&mut bytes).await.unwrap();
        assert_eq!(&bytes, b"alive");
    })
    .await
    .unwrap();
}

async fn paused_download(port: u16) -> TcpStream {
    let socket = tokio::net::TcpSocket::new_v4().unwrap();
    socket.set_recv_buffer_size(65536).unwrap();
    let client = socket.connect(([127, 0, 0, 1], port).into()).await.unwrap();
    tokio::time::sleep(Duration::from_millis(500)).await;
    client
}

#[tokio::test]
async fn blackhole_rebuilds_shared_connection_preserves_evidence_and_manual_stop() {
    let fixture = Fixture::start().await;
    let dialer = fixture.dialer();
    let host = Uuid::new_v4();
    let first = rule(ForwardKind::Local, host, "echo").await;
    let second = rule(ForwardKind::Local, host, "echo").await;
    let stopped = rule(ForwardKind::Local, host, "echo").await;
    let runtime = TunnelRuntimeManager::new(
        dialer.clone(),
        vec![first.clone(), second.clone(), stopped.clone()],
        true,
    );
    for r in [&first, &second, &stopped] {
        runtime.start(r.id).await.unwrap();
        wait_status(&runtime, r.id, TunnelStatus::Running).await;
    }
    runtime.stop(stopped.id).await.unwrap();
    let old = runtime.snapshot().tunnels[0]
        .diagnostics
        .as_ref()
        .unwrap()
        .connection_id
        .clone();
    assert_eq!(dialer.attempts.load(Ordering::Relaxed), 1);
    echo(first.listen_port).await;
    fixture.block(0, true);
    elapse(115).await;
    let recovered = wait_status(&runtime, first.id, TunnelStatus::Running).await;
    let sibling = wait_status(&runtime, second.id, TunnelStatus::Running).await;
    assert_ne!(recovered.diagnostics.as_ref().unwrap().connection_id, old);
    assert_eq!(
        recovered.diagnostics.as_ref().unwrap().connection_id,
        sibling.diagnostics.as_ref().unwrap().connection_id
    );
    assert!(
        recovered
            .last_fault
            .as_ref()
            .unwrap()
            .reason
            .contains("timed out")
    );
    assert!(
        recovered
            .last_fault
            .unwrap()
            .diagnostics
            .unwrap()
            .consecutive_failures
            >= 3
    );
    assert_eq!(dialer.attempts.load(Ordering::Relaxed), 2);
    assert_eq!(runtime.snapshot().tunnels[2].status, TunnelStatus::Stopped);
    echo(first.listen_port).await;
    echo(second.listen_port).await;
    runtime.shutdown().await.unwrap();
}

#[tokio::test]
async fn transient_loss_and_long_idle_do_not_reconnect_healthy_ssh() {
    let fixture = Fixture::start().await;
    let conn = connect(fixture.port).await.unwrap();
    let local = rule(ForwardKind::Local, Uuid::new_v4(), "echo").await;
    let session = conn.attach(&local).await.unwrap();
    elapse(20).await;
    assert!(conn.health().last_response_ago_seconds.is_some());
    fixture.block(0, true);
    elapse(25).await;
    assert!(conn.health().consecutive_failures >= 1);
    assert!(conn.is_alive());
    fixture.block(0, false);
    elapse(35).await;
    assert_eq!(conn.health().consecutive_failures, 0);
    assert!(session.is_alive());
    // One large timer jump models wake from sleep. Only one outstanding probe
    // may expire; catch-up ticks must not immediately retire the connection.
    tokio::time::pause();
    tokio::time::advance(Duration::from_secs(18 * 86400)).await;
    tokio::time::resume();
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(session.is_alive(), "{:?}", session.failure_reason());
    echo(local.listen_port).await;
    session.cancel().await;
    assert!(!session.is_alive());
    assert!(
        conn.is_alive(),
        "stopping a listener does not kill healthy siblings"
    );
}

#[tokio::test]
async fn stalled_destination_allows_probes_and_sibling_channels_on_the_same_connection() {
    let fixture = Fixture::start().await;
    let conn = connect(fixture.port).await.unwrap();
    let host = Uuid::new_v4();
    let stalled = rule(ForwardKind::Local, host, "stall").await;
    let good = rule(ForwardKind::Local, host, "echo").await;
    let stalled_session = conn.attach(&stalled).await.unwrap();
    let sibling = conn.attach(&good).await.unwrap();

    // Leave a channel open awaiting confirmation across the first probe.
    elapse(10).await;
    let _pending = TcpStream::connect(("127.0.0.1", stalled.listen_port))
        .await
        .unwrap();
    elapse(10).await;
    assert_eq!(stalled_session.activity().pending_requests, 1);
    tokio::time::timeout(Duration::from_secs(2), async {
        while conn.health().last_response_ago_seconds.is_none() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("SSH probe should complete while the destination is stalled");
    echo(good.listen_port).await;
    assert_eq!(stalled_session.activity().pending_requests, 1);
    assert_eq!(fixture.handles.lock().unwrap().len(), 1);

    stalled_session.cancel().await;
    sibling.cancel().await;
}

#[tokio::test]
async fn stalled_channel_times_out_without_resetting_healthy_host_and_stop_cancels_wait() {
    let fixture = Fixture::start().await;
    let conn = connect(fixture.port).await.unwrap();
    let host = Uuid::new_v4();
    let stuck = rule(ForwardKind::Local, host, "stall").await;
    let good = rule(ForwardKind::Local, host, "echo").await;
    let failed = conn.attach(&stuck).await.unwrap();
    let healthy = conn.attach(&good).await.unwrap();
    let mut client = TcpStream::connect(("127.0.0.1", stuck.listen_port))
        .await
        .unwrap();
    client.write_all(b"waiting").await.unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(failed.activity().pending_requests, 1);
    elapse(20).await;
    assert_eq!(failed.activity().pending_requests, 0);
    assert_eq!(failed.activity().requests_failed_or_cancelled, 1);
    assert!(conn.is_alive());
    echo(good.listen_port).await;
    let _second_client = TcpStream::connect(("127.0.0.1", stuck.listen_port))
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
    failed.cancel().await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(failed.activity().pending_requests, 0);
    echo(good.listen_port).await;
    healthy.cancel().await;
}

#[tokio::test]
async fn reconnect_disabled_reports_fault_and_stop_during_retry_cancels_recovery() {
    for auto_reconnect in [false, true] {
        let fixture = Fixture::start().await;
        let dialer = fixture.dialer();
        let local = rule(ForwardKind::Local, Uuid::new_v4(), "echo").await;
        let runtime =
            TunnelRuntimeManager::new(dialer.clone(), vec![local.clone()], auto_reconnect);
        runtime.start(local.id).await.unwrap();
        wait_status(&runtime, local.id, TunnelStatus::Running).await;
        fixture.block(0, true);
        // Detect the first failure transition before a scheduled retry fires.
        for _ in 0..18 {
            elapse(5).await;
            if runtime.snapshot().tunnels[0].status != TunnelStatus::Running {
                break;
            }
        }
        assert_eq!(
            runtime.snapshot().tunnels[0].status,
            if auto_reconnect {
                TunnelStatus::Retrying
            } else {
                TunnelStatus::Error
            }
        );
        runtime.stop(local.id).await.unwrap();
        elapse(180).await;
        assert_eq!(runtime.snapshot().tunnels[0].status, TunnelStatus::Stopped);
        assert_eq!(dialer.attempts.load(Ordering::Relaxed), 1);
        runtime.shutdown().await.unwrap();
    }
}

#[tokio::test]
async fn remote_release_and_dynamic_forward_keep_shared_connection_usable() {
    let fixture = Fixture::start().await;
    let conn = connect(fixture.port).await.unwrap();
    let host = Uuid::new_v4();
    let remote = rule(ForwardKind::Remote, host, "echo").await;
    let dynamic = rule(ForwardKind::Dynamic, host, "").await;
    let r = conn.attach(&remote).await.unwrap();
    let d = conn.attach(&dynamic).await.unwrap();
    assert!(
        fixture
            .binds
            .lock()
            .unwrap()
            .contains(&(remote.listen_port as u32))
    );
    r.cancel().await;
    assert!(
        !fixture
            .binds
            .lock()
            .unwrap()
            .contains(&(remote.listen_port as u32))
    );
    assert!(conn.is_alive());
    let mut stream = TcpStream::connect(("127.0.0.1", dynamic.listen_port))
        .await
        .unwrap();
    stream.write_all(&[5, 1, 0]).await.unwrap();
    let mut greeting = [0; 2];
    stream.read_exact(&mut greeting).await.unwrap();
    assert_eq!(greeting, [5, 0]);
    stream
        .write_all(&[5, 1, 0, 3, 4, b'e', b'c', b'h', b'o', 0, 80])
        .await
        .unwrap();
    let mut reply = [0; 10];
    stream.read_exact(&mut reply).await.unwrap();
    assert_eq!(reply[1], 0);
    stream.write_all(b"socks").await.unwrap();
    let mut echoed = [0; 5];
    stream.read_exact(&mut echoed).await.unwrap();
    assert_eq!(&echoed, b"socks");
    let pending = TcpStream::connect(("127.0.0.1", dynamic.listen_port))
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
    d.cancel().await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(d.activity().pending_requests, 0);
    assert_eq!(d.activity().active_streams, 0);
    drop(pending);
}

#[tokio::test]
async fn destination_refusal_is_logged_with_rule_and_stage_without_reconnecting_ssh() {
    let fixture = Fixture::start().await;
    let conn = connect(fixture.port).await.unwrap();
    let local = rule(ForwardKind::Local, Uuid::new_v4(), "refused").await;
    let span = tracing::info_span!("fixture_rule", tunnel_id = %local.id, connection_id = %conn.health().connection_id);
    let session = conn.attach(&local).instrument(span).await.unwrap();
    let mut stream = TcpStream::connect(("127.0.0.1", local.listen_port))
        .await
        .unwrap();
    let mut byte = [0];
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(5), stream.read(&mut byte))
            .await
            .unwrap()
            .unwrap(),
        0
    );
    assert!(conn.is_alive());
    assert_eq!(session.activity().requests_failed_or_cancelled, 1);
    let entries = logs().get(None);
    let error = entries
        .iter()
        .find(|e| e.tunnel_id == Some(local.id) && e.level == "error")
        .expect("structured error for the failed destination");
    assert_eq!(error.fields["stage"], "channel_open");
    assert_eq!(error.fields["target_host"], "refused");
    assert!(error.fields.contains_key("task_id"));
    session.cancel().await;
}

#[tokio::test]
async fn unconfirmed_remote_bind_or_cancel_is_bounded_and_retires_ambiguous_connection() {
    for address in ["stall-request", "stall-cancel"] {
        let fixture = Fixture::start().await;
        let conn = connect(fixture.port).await.unwrap();
        let mut remote = rule(ForwardKind::Remote, Uuid::new_v4(), "echo").await;
        remote.listen_host = address.into();
        if address == "stall-request" {
            let attaching = conn.clone();
            let task = tokio::spawn(async move { attaching.attach(&remote).await });
            tokio::time::sleep(Duration::from_millis(100)).await;
            elapse(20).await;
            assert!(task.await.unwrap().is_err());
        } else {
            let session = conn.attach(&remote).await.unwrap();
            let task = tokio::spawn(async move { session.cancel().await });
            tokio::time::sleep(Duration::from_millis(100)).await;
            elapse(20).await;
            task.await.unwrap();
        }
        assert!(!conn.is_alive());
        assert!(conn.health().terminal_error.is_some());
    }
}

// Regression for an inbound remote-forward request that half-closes its
// write side before the local service has produced the response.
#[tokio::test]
async fn remote_half_close_drains_delayed_response_instead_of_truncating_it() {
    let fixture = Fixture::start().await;
    let conn = connect(fixture.port).await.unwrap();
    let target = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mut remote = rule(ForwardKind::Remote, Uuid::new_v4(), "127.0.0.1").await;
    remote.target_port = target.local_addr().unwrap().port();
    let session = conn
        .attach(&remote)
        .instrument(tracing::info_span!("fixture_forward", tunnel_id = %remote.id))
        .await
        .unwrap();
    let response = vec![0x6b; 256 * 1024];
    let expected = response.clone();
    let server = tokio::spawn(async move {
        let (mut stream, _) = target.accept().await.unwrap();
        let mut request = Vec::new();
        stream.read_to_end(&mut request).await.unwrap();
        assert_eq!(request, b"request before EOF");
        tokio::time::sleep(Duration::from_millis(50)).await;
        let result = stream.write_all(&response).await;
        let _ = stream.shutdown().await;
        result
    });
    let mut client = fixture.remote_channel(remote.listen_port).await;
    client.write_all(b"request before EOF").await.unwrap();
    client.shutdown().await.unwrap();
    let mut response = Vec::new();
    tokio::time::timeout(Duration::from_secs(5), client.read_to_end(&mut response))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        response.len(),
        expected.len(),
        "half-close dropped the delayed response"
    );
    assert_eq!(response, expected);
    server.await.unwrap().unwrap();
    assert!(conn.is_alive());
    tokio::time::sleep(Duration::from_millis(50)).await;
    let events = logs().get(None);
    let end = events
        .iter()
        .find(|e| e.tunnel_id == Some(remote.id) && e.message == "Forward stream ended")
        .expect("missing relay completion evidence");
    assert_eq!(
        end.fields.get("end_reason").map(String::as_str),
        Some("both_eof")
    );
    assert_eq!(
        end.fields.get("sent_bytes").map(String::as_str),
        Some("262144")
    );
    assert_eq!(
        end.fields.get("target_host").map(String::as_str),
        Some("127.0.0.1")
    );
    assert!(end.fields.contains_key("task_id"));
    session.cancel().await;
}

#[tokio::test]
async fn local_and_socks_half_close_preserve_reply_and_byte_counters() {
    let fixture = Fixture::start().await;
    let conn = connect(fixture.port).await.unwrap();
    for kind in [ForwardKind::Local, ForwardKind::Dynamic] {
        let rule = rule(kind, Uuid::new_v4(), "after-eof").await;
        let session = conn.attach(&rule).await.unwrap();
        let mut stream = TcpStream::connect(("127.0.0.1", rule.listen_port))
            .await
            .unwrap();
        if kind == ForwardKind::Dynamic {
            stream.write_all(&[5, 1, 0]).await.unwrap();
            let mut greeting = [0; 2];
            stream.read_exact(&mut greeting).await.unwrap();
            assert_eq!(greeting, [5, 0]);
            let mut request = vec![5, 1, 0, 3, 9];
            request.extend_from_slice(b"after-eof");
            request.extend_from_slice(&[0, 80]);
            stream.write_all(&request).await.unwrap();
            let mut reply = [0; 10];
            stream.read_exact(&mut reply).await.unwrap();
            assert_eq!(reply[1], 0);
        }
        stream.write_all(b"delayed echo after EOF").await.unwrap();
        stream.shutdown().await.unwrap();
        let mut echoed = Vec::new();
        tokio::time::timeout(Duration::from_secs(5), stream.read_to_end(&mut echoed))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(echoed, b"delayed echo after EOF");
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert_eq!(session.traffic_bytes(), (22, 22));
        assert_eq!(session.activity().requests_failed_or_cancelled, 0);
        session.cancel().await;
    }
}

#[tokio::test]
async fn remote_large_upload_and_streaming_reply_allow_concurrent_requests() {
    let fixture = Fixture::start().await;
    let conn = connect(fixture.port).await.unwrap();
    let target = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mut remote = rule(ForwardKind::Remote, Uuid::new_v4(), "127.0.0.1").await;
    remote.target_port = target.local_addr().unwrap().port();
    let session = conn.attach(&remote).await.unwrap();
    let target_task = tokio::spawn(async move {
        let mut requests = JoinSet::new();
        for _ in 0..5 {
            let (mut stream, _) = target.accept().await.unwrap();
            requests.spawn(async move {
                let size = stream.read_u32().await.unwrap() as usize;
                let mut remaining = size;
                let mut buf = [0u8; 16384];
                while remaining > 0 {
                    let count = remaining.min(buf.len());
                    stream.read_exact(&mut buf[..count]).await.unwrap();
                    assert!(buf[..count].iter().all(|b| *b == 0x61));
                    remaining -= count;
                }
                // Delayed streaming response, with the write half closing
                // before the peer finishes its read side (HTTP/SSE-like).
                for _ in 0..10 {
                    stream.write_all(b"data: fixture\n\n").await.unwrap();
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
                stream.shutdown().await.unwrap();
                let mut tail = Vec::new();
                stream.read_to_end(&mut tail).await.unwrap();
                assert!(tail.is_empty());
            });
        }
        while let Some(result) = requests.join_next().await {
            result.unwrap();
        }
    });
    let mut requests = JoinSet::new();
    for index in 0..5 {
        let mut channel = fixture.remote_channel(remote.listen_port).await;
        requests.spawn(async move {
            let size = if index < 2 { 16 * 1024 * 1024 } else { 64 };
            channel.write_u32(size as u32).await.unwrap();
            let payload = vec![0x61; size];
            channel.write_all(&payload).await.unwrap();
            let mut reply = Vec::new();
            channel.read_to_end(&mut reply).await.unwrap();
            assert_eq!(reply, b"data: fixture\n\n".repeat(10));
            channel.shutdown().await.unwrap();
        });
    }
    tokio::time::timeout(Duration::from_secs(30), async {
        while let Some(result) = requests.join_next().await {
            result.unwrap();
        }
        target_task.await.unwrap();
    })
    .await
    .expect("concurrent upload/streaming requests stalled");
    assert!(conn.is_alive());
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(session.activity().active_streams, 0);
    assert_eq!(session.activity().requests_failed_or_cancelled, 0);
    session.cancel().await;
}

#[tokio::test]
async fn stopping_remote_half_closed_stream_cancels_drain_and_records_reason() {
    let fixture = Fixture::start().await;
    let conn = connect(fixture.port).await.unwrap();
    let target = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mut remote = rule(ForwardKind::Remote, Uuid::new_v4(), "127.0.0.1").await;
    remote.target_port = target.local_addr().unwrap().port();
    let session = conn
        .attach(&remote)
        .instrument(tracing::info_span!("fixture_forward", tunnel_id = %remote.id))
        .await
        .unwrap();
    let mut client = fixture.remote_channel(remote.listen_port).await;
    let (mut local, _) = target.accept().await.unwrap();
    client.write_all(b"wait for response").await.unwrap();
    client.shutdown().await.unwrap();
    let mut request = Vec::new();
    tokio::time::timeout(Duration::from_secs(5), local.read_to_end(&mut request))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(request, b"wait for response");
    assert_eq!(session.activity().active_streams, 1);
    session.cancel().await;
    let mut received = Vec::new();
    tokio::time::timeout(Duration::from_secs(5), client.read_to_end(&mut received))
        .await
        .unwrap()
        .unwrap();
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(session.activity().active_streams, 0);
    assert_eq!(session.activity().requests_failed_or_cancelled, 1);
    assert!(
        logs()
            .get(None)
            .iter()
            .any(|e| e.tunnel_id == Some(remote.id)
                && e.fields.get("end_reason").map(String::as_str) == Some("cancelled"))
    );
    assert!(conn.is_alive());
}

#[tokio::test]
async fn paused_download_keeps_sibling_and_probes_live_and_resumes_in_full() {
    let fixture = Fixture::start().await;
    let conn = connect(fixture.port).await.unwrap();
    let host = Uuid::new_v4();
    let download = rule(ForwardKind::Local, host, "download").await;
    let sibling = rule(ForwardKind::Local, host, "echo").await;
    let session = conn.attach(&download).await.unwrap();
    let other = conn.attach(&sibling).await.unwrap();
    elapse(20).await;
    assert!(conn.health().last_response_ago_seconds.is_some());

    let mut client = paused_download(download.listen_port).await;
    elapse(95).await;
    assert!(session.is_alive(), "{:?}", session.failure_reason());
    assert!(other.is_alive());
    let received = session.traffic_bytes().1;
    assert!((1..4 * 1024 * 1024).contains(&received));
    echo(sibling.listen_port).await;
    assert!(
        conn.health()
            .last_response_ago_seconds
            .is_some_and(|age| age < 20)
    );
    assert_eq!(conn.health().consecutive_failures, 0);
    let mut reply = vec![0; 4 * 1024 * 1024];
    tokio::time::timeout(Duration::from_secs(20), client.read_exact(&mut reply))
        .await
        .unwrap()
        .unwrap();
    assert!(reply.iter().all(|byte| *byte == 1));
    echo(sibling.listen_port).await;
    elapse(25).await;
    assert!(
        conn.health()
            .last_response_ago_seconds
            .is_some_and(|age| age < 20)
    );

    fixture.block(0, true);
    elapse(90).await;
    assert!(
        !conn.is_alive(),
        "local backpressure must not mask a later outage"
    );
}

#[tokio::test]
async fn silent_outage_reconnects_while_local_client_never_reads() {
    let fixture = Fixture::start().await;
    let dialer = fixture.dialer();
    let host = Uuid::new_v4();
    let download = rule(ForwardKind::Local, host, "download").await;
    let sibling = rule(ForwardKind::Local, host, "echo").await;
    let runtime = TunnelRuntimeManager::new(
        dialer.clone(),
        vec![download.clone(), sibling.clone()],
        true,
    );
    for rule in [&download, &sibling] {
        runtime.start(rule.id).await.unwrap();
        wait_status(&runtime, rule.id, TunnelStatus::Running).await;
    }
    let client = paused_download(download.listen_port).await;
    elapse(35).await;
    let before = wait_status(&runtime, download.id, TunnelStatus::Running).await;
    let received: u64 = before
        .diagnostics
        .as_ref()
        .unwrap()
        .received_bytes
        .parse()
        .unwrap();
    assert!((1..4 * 1024 * 1024).contains(&received));
    fixture.block(0, true);
    elapse(80).await;
    let state = runtime.snapshot();
    let fault = state
        .tunnels
        .iter()
        .find(|r| r.id == download.id)
        .unwrap()
        .last_fault
        .as_ref()
        .expect("silent outage must be detected with the reader still paused");
    assert!(fault.reason.contains("timed out"));
    assert_eq!(fault.diagnostics.as_ref().unwrap().consecutive_failures, 3);
    elapse(35).await;
    let recovered = wait_status(&runtime, download.id, TunnelStatus::Running).await;
    let other = wait_status(&runtime, sibling.id, TunnelStatus::Running).await;
    let id = recovered.diagnostics.unwrap().connection_id;
    assert_ne!(id, before.diagnostics.unwrap().connection_id);
    assert_eq!(id, other.diagnostics.unwrap().connection_id);
    assert_eq!(dialer.attempts.load(Ordering::Relaxed), 2);
    echo(sibling.listen_port).await;
    drop(client);
    runtime.shutdown().await.unwrap();
}

#[tokio::test]
async fn stop_releases_local_and_dynamic_listeners_before_returning() {
    let fixture = Fixture::start().await;
    let conn = connect(fixture.port).await.unwrap();
    for kind in [ForwardKind::Local, ForwardKind::Dynamic] {
        let rule = rule(kind, Uuid::new_v4(), "echo").await;
        let session = conn.attach(&rule).await.unwrap();
        tokio::join!(session.cancel(), session.cancel());
        std::net::TcpListener::bind(("127.0.0.1", rule.listen_port)).unwrap();
    }
}

#[tokio::test]
async fn an_old_remote_session_cannot_unregister_its_replacement() {
    let fixture = Fixture::start().await;
    let conn = connect(fixture.port).await.unwrap();
    let target = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mut remote = rule(ForwardKind::Remote, Uuid::new_v4(), "127.0.0.1").await;
    remote.target_port = target.local_addr().unwrap().port();
    let old = conn.attach(&remote).await.unwrap();
    tokio::join!(old.cancel(), old.cancel());
    let replacement = conn.attach(&remote).await.unwrap();
    old.cancel().await;
    drop(old);
    assert!(replacement.is_alive());
    let mut incoming = fixture.remote_channel(remote.listen_port).await;
    incoming.write_all(b"ok").await.unwrap();
    let mut bytes = [0; 2];
    tokio::time::timeout(Duration::from_secs(3), async {
        target
            .accept()
            .await
            .unwrap()
            .0
            .read_exact(&mut bytes)
            .await
            .unwrap()
    })
    .await
    .unwrap();
    assert_eq!(&bytes, b"ok");
    replacement.cancel().await;
}

#[tokio::test]
async fn unattended_connections_require_the_pinned_host_key() {
    let fixture = Fixture::start().await;
    let mut host = Connection::new("fixture", "127.0.0.1");
    host.port = fixture.port;
    host.username = Some("fixture".into());
    host.auth_method = AuthMethod::Password;
    let expected = russh::keys::PrivateKey::from_openssh(HOST_KEY)
        .unwrap()
        .public_key()
        .fingerprint(russh::keys::HashAlg::Sha256)
        .to_string();
    for pin in [
        None,
        Some("a previous fingerprint".to_string()),
        Some(expected.clone()),
    ] {
        let trusted = pin.as_ref() == Some(&expected);
        let result = SshEngine::new()
            .with_strict_host_key(true)
            .with_host_key_check(Arc::new(move |_, _, _, fingerprint| match &pin {
                Some(known) if known == fingerprint => HostKeyStatus::Known,
                Some(known) => HostKeyStatus::Changed {
                    old_fingerprint: known.clone(),
                },
                None => HostKeyStatus::Unknown,
            }))
            .connect_forward_conn(&host, Some("fixture"), None, None)
            .await;
        assert_eq!(result.is_ok(), trusted);
    }
}

#[tokio::test]
async fn local_bind_conflict_keeps_its_backoff_until_a_forward_runs() {
    let f = Fixture::start().await;
    let occupied = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mut r = rule(ForwardKind::Local, Uuid::new_v4(), "echo").await;
    r.listen_port = occupied.local_addr().unwrap().port();
    r.auto_start = true;
    let d = f.dialer();
    let runtime = TunnelRuntimeManager::new(d.clone(), vec![r.clone()], true);
    runtime.auto_start().await.unwrap();
    wait_status(&runtime, r.id, TunnelStatus::Retrying).await;
    elapse(125).await;
    let n = d.attempts.load(Ordering::Relaxed);
    drop(occupied);
    elapse(135).await;
    wait_status(&runtime, r.id, TunnelStatus::Running).await;
    echo(r.listen_port).await;
    runtime.shutdown().await.unwrap();
    assert!(
        (2..=4).contains(&n),
        "backoff 15 + 30 + 60 + 120 permits at most four dials, observed {n}"
    );
}

#[tokio::test]
async fn restart_while_cancelled_dial_settles_opens_a_fresh_connection() {
    struct GatedDialer {
        port: u16,
        count: AtomicU64,
        finish: Arc<tokio::sync::Notify>,
    }
    impl ForwardDialer for GatedDialer {
        fn connect(&self, _: Uuid, _: bool) -> DialFuture {
            let first = self.count.fetch_add(1, Ordering::Relaxed) == 0;
            let gate = self.finish.clone();
            let port = self.port;
            Box::pin(async move {
                if first {
                    gate.notified().await;
                    Err("Connection cancelled".to_owned())
                } else {
                    connect(port).await
                }
            })
        }
    }
    let f = Fixture::start().await;
    let d = Arc::new(GatedDialer {
        port: f.port,
        count: AtomicU64::new(0),
        finish: Default::default(),
    });
    let r = rule(ForwardKind::Local, Uuid::new_v4(), "echo").await;
    let runtime = TunnelRuntimeManager::new(d.clone(), vec![r.clone()], true);
    runtime.start(r.id).await.unwrap();
    wait_status(&runtime, r.id, TunnelStatus::Connecting).await;
    runtime.stop(r.id).await.unwrap();
    runtime.start(r.id).await.unwrap();
    d.finish.notify_one();
    let mut changes = runtime.subscribe();
    let final_state = tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            let state = changes.borrow_and_update().tunnels[0].clone();
            if matches!(state.status, TunnelStatus::Running | TunnelStatus::Error) {
                break state;
            }
            changes.changed().await.unwrap();
        }
    })
    .await
    .unwrap();
    assert_eq!(d.count.load(Ordering::Relaxed), 2);
    runtime.shutdown().await.unwrap();
    assert_eq!(final_state.status, TunnelStatus::Running);
}
