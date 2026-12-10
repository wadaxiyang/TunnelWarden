# Pinned Oryxis SSH with forwarding diagnostics

Source: https://github.com/wilsonglasser/oryxis
Commit: `16ad2af83b424780ff60b6420a6c20a3b30c7143`
Directory: `crates/oryxis-ssh` (complete crate, including original tests).
License: GNU AGPL-3.0-or-later. Copyright Wilson Glasser and contributors.
Modification date: 2026-09-30.
Documentation updated 2026-10-14: consolidate provenance and remove retired test references.

Upstream core/ssh/app were searched for traffic/byte counters and ForwardSession
APIs. This pin has no per-forward payload telemetry. TunnelWarden therefore
vendors this exact revision with the modifications listed below, without upgrading it.

- Cargo.toml: resolve inherited workspace declarations at their original values;
  core stays at the pin; declare license and an isolated dependency workspace.
- forwarding.rs: thread per-session counters through existing accept/bridge calls;
  expose counts and their monotonic start time. The original copy/select/cancel,
  routing, SOCKS, channel and retry control flow is retained.
- connect.rs/session.rs: pass counters through existing auto-close forwards too.
- engine/mod.rs: register the new traffic module.
- traffic.rs: new pass-through AsyncWrite adapter; increment atomics only after
  successful writes. No polling task, buffer, extra socket or protocol is added.
- LICENSE: verbatim upstream root license.

Counts are payload written to SSH / to the local TCP endpoint, excluding SSH,
TCP and SOCKS framing. They reset on each new attachment; they do not establish
delivery to the final application or public reachability.

`upstream/oryxis-ssh-traffic.patch` is the full diff against the exact pin,
including these additions. `python scripts/verify-vendor.py` verifies that diff
against Cargo's pinned git checkout; use --write only when reviewing a change.
The traffic adapter retains its inline unit tests for payload accounting.

## 2026-11-30: v0.2.5 standalone-forward health

The SHA remains unchanged. The following narrowly scoped adaptations are
required to diagnose and recover stale long-lived standalone tunnels:

- `engine/forward_health.rs`: adapt `engine/net_quality.rs::spawn_quality_probe`
  and `engine/transport.rs` ownership to shared standalone forwards. Reuse
  Oryxis `NetQuality` and the same SSH ping, with a 15-second interval,
  10-second deadline covering the lock and reply, and three consecutive
  timeouts before unhealthy is latched. Transport errors fail immediately.
  Timer sleep avoids catch-up failures after suspend. The application still
  owns the original liveness sweep and retry ladder.
- `engine/forwarding.rs`: keep original routing, sharing and byte bridges;
  observe listener completion; bound channel/SOCKS/target setup and remote
  request/cancellation at 15 seconds; observe cancellation during setup.
  Unconfirmed remote registration/release retires the shared connection
  because the server bind is uncertain. Individual destination failures do
  not invalidate SSH. Propagate diagnostic spans through spawned tasks.
- `engine/connect.rs`, `engine/session.rs`, `engine/mod.rs`: attach one shared
  health owner to standalone connections and expose diagnostic snapshots;
  add transport/authentication phase events. Callback forwards retain their
  existing owning transport and have no additional health task.
- `engine/traffic.rs`: add passive pending/active/completed request counters
  using RAII, without changing stream buffering or byte flow.

`crates/tunnelwarden-tests` exercises the public APIs and existing app runtime
against an in-process SSH server and a controllable loopback blackhole proxy.
The test-only server setup/key come from the same pinned Oryxis test harness.
The reviewed diff is still `upstream/oryxis-ssh-traffic.patch` for compatibility
with the existing provenance verifier; it now includes the changes above.

## 2026-12-01: v0.2.6 half-close and stream diagnostics

`engine/forwarding.rs` now uses the steady-state pump from the pinned
`crates/oryxis-ssh/src/x11/bridge.rs::pump` for standalone local, remote and
SOCKS forwards. Its whole-stream `copy_bidirectional` keeps draining the
opposite direction after EOF instead of dropping a pending response. The
original cancellation watch remains; no idle timeout or SSH/retry changes
are introduced. Per-stream start/end/error logs record destination, lifetime,
termination reason and byte counts, never protocol payloads.

`engine/traffic.rs` delegates AsyncRead so its write counters can wrap whole
streams. Unsuccessful counts now include relay errors/cancellation as well
as setup failures. Real SSH regressions cover half-close in all three modes,
remote large uploads with streaming replies and concurrent requests, and
unchanged passive byte accounting. The pinned SHA is unchanged.

## 2026-12-01: independent requests on shared standalone connections

After authentication, `engine/connect.rs` shares the standalone russh client
handle directly. In `engine/forward_health.rs` and `engine/forwarding.rs`,
the probe, channel opens and remote bind requests can now await their own SSH
replies concurrently. Previously a slow channel open held the handle mutex,
consuming the probe deadline and delaying other rules on that host.
Session-owned callback forwards in `engine/session.rs` retain the upstream lock.

## 2026-12-01: slow consumers, shutdown and SSH dependency security

SSH health probes retain their normal deadline while a local writer is
blocked. The Oryxis russh flow-control patch supplies independent receive
windows and bounded delivery for each channel. Its source and rebase are
documented in `THIRD_PARTY_NOTICES.md`.
The listener owner awaits cancellation, and a remote bind reservation covers
registration through server-confirmed release. Remote dispatch checks the
reported port and the lifetime of the destination queue.

The crate now uses russh 0.65.4, including its client channel validation and
host-key negotiation fixes. The host-key callback continues to verify the
pinned raw key and declines host certificates. The matching vault dependency
adaptation is documented in `THIRD_PARTY_NOTICES.md`.

## 2026-12-01: isolate jump-host forwarding permissions

`engine/builder.rs::for_hop` clears the final peer's remote listener map on
the cloned hop engine. The final handler keeps that map. A unit test checks
both handlers directly.
