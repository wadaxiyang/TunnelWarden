//! Tunnels list page.

use super::{
    DeleteTarget, HostDraft, Page, TunnelDraft, TunnelWardenApp, endpoint, format_local_time_ms,
    mode_badge, status_key, status_tone,
};
use crate::bridge::DeleteKind;
use crate::platform::tray_view::can_stop;
use cpui::{IconName, Scrollbar, Style, Ui};
use oryxis_core::models::port_forward_rule::ForwardKind;
use tunnelwarden_core::dto::TunnelStatus;

pub fn render(app: &mut TunnelWardenApp, ui: &mut Ui<'_>) {
    let title = app.t("Tunnels");
    let subtitle = app.t("Your connections, kept within reach.");
    let new_label = app.t("New tunnel");
    let has_hosts = !app.hosts.is_empty();

    // Header
    ui.row().w_fill().items_center().gap(12).children(|ui| {
        ui.column().gap(2).children(|ui| {
            ui.title(&title);
            ui.text(&subtitle).muted();
        });
        ui.spacer();
        if ui
            .button(&new_label)
            .primary()
            .icon(IconName::Plus)
            .disabled(!has_hosts)
            .clicked()
        {
            app.tunnel_draft = Some(TunnelDraft::new(&app.hosts));
        }
    });

    if app.tunnels.is_empty() {
        let heading = app.t("Your first tunnel starts here");
        let desc = if has_hosts {
            app.t("Connect a local app to a remote service, expose a local service, or open a SOCKS proxy.")
        } else {
            app.t("Add an SSH host, then choose where your tunnel listens and where it leads.")
        };
        let add_host = app.t("Add SSH host");
        ui.column()
            .fill()
            .items_center()
            .justify_center()
            .gap(12)
            .children(|ui| {
                let muted = ui.theme().muted_foreground;
                let icon_px = super::chrome::icon_px(app, ui, 28.0);
                ui.icon(IconName::ArrowLeftRight)
                    .size(icon_px)
                    .text_color(muted);
                ui.heading(&heading);
                ui.text(&desc).muted();
                if !has_hosts && ui.button(&add_host).primary().clicked() {
                    app.page = Page::Hosts;
                    app.host_draft = Some(HostDraft::new());
                }
            });
        return;
    }

    // Search & stats toolbar
    let running = app
        .runtime
        .tunnels
        .iter()
        .filter(|r| r.status == TunnelStatus::Running)
        .count();
    let stats = app.tw(
        "{running} running · {saved} saved",
        &[
            ("running", &running.to_string()),
            ("saved", &app.tunnels.len().to_string()),
        ],
    );
    let search_placeholder = app.t("Name, SSH host or target");
    ui.row().w_fill().items_center().gap(12).children(|ui| {
        ui.text_input(&mut app.search)
            .placeholder(&search_placeholder)
            .icon(IconName::Search)
            .clearable()
            .w(320);
        ui.spacer();
        ui.text(&stats).text_sm().muted();
    });

    let query = app.search.trim().to_ascii_lowercase();
    let visible: Vec<_> = app
        .tunnels
        .iter()
        .filter(|t| {
            if query.is_empty() {
                return true;
            }
            let host_name = app
                .host_by_id(t.host_id)
                .map(|h| h.name.as_str())
                .unwrap_or("");
            format!("{} {} {}", t.name, host_name, t.target_host)
                .to_ascii_lowercase()
                .contains(&query)
        })
        .cloned()
        .collect();

    if visible.is_empty() {
        let heading = app.t("No matching tunnels");
        let clear = app.t("Clear search");
        ui.column()
            .fill()
            .items_center()
            .justify_center()
            .gap(10)
            .children(|ui| {
                ui.heading(&heading);
                if ui.button(&clear).outline().clicked() {
                    app.search.clear();
                }
            });
        return;
    }

    let mut open_detail = None;
    let mut edit_tunnel = None;
    let mut delete_tunnel = None;
    let mut action_cmd: Option<(uuid::Uuid, &'static str)> = None;

    let theme = ui.theme();
    ui.scroll().fill().scrollbar(Scrollbar::Never).children(|ui| {
        ui.column().w_fill().gap(10).pr(6).children(|ui| {
            for t in &visible {
                let host = app.host_by_id(t.host_id).cloned();
                let rt_state = app.runtime_for(t.id).cloned();
                let status = rt_state
                    .as_ref()
                    .map(|r| r.status)
                    .unwrap_or(TunnelStatus::Stopped);
                let busy = app.busy_tunnel == Some(t.id);
                let status_label = app.t(status_key(status));
                let auto_start_label = app.t("Auto-start");
                let listen_label = match t.kind {
                    ForwardKind::Remote => app.t("Remote listener"),
                    ForwardKind::Dynamic => app.t("Local SOCKS5 listener"),
                    ForwardKind::Local => app.t("Local listener"),
                };
                let ssh_host_label = format!(
                    "{} · {}",
                    app.t("SSH host"),
                    host.as_ref()
                        .map(|h| h.name.clone())
                        .unwrap_or_else(|| app.t("Missing host"))
                );
                let ssh_endpoint = host
                    .as_ref()
                    .map(|h| endpoint(&h.hostname, h.ssh_port))
                    .unwrap_or_else(|| app.t("Not configured"));
                let target_label = if t.kind == ForwardKind::Remote {
                    app.t("Local target")
                } else {
                    app.t("Remote target")
                };
                let arrow = if t.kind == ForwardKind::Remote {
                    "←"
                } else {
                    "→"
                };

                let footer_note = if status == TunnelStatus::Retrying
                    && let Some(next_at) = rt_state.as_ref().and_then(|r| r.next_retry_at)
                {
                    let formatted = format_local_time_ms(next_at);
                    app.tw("Next retry around {time}", &[("time", &formatted)])
                } else if let Some(hops) = host.as_ref().map(|h| h.jump_chain.len()).filter(|&n| n > 0)
                {
                    app.tw(
                        "{count} configured jump hops",
                        &[("count", &hops.to_string())],
                    )
                } else if t.kind == ForwardKind::Dynamic {
                    app.t("SOCKS5 · TCP CONNECT")
                } else {
                    app.t("SSH encrypted transport")
                };

                let edit_lbl = app.t("Edit");
                let del_lbl = app.t("Delete");
                let restart_lbl = app.t("Restart");
                let toggle_lbl = if busy {
                    app.t("Working…")
                } else if can_stop(status) {
                    app.t("Stop")
                } else {
                    app.t("Start")
                };

                ui.key(t.id, |ui| {
                    ui.card().w_fill().gap(10).children(|ui| {
                        // Row heading
                        ui.row().w_fill().items_center().gap(8).children(|ui| {
                            ui.badge(mode_badge(t.kind)).primary();
                            if ui
                                .button(format!("{} ↗", t.name))
                                .ghost()
                                .clicked()
                            {
                                open_detail = Some(t.id);
                            }
                            if t.auto_start {
                                ui.badge(&auto_start_label);
                            }
                            ui.spacer();
                            ui.badge(&status_label).tone(status_tone(status));
                        });

                        // Route strip
                        ui.container(
                            Style::row()
                                .w_fill()
                                .bg(theme.muted)
                                .rounded(8)
                                .px(12)
                                .py(8)
                                .gap(12)
                                .items_center(),
                        )
                        .children(|ui| {
                            ui.column().gap(2).children(|ui| {
                                ui.text(&listen_label).text_sm().muted();
                                ui.text(endpoint(&t.listen_address, t.listen_port)).mono();
                            });
                            ui.text(arrow).muted();
                            ui.column().gap(2).children(|ui| {
                                ui.text(&ssh_host_label).text_sm().muted();
                                ui.text(&ssh_endpoint).mono();
                            });
                            if t.kind != ForwardKind::Dynamic {
                                ui.text(arrow).muted();
                                ui.column().gap(2).children(|ui| {
                                    ui.text(&target_label).text_sm().muted();
                                    ui.text(endpoint(&t.target_host, t.target_port)).mono();
                                });
                            }
                        });

                        // Remote notice / error
                        if t.kind == ForwardKind::Remote && status == TunnelStatus::Running {
                            let hint = app.t("Forward established · External reachability not verified. The server may restrict the bind address; check from a separate machine.");
                            ui.text(&hint).text_sm().muted();
                        }
                        if let Some(err) = rt_state.as_ref().and_then(|r| r.last_error.as_deref()) {
                            let translated = app.t(err);
                            ui.alert(&translated).danger();
                        }

                        // Footer & controls
                        ui.row().w_fill().items_center().gap(8).children(|ui| {
                            ui.text(&footer_note).text_sm().muted();
                            ui.spacer();
                            if ui.button(&edit_lbl).ghost().small().disabled(busy).clicked() {
                                edit_tunnel = Some(t.clone());
                            }
                            if ui.button(&del_lbl).ghost().small().disabled(busy).clicked() {
                                delete_tunnel = Some(DeleteTarget {
                                    kind: DeleteKind::Tunnel,
                                    id: t.id,
                                    name: t.name.clone(),
                                });
                            }
                            if status == TunnelStatus::Running
                                && ui
                                    .button(&restart_lbl)
                                    .outline()
                                    .small()
                                    .icon(IconName::Refresh)
                                    .disabled(busy)
                                    .clicked()
                            {
                                action_cmd = Some((t.id, "restart"));
                            }
                            let is_stop = can_stop(status);
                            let mut btn = ui.button(&toggle_lbl).small().disabled(busy);
                            btn = if is_stop {
                                btn.outline().icon(IconName::Stop)
                            } else {
                                btn.primary().icon(IconName::Play)
                            };
                            if btn.clicked() {
                                action_cmd = Some((t.id, if is_stop { "stop" } else { "start" }));
                            }
                        });
                    });
                });
            }
        });
    });

    if let Some(id) = open_detail {
        app.select_detail(id);
    }
    if let Some(t) = edit_tunnel {
        app.tunnel_draft = Some(TunnelDraft::from_tunnel(&t));
    }
    if let Some(del) = delete_tunnel {
        app.deletion = Some(del);
        app.delete_error.clear();
    }
    if let Some((id, cmd)) = action_cmd {
        app.busy_tunnel = Some(id);
        app.error.clear();
        match cmd {
            "start" => app.bridge.start_tunnel(id),
            "stop" => app.bridge.stop_tunnel(id),
            "restart" => app.bridge.restart_tunnel(id),
            _ => {}
        }
    }
}
