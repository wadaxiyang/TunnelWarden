// TunnelWarden addition, 2026-09-30. SPDX-License-Identifier: AGPL-3.0-or-later
// Passive accounting around the pinned Oryxis writers. No buffering, transport,
// task, cancellation or retry decisions live here.
// Modified 2026-11-30: passive setup/active request counters for diagnostics.
// Modified 2026-12-01: delegate reads for full-duplex upstream pumps and count
// relay failures/cancellation as well as unsuccessful setup.
use std::{
    io,
    pin::Pin,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    task::{Context, Poll},
};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};

#[derive(Clone)]
pub(crate) struct ForwardTraffic {
    pub started_at: std::time::Instant,
    pub sent: Arc<AtomicU64>,
    pub received: Arc<AtomicU64>,
    activity: Arc<Activity>,
}
impl Default for ForwardTraffic {
    fn default() -> Self {
        Self {
            started_at: std::time::Instant::now(),
            sent: Arc::default(),
            received: Arc::default(),
            activity: Arc::default(),
        }
    }
}
#[derive(Default)]
struct Activity {
    pending: AtomicU64,
    active: AtomicU64,
    accepted: AtomicU64,
    unsuccessful: AtomicU64,
}
#[derive(Clone, Copy, Debug)]
pub struct ForwardActivity {
    pub pending_requests: u64,
    pub active_streams: u64,
    pub requests_started: u64,
    pub requests_failed_or_cancelled: u64,
}
pub(crate) struct RequestActivity {
    activity: Arc<Activity>,
    connected: bool,
    completed: bool,
}
impl RequestActivity {
    pub fn connected(&mut self) {
        self.activity.pending.fetch_sub(1, Ordering::Relaxed);
        self.activity.active.fetch_add(1, Ordering::Relaxed);
        self.connected = true;
    }
    pub fn completed(&mut self) {
        self.completed = true;
    }
}
impl Drop for RequestActivity {
    fn drop(&mut self) {
        if self.connected {
            self.activity.active.fetch_sub(1, Ordering::Relaxed);
        } else {
            self.activity.pending.fetch_sub(1, Ordering::Relaxed);
        }
        if !self.completed {
            self.activity.unsuccessful.fetch_add(1, Ordering::Relaxed);
        }
    }
}
impl ForwardTraffic {
    pub fn activity(&self) -> ForwardActivity {
        ForwardActivity {
            pending_requests: self.activity.pending.load(Ordering::Relaxed),
            active_streams: self.activity.active.load(Ordering::Relaxed),
            requests_started: self.activity.accepted.load(Ordering::Relaxed),
            requests_failed_or_cancelled: self.activity.unsuccessful.load(Ordering::Relaxed),
        }
    }
    pub fn request(&self) -> RequestActivity {
        self.activity.pending.fetch_add(1, Ordering::Relaxed);
        self.activity.accepted.fetch_add(1, Ordering::Relaxed);
        RequestActivity {
            activity: self.activity.clone(),
            connected: false,
            completed: false,
        }
    }
    pub fn bytes(&self) -> (u64, u64) {
        (
            self.sent.load(Ordering::Relaxed),
            self.received.load(Ordering::Relaxed),
        )
    }
}
pub(crate) struct CountedWriter<W> {
    inner: W,
    bytes: Arc<AtomicU64>,
}
impl<W> CountedWriter<W> {
    pub fn new(inner: W, bytes: Arc<AtomicU64>) -> Self {
        Self { inner, bytes }
    }
}
impl<W: AsyncWrite + Unpin> AsyncWrite for CountedWriter<W> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        let result = Pin::new(&mut self.inner).poll_write(cx, buf);
        if let Poll::Ready(Ok(n)) = result {
            self.bytes.fetch_add(n as u64, Ordering::Relaxed);
        }
        result
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_flush(cx)
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_shutdown(cx)
    }
}

impl<W: AsyncRead + Unpin> AsyncRead for CountedWriter<W> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_read(cx, buf)
    }
}
