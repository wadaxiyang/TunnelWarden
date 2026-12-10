//! SSH Hosts page.

use super::{DeleteTarget, HostDraft, HostTestState, TunnelWardenApp, endpoint};
use crate::bridge::DeleteKind;
use cpui::{IconName, Style, Ui};
use oryxis_core::models::connection::AuthMethod;
use uuid::Uuid;

pub fn render(app: &mut TunnelWardenApp, ui: &mut Ui<'_>) {
    let title = app.t("SSH Hosts");
    let subtitle = app.t("Connection details and credentials for your tunnels.");
    let new_label = app.t("+ New host");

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
            .clicked()
        {
            app.host_draft = Some(HostDraft::new());
        }
    });

    if app.hosts.is_empty() {
        let heading = app.t("No SSH hosts yet");
        let desc = app.t("Save your server address and SSH authentication. The SSH port is independent of your tunnel ports.");
        ui.column()
            .fill()
            .items_center()
            .justify_center()
            .gap(10)
            .children(|ui| {
                let muted = ui.theme().muted_foreground;
                let icon_px = super::chrome::icon_px(app, ui, 28.0);
                ui.icon(IconName::Server).size(icon_px).text_color(muted);
                ui.heading(&heading);
                ui.text(&desc).muted();
            });
        return;
    }

    let hosts = app.hosts.clone();
    let mut start_test: Option<Uuid> = None;
    let mut cancel_test: Option<Uuid> = None;
    let mut edit_host = None;
    let mut delete_host = None;

    let theme = ui.theme();
    ui.scroll().fill().children(|ui| {
        ui.column().w_fill().gap(10).pr(6).children(|ui| {
            for host in &hosts {
                let initial = host
                    .name
                    .chars()
                    .next()
                    .map(|c| c.to_uppercase().to_string())
                    .unwrap_or_else(|| "H".to_string());
                let auth_text = match host.auth_method {
                    AuthMethod::Key => app.t("Private key file"),
                    AuthMethod::Agent => app.t("SSH agent"),
                    AuthMethod::Auto => app.t("Automatic authentication"),
                    _ => app.t("Password"),
                };
                let route_text = if host.jump_chain.is_empty() {
                    app.t("Direct connection")
                } else {
                    let route = host
                        .jump_chain
                        .iter()
                        .map(|id| {
                            app.host_by_id(*id)
                                .map(|h| h.name.clone())
                                .unwrap_or_else(|| app.t("Missing host"))
                        })
                        .collect::<Vec<_>>()
                        .join(" → ");
                    app.tw("Via {route}", &[("route", &route)])
                };
                let test_state = app.host_tests.get(&host.id).cloned();
                let testing = test_state.as_ref().is_some_and(|s| s.running);
                let test_lbl = app.t("Test connection");
                let cancel_lbl = app.t("Cancel test");
                let edit_lbl = app.t("Edit");
                let del_lbl = app.t("Delete");

                ui.key(host.id, |ui| {
                    ui.card().w_fill().gap(8).children(|ui| {
                        ui.row().w_fill().items_center().gap(12).children(|ui| {
                            ui.container(
                                Style::row()
                                    .w(36)
                                    .h(36)
                                    .bg(theme.accent.alpha(0.14))
                                    .rounded(18)
                                    .items_center()
                                    .justify_center(),
                            )
                            .children(|ui| {
                                ui.text(&initial).font_bold().text_color(theme.accent);
                            });

                            ui.column().gap(2).children(|ui| {
                                ui.heading(&host.name);
                                ui.text(format!(
                                    "{}@{}",
                                    host.username,
                                    endpoint(&host.hostname, host.ssh_port)
                                ))
                                .mono()
                                .text_sm();
                                ui.text(format!("{auth_text} · {route_text}"))
                                    .text_sm()
                                    .muted();
                            });

                            ui.spacer();

                            if testing {
                                if ui.button(&cancel_lbl).outline().small().clicked() {
                                    cancel_test = Some(host.id);
                                }
                            } else if ui.button(&test_lbl).outline().small().clicked() {
                                start_test = Some(host.id);
                            }
                            if ui
                                .button(&edit_lbl)
                                .ghost()
                                .small()
                                .disabled(testing)
                                .clicked()
                            {
                                edit_host = Some(host.clone());
                            }
                            if ui
                                .button(&del_lbl)
                                .ghost()
                                .small()
                                .disabled(testing)
                                .clicked()
                            {
                                delete_host = Some(DeleteTarget {
                                    kind: DeleteKind::Host,
                                    id: host.id,
                                    name: host.name.clone(),
                                });
                            }
                        });

                        if let Some(ts) = &test_state {
                            let msg = app.t(&ts.message);
                            if ts.error {
                                ui.alert(&msg).danger();
                            } else if ts.running {
                                ui.row().items_center().gap(8).children(|ui| {
                                    ui.spinner();
                                    ui.text(&msg).text_sm().muted();
                                });
                            } else {
                                ui.alert(&msg).success();
                            }
                        }
                    });
                });
            }
        });
    });

    if let Some(id) = start_test {
        app.host_tests.insert(
            id,
            HostTestState {
                running: true,
                error: false,
                message: "Connecting and authenticating…".into(),
            },
        );
        app.bridge.test_host(id);
    }
    if let Some(id) = cancel_test {
        app.bridge.cancel_host_test(id);
    }
    if let Some(h) = edit_host {
        app.host_draft = Some(HostDraft::from_host(&h));
    }
    if let Some(del) = delete_host {
        app.deletion = Some(del);
        app.delete_error.clear();
    }
}
