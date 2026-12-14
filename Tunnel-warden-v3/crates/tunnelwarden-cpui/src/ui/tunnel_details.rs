//! Tunnel detail view: Overview (config + SSH health + last fault), Traffic
//! (live 1s sampler + Canvas line chart + exact samples dialog), and History.

use super::{
    DetailTab, HistoryFilter, TrafficState, TunnelDraft, TunnelWardenApp, endpoint,
    format_local_time_ms, format_rfc3339_local, mode_badge, status_key, status_tone,
};
use crate::platform::tray_view::{can_stop, format_bytes, format_rate_opt};
use cpui::{Font, IconName, Rect, Sizing, Style, Ui};
use oryxis_core::models::port_forward_rule::ForwardKind;
use std::time::{Duration, Instant};
use tunnelwarden_core::dto::{TunnelDto, TunnelStatus};
use uuid::Uuid;

const HISTORY_PAGE_SIZE: usize = 10;

pub fn render(app: &mut TunnelWardenApp, ui: &mut Ui<'_>, tunnel_id: Uuid) {
    let Some(tunnel) = app.tunnels.iter().find(|t| t.id == tunnel_id).cloned() else {
        app.detail_id = None;
        app.traffic = None;
        return;
    };

    // Drive demand-driven 1s traffic sampling only while the details view is visible.
    if app.traffic.as_ref().map(|t| t.tunnel_id) != Some(tunnel_id) {
        app.traffic = Some(TrafficState::new(tunnel_id));
    }
    if let Some(state) = &mut app.traffic {
        let due = state
            .last_poll
            .is_none_or(|t| t.elapsed() >= Duration::from_secs(1));
        if due && !state.pending {
            state.pending = true;
            state.last_poll = Some(Instant::now());
            app.bridge.sample_traffic(tunnel_id);
        }
        ui.request_repaint_after(Duration::from_secs(1));
    }

    let host = app.host_by_id(tunnel.host_id).cloned();
    let rt_state = app.runtime_for(tunnel.id).cloned();
    let status = rt_state
        .as_ref()
        .map(|r| r.status)
        .unwrap_or(TunnelStatus::Stopped);
    let busy = app.busy_tunnel == Some(tunnel.id);

    let back_label = app.t("← All tunnels");
    if ui.button(&back_label).ghost().small().clicked() {
        app.detail_id = None;
        app.traffic = None;
        return;
    }

    // Header
    let mode_desc = match tunnel.kind {
        ForwardKind::Local => app.t("Local forwarding"),
        ForwardKind::Remote => app.t("Remote forwarding"),
        ForwardKind::Dynamic => app.t("Dynamic forwarding"),
    };
    let host_desc = host
        .as_ref()
        .map(|h| h.name.clone())
        .unwrap_or_else(|| app.t("Missing SSH host"));
    let status_lbl = app.t(status_key(status));
    let edit_lbl = app.t("Edit");
    let restart_lbl = app.t("Restart");
    let toggle_lbl = if busy {
        app.t("Working…")
    } else if can_stop(status) {
        app.t("Stop")
    } else {
        app.t("Start")
    };

    ui.row().w_fill().items_center().gap(10).children(|ui| {
        ui.column().gap(2).children(|ui| {
            ui.row().items_center().gap(8).children(|ui| {
                ui.badge(mode_badge(tunnel.kind)).primary();
                ui.title(&tunnel.name);
            });
            ui.text(format!("{mode_desc} · {host_desc}")).muted();
        });
        ui.spacer();
        ui.badge(&status_lbl).tone(status_tone(status));
        if ui.button(&edit_lbl).outline().disabled(busy).clicked() {
            app.tunnel_draft = Some(TunnelDraft::from_tunnel(&tunnel));
        }
        if status == TunnelStatus::Running
            && ui
                .button(&restart_lbl)
                .outline()
                .icon(IconName::Refresh)
                .disabled(busy)
                .clicked()
        {
            app.busy_tunnel = Some(tunnel.id);
            app.bridge.restart_tunnel(tunnel.id);
        }
        let is_stop = can_stop(status);
        let mut btn = ui.button(&toggle_lbl).disabled(busy);
        btn = if is_stop {
            btn.outline().icon(IconName::Stop)
        } else {
            btn.primary().icon(IconName::Play)
        };
        if btn.clicked() {
            app.busy_tunnel = Some(tunnel.id);
            if is_stop {
                app.bridge.stop_tunnel(tunnel.id);
            } else {
                app.bridge.start_tunnel(tunnel.id);
            }
        }
    });

    // Tabs
    let has_errors = app
        .logs
        .iter()
        .any(|e| e.tunnel_id == Some(tunnel.id) && e.level == "error");
    let tab_overview = app.t("Overview");
    let tab_traffic = app.t("Traffic");
    let tab_history = if has_errors {
        format!("{} •", app.t("History"))
    } else {
        app.t("History")
    };
    let tabs = [
        (DetailTab::Overview, tab_overview),
        (DetailTab::Traffic, tab_traffic),
        (DetailTab::History, tab_history),
    ];
    ui.tabs(&mut app.detail_tab, &tabs).line();

    match app.detail_tab {
        DetailTab::Overview => render_overview(app, ui, &tunnel, host.as_ref(), rt_state.as_ref()),
        DetailTab::Traffic => render_traffic(app, ui, status),
        DetailTab::History => render_history(app, ui, tunnel.id),
    }
}

fn render_overview(
    app: &TunnelWardenApp,
    ui: &mut Ui<'_>,
    tunnel: &TunnelDto,
    host: Option<&tunnelwarden_core::dto::HostDto>,
    rt_state: Option<&tunnelwarden_core::dto::RuntimeTunnel>,
) {
    let status = rt_state.map(|r| r.status).unwrap_or(TunnelStatus::Stopped);

    ui.scroll().fill().children(|ui| {
        ui.column().w_fill().gap(14).pr(6).children(|ui| {
            if let Some(err) = rt_state.and_then(|r| r.last_error.as_deref()) {
                let text = app.t(err);
                ui.alert(&text).danger();
            }
            if status == TunnelStatus::Retrying
                && let Some(next_at) = rt_state.and_then(|r| r.next_retry_at)
            {
                let formatted = format_local_time_ms(next_at);
                let notice = app.tw(
                    "Next retry around {time}. Stop cancels the retry.",
                    &[("time", &formatted)],
                );
                ui.alert(&notice).warning();
            }
            if tunnel.kind == ForwardKind::Remote {
                let prefix = if status == TunnelStatus::Running {
                    format!("{} ", app.t("Forward established."))
                } else {
                    String::new()
                };
                let body = app.t("External reachability is not verified. The server controls remote binding; GatewayPorts, forwarding policy and firewalls can restrict access.");
                ui.alert(format!("{prefix}{body}"));
            }

            // Configuration card
            let cfg_heading = app.t("Configuration");
            let listen_lbl = match tunnel.kind {
                ForwardKind::Remote => app.t("Remote listener"),
                ForwardKind::Dynamic => app.t("Local SOCKS5 listener"),
                ForwardKind::Local => app.t("Local listener"),
            };
            let ssh_lbl = app.t("SSH host");
            let ssh_val = host
                .map(|h| format!("{}@{}", h.username, endpoint(&h.hostname, h.ssh_port)))
                .unwrap_or_else(|| app.t("Missing host"));
            let target_lbl = if tunnel.kind == ForwardKind::Remote {
                app.t("Local target")
            } else {
                app.t("Remote target")
            };
            let route_lbl = app.t("Configured jump route");
            let route_val = host
                .filter(|h| !h.jump_chain.is_empty())
                .map(|h| {
                    h.jump_chain
                        .iter()
                        .map(|id| {
                            app.host_by_id(*id)
                                .map(|hop| hop.name.clone())
                                .unwrap_or_else(|| app.t("Missing host"))
                        })
                        .collect::<Vec<_>>()
                        .join(" → ")
                })
                .unwrap_or_else(|| app.t("Direct connection"));
            let auto_lbl = app.t("Auto-start");
            let auto_val = if tunnel.auto_start {
                app.t("Enabled at app startup")
            } else {
                app.t("Disabled")
            };

            ui.card().w_fill().gap(8).children(|ui| {
                ui.heading(&cfg_heading);
                kv_row(ui, &listen_lbl, &endpoint(&tunnel.listen_address, tunnel.listen_port), true);
                kv_row(ui, &ssh_lbl, &ssh_val, true);
                if tunnel.kind != ForwardKind::Dynamic {
                    kv_row(
                        ui,
                        &target_lbl,
                        &endpoint(&tunnel.target_host, tunnel.target_port),
                        true,
                    );
                }
                kv_row(ui, &route_lbl, &route_val, false);
                kv_row(ui, &auto_lbl, &auto_val, false);
            });

            // SSH connection health card
            if let Some(health) = rt_state.and_then(|r| r.diagnostics.as_ref()) {
                let heading = app.t("SSH connection health");
                let uptime_lbl = app.t("Connection uptime");
                let uptime_val = app.tw(
                    "{seconds} s connected",
                    &[("seconds", &health.connection_uptime_seconds.to_string())],
                );
                let last_resp_lbl = app.t("Last SSH response");
                let last_resp_val = match health.last_response_ago_seconds {
                    None => app.t("Waiting for first health probe"),
                    Some(secs) => app.tw("{seconds} seconds ago", &[("seconds", &secs.to_string())]),
                };
                let rtt_lbl = app.t("SSH round trip");
                let rtt_val = health
                    .last_rtt_ms
                    .map(|ms| format!("{ms} ms"))
                    .unwrap_or_else(|| "—".to_string());
                let pending_lbl = app.t("Pending requests");
                let active_lbl = app.t("Active streams");
                let failed_lbl = app.t("Failed or cancelled requests");
                let failed_val = format!(
                    "{} / {}",
                    health.requests_failed_or_cancelled, health.requests_started
                );
                let hint = app.t("Checks the shared SSH connection every 15 seconds. A healthy SSH connection does not prove the destination service is reachable.");

                ui.card().w_fill().gap(8).children(|ui| {
                    ui.heading(&heading);
                    if let Some(probe_err) = &health.probe_error {
                        let prefix = if health.consecutive_failures > 0 {
                            format!(
                                "{} ",
                                app.tw(
                                    "SSH probe has failed {count} time(s). Three consecutive timeouts mark the connection unhealthy; recovery follows your reconnect setting.",
                                    &[("count", &health.consecutive_failures.to_string())],
                                )
                            )
                        } else {
                            String::new()
                        };
                        ui.alert(format!("{prefix}{}", app.t(probe_err))).warning();
                    }
                    kv_row(ui, &uptime_lbl, &uptime_val, false);
                    kv_row(ui, &last_resp_lbl, &last_resp_val, false);
                    kv_row(ui, &rtt_lbl, &rtt_val, true);
                    kv_row(ui, &pending_lbl, &health.pending_requests.to_string(), true);
                    kv_row(ui, &active_lbl, &health.active_streams.to_string(), true);
                    kv_row(ui, &failed_lbl, &failed_val, true);
                    ui.text(&hint).text_sm().muted();
                });
            }

            // Last fault (retained after recovery)
            if let Some(fault) = rt_state.and_then(|r| r.last_fault.as_ref()) {
                let summary = app.t("Last fault (retained after recovery)");
                let header = format!(
                    "{} · {}",
                    format_rfc3339_local(&fault.timestamp),
                    app.t(&fault.reason)
                );
                ui.card().w_fill().children(|ui| {
                    ui.collapsible(&summary).children(|ui| {
                        ui.column().w_fill().gap(8).children(|ui| {
                            ui.text(&header);
                            if let Some(diag) = &fault.diagnostics
                                && let Ok(pretty) = serde_json::to_string_pretty(diag)
                            {
                                ui.text(&pretty).mono().text_sm().selectable();
                            }
                        });
                    });
                });
            }
        });
    });
}

fn render_traffic(app: &mut TunnelWardenApp, ui: &mut Ui<'_>, status: TunnelStatus) {
    let Some(state) = app.traffic.as_ref() else {
        return;
    };
    let heading = app.t("Live traffic");
    let status_note = if !state.error.is_empty() {
        app.t("Sample unavailable")
    } else if !state.ready {
        app.t("Loading…")
    } else if status != TunnelStatus::Running {
        app.t("No active forward")
    } else if state.current_rate.is_none() {
        app.t("Taking first sample…")
    } else {
        app.t("Updates every second")
    };

    let sample_err = if state.error.is_empty() {
        None
    } else {
        Some(app.tw(
            "Could not read traffic: {error}",
            &[("error", &app.t(&state.error))],
        ))
    };
    let active_sample = (status == TunnelStatus::Running && state.error.is_empty())
        .then_some(state.latest_sample.as_ref())
        .flatten()
        .cloned();
    let current_rate = active_sample.as_ref().and(state.current_rate);
    let window_seconds = state.window_seconds;
    let points = state.points.clone();

    let up_lbl = app.t("↑ Upload");
    let down_lbl = app.t("↓ Download");
    let sent_lbl = app.t("Sent total");
    let recv_lbl = app.t("Received total");
    let pc_to_ssh = app.t("This PC → SSH");
    let ssh_to_pc = app.t("SSH → this PC");
    let resets_lbl = app.t("Resets on reconnect");
    let legend_up = app.t("━ Upload");
    let legend_down = app.t("┄ Download");
    let window_lbl = app.t("Time window");
    let opt_1m = app.t("Last minute");
    let opt_5m = app.t("Last 5 minutes");
    let latest_lbl = app.t("Latest sample");
    let waiting_lbl = if status == TunnelStatus::Running {
        app.t("Waiting for rate samples…")
    } else {
        app.t("Start this tunnel to measure traffic")
    };
    let caption = match &active_sample {
        Some(s) => format!(
            "{} · {}",
            app.t("Payload only · resets on reconnect"),
            app.tw(
                "{seconds} s connected",
                &[("seconds", &s.started_at.elapsed().as_secs().to_string())],
            )
        ),
        None => app.t("Payload only · resets on reconnect"),
    };
    let samples_btn = app.t("View exact samples");

    let mut next_window = window_seconds;
    let mut open_samples = false;

    ui.scroll().fill().children(|ui| {
        ui.card().w_fill().gap(14).children(|ui| {
            ui.row().w_fill().items_center().children(|ui| {
                ui.heading(&heading);
                ui.spacer();
                ui.text(&status_note).text_sm().muted();
            });

            if let Some(err) = &sample_err {
                ui.alert(err).danger();
            }

            // 4 Metric cards
            let theme = ui.theme();
            ui.grid_cols(4).w_fill().gap(10).children(|ui| {
                metric_box(
                    ui,
                    &up_lbl,
                    &format_rate_opt(current_rate.map(|r| r.up)),
                    &pc_to_ssh,
                    Some(theme.accent),
                );
                metric_box(
                    ui,
                    &down_lbl,
                    &format_rate_opt(current_rate.map(|r| r.down)),
                    &ssh_to_pc,
                    Some(theme.success),
                );
                metric_box(
                    ui,
                    &sent_lbl,
                    &active_sample
                        .as_ref()
                        .map(|s| format_bytes(s.sent_bytes as f64))
                        .unwrap_or_else(|| "—".into()),
                    &active_sample
                        .as_ref()
                        .map(|s| app.tw("{count} bytes", &[("count", &s.sent_bytes.to_string())]))
                        .unwrap_or_else(|| resets_lbl.clone()),
                    None,
                );
                metric_box(
                    ui,
                    &recv_lbl,
                    &active_sample
                        .as_ref()
                        .map(|s| format_bytes(s.received_bytes as f64))
                        .unwrap_or_else(|| "—".into()),
                    &active_sample
                        .as_ref()
                        .map(|s| {
                            app.tw("{count} bytes", &[("count", &s.received_bytes.to_string())])
                        })
                        .unwrap_or_else(|| resets_lbl.clone()),
                    None,
                );
            });

            // Chart toolbar
            ui.row().w_fill().items_center().gap(12).children(|ui| {
                ui.text(&legend_up).text_sm().text_color(theme.accent);
                ui.text(&legend_down).text_sm().text_color(theme.success);
                ui.spacer();
                ui.text(&window_lbl).text_sm().muted();
                let opts = [(60u32, opt_1m.as_str()), (300u32, opt_5m.as_str())];
                ui.select(&mut next_window, &opts).small().w(140);
            });

            // Canvas chart
            let span = Duration::from_secs(u64::from(next_window));
            let latest_instant = points.last().map(|p| p.at).unwrap_or_else(Instant::now);
            let start_instant = latest_instant.checked_sub(span).unwrap_or(latest_instant);
            let chart_points: Vec<_> = points
                .iter()
                .filter(|p| p.at >= start_instant)
                .cloned()
                .collect();
            let measured = chart_points.iter().any(|p| p.rate.is_some());
            let max_rate = chart_points
                .iter()
                .filter_map(|p| p.rate)
                .fold(1.0_f64, |acc, r| acc.max(r.up).max(r.down))
                * 1.1;

            ui.canvas(Sizing::FILL, 210).paint(|p| {
                let (w, h) = p.size();
                if w <= 20.0 || h <= 20.0 {
                    return;
                }
                let t = *p.theme();
                p.rounded(Rect::new(0.0, 0.0, w, h), 8.0, t.muted);

                let pad_left = 76.0_f32;
                let pad_right = 16.0_f32;
                let pad_top = 18.0_f32;
                let pad_bottom = 28.0_f32;
                let plot_w = (w - pad_left - pad_right).max(1.0);
                let plot_h = (h - pad_top - pad_bottom).max(1.0);

                // Horizontal grid lines + Y labels
                for frac in [0.0_f32, 0.5, 1.0] {
                    let y = pad_top + plot_h * (1.0 - frac);
                    p.line((pad_left, y), (w - pad_right, y), 1.0, t.border);
                    let lbl = format_bytes(max_rate * f64::from(frac));
                    p.text(Font::ui(11.0), (8.0, y - 6.0), &lbl, t.muted_foreground);
                }

                // X-axis labels
                let x_y = h - 18.0;
                p.text(
                    Font::ui(11.0),
                    (pad_left, x_y),
                    format!("−{next_window}s"),
                    t.muted_foreground,
                );
                p.text(
                    Font::ui(11.0),
                    (pad_left + plot_w * 0.45, x_y),
                    format!("−{}s", next_window / 2),
                    t.muted_foreground,
                );
                p.text(
                    Font::ui(11.0),
                    ((w - pad_right - 84.0).max(pad_left), x_y),
                    &latest_lbl,
                    t.muted_foreground,
                );

                if !measured {
                    p.text(
                        Font::ui(13.0),
                        (pad_left + plot_w * 0.25, pad_top + plot_h * 0.45),
                        &waiting_lbl,
                        t.muted_foreground,
                    );
                    return;
                }

                let span_secs = span.as_secs_f64().max(1.0);
                let to_xy = |at: Instant, value: f64| -> (f32, f32) {
                    let elapsed = at.saturating_duration_since(start_instant).as_secs_f64();
                    let x = pad_left + ((elapsed / span_secs).clamp(0.0, 1.0) as f32) * plot_w;
                    let y = pad_top + plot_h * (1.0 - ((value / max_rate).clamp(0.0, 1.0) as f32));
                    (x, y)
                };

                // Draw upload and download line segments (breaking on None gaps)
                let mut prev_up: Option<(f32, f32)> = None;
                let mut prev_down: Option<(f32, f32)> = None;
                for pt in &chart_points {
                    match pt.rate {
                        Some(r) => {
                            let cur_up = to_xy(pt.at, r.up);
                            let cur_down = to_xy(pt.at, r.down);
                            if let Some(from) = prev_up {
                                p.line(from, cur_up, 2.0, t.accent);
                            }
                            if let Some(from) = prev_down {
                                p.line(from, cur_down, 2.0, t.success);
                            }
                            prev_up = Some(cur_up);
                            prev_down = Some(cur_down);
                        }
                        None => {
                            prev_up = None;
                            prev_down = None;
                        }
                    }
                }
            });

            // Footer caption & exact samples button
            ui.row().w_fill().items_center().children(|ui| {
                ui.text(&caption).text_sm().muted();
                ui.spacer();
                if ui.button(&samples_btn).ghost().small().clicked() {
                    open_samples = true;
                }
            });
        });
    });

    if let Some(state) = &mut app.traffic {
        state.window_seconds = next_window;
        if open_samples {
            state.show_samples = true;
        }
    }
}

fn render_history(app: &mut TunnelWardenApp, ui: &mut Ui<'_>, tunnel_id: Uuid) {
    let heading = app.t("State & activity history");
    let show_lbl = app.t("Show");
    let opt_all = app.t("All activity");
    let opt_err = app.t("Errors only");
    let hint = app.t("Latest 1,000 retained log entries, including previous app sessions. Export diagnostics for the full retained journal. Newest first.");

    let mut filter = app.history_filter;
    let entries: Vec<_> = app
        .logs
        .iter()
        .rev()
        .filter(|e| e.tunnel_id == Some(tunnel_id))
        .filter(|e| filter == HistoryFilter::All || e.level == "error")
        .cloned()
        .collect();

    let total_pages = entries.len().div_ceil(HISTORY_PAGE_SIZE).max(1);
    if app.history_page >= total_pages {
        app.history_page = total_pages - 1;
    }

    let newer_lbl = app.t("Newer");
    let older_lbl = app.t("Older");
    let page_lbl = app.tw(
        "Page {page} of {pages}",
        &[
            ("page", &(app.history_page + 1).to_string()),
            ("pages", &total_pages.to_string()),
        ],
    );
    let empty_msg = if filter == HistoryFilter::Error {
        app.t("No retained errors for this tunnel.")
    } else {
        app.t("No retained activity for this tunnel yet.")
    };

    ui.card().fill().gap(10).children(|ui| {
        ui.row().w_fill().items_center().gap(10).children(|ui| {
            ui.heading(&heading);
            ui.spacer();
            ui.text(&show_lbl).text_sm().muted();
            let opts = [
                (HistoryFilter::All, opt_all.as_str()),
                (HistoryFilter::Error, opt_err.as_str()),
            ];
            if ui.select(&mut filter, &opts).small().w(140).changed() {
                app.history_filter = filter;
                app.history_page = 0;
            }
        });
        ui.text(&hint).text_sm().muted();

        if entries.is_empty() {
            ui.column()
                .fill()
                .items_center()
                .justify_center()
                .children(|ui| {
                    ui.text(&empty_msg).muted();
                });
        } else {
            let start = app.history_page * HISTORY_PAGE_SIZE;
            let slice = &entries[start..(start + HISTORY_PAGE_SIZE).min(entries.len())];
            ui.scroll().fill().children(|ui| {
                ui.column().w_fill().gap(8).pr(6).children(|ui| {
                    for entry in slice {
                        super::logs::render_log_row(app, ui, entry, false);
                    }
                });
            });
            ui.row()
                .w_fill()
                .items_center()
                .justify_center()
                .gap(12)
                .children(|ui| {
                    if ui
                        .button(&newer_lbl)
                        .outline()
                        .small()
                        .disabled(app.history_page == 0)
                        .clicked()
                    {
                        app.history_page = app.history_page.saturating_sub(1);
                    }
                    ui.text(&page_lbl).text_sm().muted();
                    if ui
                        .button(&older_lbl)
                        .outline()
                        .small()
                        .disabled(app.history_page + 1 >= total_pages)
                        .clicked()
                    {
                        app.history_page += 1;
                    }
                });
        }
    });
}

fn kv_row(ui: &mut Ui<'_>, key: &str, value: &str, mono: bool) {
    ui.row().w_fill().items_center().gap(12).children(|ui| {
        ui.text(key).text_sm().muted().w(220);
        if mono {
            ui.text(value).mono().selectable();
        } else {
            ui.text(value).selectable();
        }
    });
}

fn metric_box(ui: &mut Ui<'_>, label: &str, value: &str, sub: &str, accent: Option<cpui::Color>) {
    let t = ui.theme();
    ui.container(Style::column().w_fill().bg(t.muted).rounded(8).p(10).gap(4))
        .children(|ui| {
            if let Some(c) = accent {
                ui.text(label).text_sm().text_color(c).font_medium();
            } else {
                ui.text(label).text_sm().muted().font_medium();
            }
            ui.heading(value).tabular_nums(true);
            ui.text(sub).text_sm().muted();
        });
}
