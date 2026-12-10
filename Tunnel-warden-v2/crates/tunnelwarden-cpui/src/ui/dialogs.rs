//! All modal dialogs: Tunnel editor, SSH Host editor, Delete confirmation,
//! SSH Host-Key verification, Private-Key Passphrase unlock, Traffic exact
//! samples, and Close-Interface confirmation.

use super::{TunnelWardenApp, endpoint};
use crate::bridge::DeleteKind;
use cpui::{FileDialog, IconName, Style, Ui};
use oryxis_core::models::{connection::AuthMethod, port_forward_rule::ForwardKind};
use tunnelwarden_core::dto::{HostDto, SaveHost, TunnelDto};
use uuid::Uuid;

const DLG_TUNNEL: &str = "tunnel_editor";
const DLG_HOST: &str = "host_editor";
const DLG_DELETE: &str = "delete_confirm";
const DLG_HOST_KEY: &str = "host_key_prompt";
const DLG_KEY_UNLOCK: &str = "key_unlock_prompt";
const DLG_CLOSE: &str = "close_confirm";
const DLG_SAMPLES: &str = "traffic_samples";
const FILE_KEY_PICKER: &str = "pick_identity_file";

pub fn render_all(app: &mut TunnelWardenApp, ui: &mut Ui<'_>) {
    render_tunnel_editor(app, ui);
    render_host_editor(app, ui);
    render_delete_confirm(app, ui);
    render_host_key_prompt(app, ui);
    render_key_unlock_prompt(app, ui);
    render_close_confirm(app, ui);
    render_traffic_samples(app, ui);
}

fn sync_dialog(ui: &mut Ui<'_>, key: &str, want_open: bool) -> bool {
    let dismissed = ui.dialog_dismissed(key);
    if dismissed {
        return true;
    }
    if want_open && !ui.is_dialog_open(key) {
        ui.open_dialog(key);
    } else if !want_open && ui.is_dialog_open(key) {
        ui.close_dialog(key);
    }
    false
}

fn render_tunnel_editor(app: &mut TunnelWardenApp, ui: &mut Ui<'_>) {
    let want_open = app.tunnel_draft.is_some();
    if sync_dialog(ui, DLG_TUNNEL, want_open) {
        app.tunnel_draft = None;
        return;
    }
    let Some(mut draft) = app.tunnel_draft.clone() else {
        return;
    };

    let title = if draft.is_edit {
        app.t("Edit tunnel")
    } else {
        app.t("New tunnel")
    };
    let mode_local = app.t("Local (-L)");
    let mode_remote = app.t("Remote (-R)");
    let mode_dynamic = app.t("Dynamic (-D)");
    let name_lbl = app.t("Name");
    let name_ph = app.t("Production database");
    let host_lbl = app.t("SSH host profile");
    let listen_heading = match draft.kind {
        ForwardKind::Remote => app.t("Remote listener"),
        ForwardKind::Dynamic => app.t("Local SOCKS listener"),
        ForwardKind::Local => app.t("Local listener"),
    };
    let listen_desc = if draft.kind == ForwardKind::Remote {
        app.t("The SSH server listens here and forwards traffic back to this computer.")
    } else {
        app.t("Applications on this computer connect to this address.")
    };
    let listen_addr_lbl = if draft.kind == ForwardKind::Remote {
        app.t("Remote listen address")
    } else {
        app.t("Local listen address")
    };
    let listen_port_lbl = match draft.kind {
        ForwardKind::Remote => app.t("Remote listen port"),
        ForwardKind::Dynamic => app.t("Local SOCKS port"),
        ForwardKind::Local => app.t("Local listen port"),
    };
    let target_heading = if draft.kind == ForwardKind::Remote {
        app.t("Local target")
    } else {
        app.t("Remote target")
    };
    let target_desc = if draft.kind == ForwardKind::Remote {
        app.t("The destination reached from this computer.")
    } else {
        app.t("The destination reached from the SSH server.")
    };
    let target_host_lbl = if draft.kind == ForwardKind::Remote {
        app.t("Local target host")
    } else {
        app.t("Remote target host")
    };
    let target_port_lbl = if draft.kind == ForwardKind::Remote {
        app.t("Local target port")
    } else {
        app.t("Remote target port")
    };
    let auto_lbl = app.t("Auto-start when TunnelWarden starts");
    let auto_hint = app.t("Requires a verified host key. Encrypted key files need manual unlock after each app restart, or use an external SSH agent.");
    let edit_hint = app.t("Saving an edit stops this tunnel. Start it again when you are ready.");
    let cancel_lbl = app.t("Cancel");
    let save_lbl = if draft.busy {
        app.t("Saving…")
    } else {
        app.t("Save tunnel")
    };

    let host_options: Vec<(Uuid, String)> = app
        .hosts
        .iter()
        .map(|h| (h.id, format!("{} · {}:{}", h.name, h.hostname, h.ssh_port)))
        .collect();
    let mut selected_host = draft
        .host_id
        .or_else(|| host_options.first().map(|(id, _)| *id))
        .unwrap_or_else(Uuid::nil);

    let mut close_clicked = false;
    let mut save_clicked = false;

    ui.dialog(DLG_TUNNEL).title(&title).children(|ui| {
        ui.scroll().max_h(520).w_fill().children(|ui| {
            ui.column().w_fill().gap(12).pr(4).children(|ui| {
                ui.segmented(&mut draft.kind).w_fill().children(|g| {
                    g.item(ForwardKind::Local, &mode_local);
                    g.item(ForwardKind::Remote, &mode_remote);
                    g.item(ForwardKind::Dynamic, &mode_dynamic);
                });

                ui.field(&name_lbl).required().children(|ui| {
                    ui.text_input(&mut draft.name)
                        .placeholder(&name_ph)
                        .max_length(100)
                        .w_fill();
                });

                ui.field(&host_lbl).required().children(|ui| {
                    if host_options.is_empty() {
                        let empty = app.t("Select an SSH host");
                        ui.text(&empty).muted();
                    } else {
                        let pairs: Vec<(Uuid, &str)> = host_options
                            .iter()
                            .map(|(id, s)| (*id, s.as_str()))
                            .collect();
                        ui.select(&mut selected_host, &pairs).w_fill();
                    }
                });

                ui.separator();
                ui.column().w_fill().gap(2).children(|ui| {
                    ui.text(&listen_heading).font_semibold();
                    ui.text(&listen_desc).text_sm().muted();
                });
                ui.grid_cols(2).w_fill().gap(10).children(|ui| {
                    ui.field(&listen_addr_lbl).children(|ui| {
                        ui.text_input(&mut draft.listen_address)
                            .placeholder("127.0.0.1")
                            .w_fill();
                    });
                    ui.field(&listen_port_lbl).required().children(|ui| {
                        ui.number_input(&mut draft.listen_port, 1..=65535).w_fill();
                    });
                });

                if draft.kind == ForwardKind::Remote {
                    let effective_listen = if draft.listen_address.trim().is_empty() {
                        "127.0.0.1"
                    } else {
                        draft.listen_address.trim()
                    };
                    let non_loopback = !matches!(
                        effective_listen.to_ascii_lowercase().as_str(),
                        "localhost" | "::1" | "[::1]"
                    ) && !effective_listen.starts_with("127.");
                    let mut body = app.t("The SSH server must permit remote TCP forwarding (AllowTcpForwarding and PermitListen; account/key restrictions also apply).");
                    if non_loopback {
                        body.push('\n');
                        body.push_str(&app.t("Listening beyond loopback requires server GatewayPorts policy. With OpenSSH, clientspecified permits the requested bind address; yes can force a wildcard bind. The server may refuse or override your requested address."));
                    }
                    body.push('\n');
                    body.push_str(&app.t("A successful forward does not prove external or public access. Check the actual server bind address, firewall/security group, routing/NAT and target service, then connect from a separate external machine."));
                    let heading = app.t("Remote listener requirements");
                    ui.alert(&body).title(&heading);
                }

                if draft.kind != ForwardKind::Dynamic {
                    ui.separator();
                    ui.column().w_fill().gap(2).children(|ui| {
                        ui.text(&target_heading).font_semibold();
                        ui.text(&target_desc).text_sm().muted();
                    });
                    ui.grid_cols(2).w_fill().gap(10).children(|ui| {
                        ui.field(&target_host_lbl).children(|ui| {
                            ui.text_input(&mut draft.target_host)
                                .placeholder("127.0.0.1")
                                .w_fill();
                        });
                        ui.field(&target_port_lbl).required().children(|ui| {
                            ui.number_input(&mut draft.target_port, 1..=65535).w_fill();
                        });
                    });
                }

                ui.separator();
                ui.column().w_fill().gap(2).children(|ui| {
                    ui.checkbox(&mut draft.auto_start, &auto_lbl);
                    ui.text(&auto_hint).text_sm().muted();
                });

                if !draft.error.is_empty() {
                    let msg = app.t(&draft.error);
                    ui.alert(&msg).danger();
                }
                if draft.is_edit {
                    ui.text(&edit_hint).text_sm().muted();
                }

                ui.row().w_fill().justify_end().gap(8).children(|ui| {
                    if ui.button(&cancel_lbl).outline().disabled(draft.busy).clicked() {
                        close_clicked = true;
                    }
                    if ui
                        .button(&save_lbl)
                        .primary()
                        .disabled(draft.busy || host_options.is_empty())
                        .clicked()
                    {
                        save_clicked = true;
                    }
                });
            });
        });
    });

    if close_clicked {
        app.tunnel_draft = None;
        ui.close_dialog(DLG_TUNNEL);
        return;
    }

    draft.host_id = (!selected_host.is_nil()).then_some(selected_host);
    if save_clicked {
        let listen_address = if draft.listen_address.trim().is_empty() {
            "127.0.0.1".to_string()
        } else {
            draft.listen_address.trim().to_string()
        };
        let (target_host, target_port) = if draft.kind == ForwardKind::Dynamic {
            (String::new(), 0)
        } else {
            let th = if draft.target_host.trim().is_empty() {
                "127.0.0.1".to_string()
            } else {
                draft.target_host.trim().to_string()
            };
            (th, draft.target_port)
        };
        draft.busy = true;
        draft.error.clear();
        let dto = TunnelDto {
            id: draft.id,
            name: draft.name.clone(),
            kind: draft.kind,
            host_id: selected_host,
            listen_address,
            listen_port: draft.listen_port,
            target_host,
            target_port,
            auto_start: draft.auto_start,
        };
        app.tunnel_draft = Some(draft);
        app.bridge.save_tunnel(dto);
    } else {
        app.tunnel_draft = Some(draft);
    }
}

fn render_host_editor(app: &mut TunnelWardenApp, ui: &mut Ui<'_>) {
    let want_open = app.host_draft.is_some();
    if sync_dialog(ui, DLG_HOST, want_open) {
        app.host_draft = None;
        return;
    }
    let Some(mut draft) = app.host_draft.clone() else {
        return;
    };

    if let Some([path]) = ui.file_dialog_result(FILE_KEY_PICKER) {
        draft.identity_file = path.to_string_lossy().into_owned();
    }

    let title = if draft.is_edit {
        app.t("Edit SSH host")
    } else {
        app.t("New SSH host")
    };
    let name_lbl = app.t("Name");
    let name_ph = app.t("Production gateway");
    let host_lbl = app.t("Hostname / IP");
    let port_lbl = app.t("SSH port");
    let user_lbl = app.t("Username");
    let auth_lbl = app.t("Authentication method");
    let auth_agent = app.t("SSH agent");
    let auth_key = app.t("Private key file");
    let auth_pass = app.t("Password");
    let auth_auto = app.t("Automatic (key / agent / password)");
    let key_hint = app.t("OpenSSH / PEM / PuTTY PPK file. Encrypted keys ask for a passphrase when you test or connect. Unlock lasts until the app quits; the passphrase is never saved.");
    let pass_lbl = if draft.has_password {
        app.t("Replace stored password (optional)")
    } else {
        app.t("Password")
    };
    let pass_hint = if draft.has_password {
        app.t("Leave blank to keep the password saved in Windows Credential Manager.")
    } else {
        app.t("Stored in Windows Credential Manager, never in the configuration file.")
    };
    let remove_pw_lbl = app.t("Remove the stored password");
    let agent_hint =
        app.t("Uses the Windows OpenSSH agent or an available Pageant / KeePassXC agent.");
    let jump_heading = app.t("Jump route");
    let jump_desc =
        app.t("Optional hops, in connection order. Each hop uses its own saved credentials.");
    let add_hop_lbl = app.t("Add hop");
    let no_hops = app.t("No other hosts available");
    let keepalive_lbl = app.t("Keepalive interval (seconds)");
    let keepalive_hint = app.t("0 disables SSH keepalive. Default: 30 seconds.");
    let edit_hint = app.t("Stop tunnels using this host or its jump route before saving changes.");
    let cancel_lbl = app.t("Cancel");
    let save_lbl = if draft.busy {
        app.t("Saving…")
    } else {
        app.t("Save host")
    };

    let candidates: Vec<(Uuid, String)> = app
        .hosts
        .iter()
        .filter(|h| h.id != draft.id && !draft.jump_chain.contains(&h.id))
        .map(|h| (h.id, h.name.clone()))
        .collect();
    if draft
        .selected_hop
        .is_none_or(|id| !candidates.iter().any(|(c, _)| *c == id))
    {
        draft.selected_hop = candidates.first().map(|(id, _)| *id);
    }

    let mut close_clicked = false;
    let mut save_clicked = false;
    let mut pick_key_file = false;

    ui.dialog(DLG_HOST).title(&title).children(|ui| {
        ui.scroll().max_h(540).w_fill().children(|ui| {
            ui.column().w_fill().gap(12).pr(4).children(|ui| {
                ui.field(&name_lbl).required().children(|ui| {
                    ui.text_input(&mut draft.name)
                        .placeholder(&name_ph)
                        .max_length(100)
                        .w_fill();
                });

                ui.grid_cols(2).w_fill().gap(10).children(|ui| {
                    ui.field(&host_lbl).required().children(|ui| {
                        ui.text_input(&mut draft.hostname)
                            .placeholder("server.example.com")
                            .w_fill();
                    });
                    ui.field(&port_lbl).required().children(|ui| {
                        ui.number_input(&mut draft.ssh_port, 1..=65535).w_fill();
                    });
                });

                ui.grid_cols(2).w_fill().gap(10).children(|ui| {
                    ui.field(&user_lbl).required().children(|ui| {
                        ui.text_input(&mut draft.username)
                            .placeholder("deploy")
                            .w_fill();
                    });
                    ui.field(&auth_lbl).children(|ui| {
                        let opts = [
                            (AuthMethod::Agent, auth_agent.as_str()),
                            (AuthMethod::Key, auth_key.as_str()),
                            (AuthMethod::Password, auth_pass.as_str()),
                            (AuthMethod::Auto, auth_auto.as_str()),
                        ];
                        ui.select(&mut draft.auth_method, &opts).w_fill();
                    });
                });

                if matches!(draft.auth_method, AuthMethod::Key | AuthMethod::Auto) {
                    ui.field(&auth_key)
                        .description(&key_hint)
                        .when(draft.auth_method == AuthMethod::Key, |f| f.required())
                        .children(|ui| {
                            ui.row().w_fill().gap(6).children(|ui| {
                                ui.text_input(&mut draft.identity_file)
                                    .placeholder(r"C:\Users\you\.ssh\id_ed25519")
                                    .w_fill();
                                if ui.button("…").outline().small().clicked() {
                                    pick_key_file = true;
                                }
                            });
                        });
                }

                if draft.auth_method != AuthMethod::Agent {
                    ui.field(&pass_lbl)
                        .description(&pass_hint)
                        .when(
                            draft.auth_method == AuthMethod::Password
                                && !draft.has_password
                                && !draft.clear_password,
                            |f| f.required(),
                        )
                        .children(|ui| {
                            ui.text_input(&mut draft.password)
                                .password()
                                .revealable()
                                .disabled(draft.clear_password)
                                .w_fill();
                        });
                    if draft.has_password {
                        ui.checkbox(&mut draft.clear_password, &remove_pw_lbl);
                    }
                } else {
                    ui.text(&agent_hint).text_sm().muted();
                }

                ui.separator();
                ui.column().w_fill().gap(2).children(|ui| {
                    ui.text(&jump_heading).font_semibold();
                    ui.text(&jump_desc).text_sm().muted();
                });

                let mut move_op: Option<(usize, isize)> = None;
                let mut remove_idx: Option<usize> = None;
                for (index, hop_id) in draft.jump_chain.iter().enumerate() {
                    let hop_name = app
                        .host_by_id(*hop_id)
                        .map(|h| h.name.clone())
                        .unwrap_or_else(|| app.t("Missing host"));
                    ui.key((*hop_id, index), |ui| {
                        ui.row().w_fill().items_center().gap(6).children(|ui| {
                            ui.text(format!("{}. {hop_name}", index + 1));
                            ui.spacer();
                            if ui
                                .button("↑")
                                .ghost()
                                .small()
                                .disabled(index == 0)
                                .clicked()
                            {
                                move_op = Some((index, -1));
                            }
                            if ui
                                .button("↓")
                                .ghost()
                                .small()
                                .disabled(index + 1 >= draft.jump_chain.len())
                                .clicked()
                            {
                                move_op = Some((index, 1));
                            }
                            if ui.button("×").ghost().small().clicked() {
                                remove_idx = Some(index);
                            }
                        });
                    });
                }
                if let Some((idx, delta)) = move_op {
                    let target = (idx as isize + delta) as usize;
                    draft.jump_chain.swap(idx, target);
                }
                if let Some(idx) = remove_idx {
                    draft.jump_chain.remove(idx);
                }

                if candidates.is_empty() {
                    ui.text(&no_hops).text_sm().muted();
                } else {
                    let mut chosen = draft.selected_hop.unwrap_or(candidates[0].0);
                    let pairs: Vec<(Uuid, &str)> = candidates
                        .iter()
                        .map(|(id, name)| (*id, name.as_str()))
                        .collect();
                    ui.row().w_fill().items_center().gap(8).children(|ui| {
                        ui.select(&mut chosen, &pairs).w_fill();
                        if ui.button(&add_hop_lbl).outline().small().clicked() {
                            draft.jump_chain.push(chosen);
                            draft.selected_hop = None;
                        }
                    });
                    if draft.selected_hop.is_some() {
                        draft.selected_hop = Some(chosen);
                    }
                }

                ui.separator();
                ui.field(&keepalive_lbl)
                    .description(&keepalive_hint)
                    .children(|ui| {
                        ui.number_input(&mut draft.keepalive_seconds, 0..=3600)
                            .w(160);
                    });

                if !draft.error.is_empty() {
                    let msg = app.t(&draft.error);
                    ui.alert(&msg).danger();
                }
                if draft.is_edit {
                    ui.text(&edit_hint).text_sm().muted();
                }

                ui.row().w_fill().justify_end().gap(8).children(|ui| {
                    if ui
                        .button(&cancel_lbl)
                        .outline()
                        .disabled(draft.busy)
                        .clicked()
                    {
                        close_clicked = true;
                    }
                    if ui
                        .button(&save_lbl)
                        .primary()
                        .disabled(draft.busy)
                        .clicked()
                    {
                        save_clicked = true;
                    }
                });
            });
        });
    });

    if pick_key_file {
        ui.show_file_dialog(FILE_KEY_PICKER, FileDialog::open_file());
    }
    if close_clicked {
        app.host_draft = None;
        ui.close_dialog(DLG_HOST);
        return;
    }
    if save_clicked {
        let password = (!draft.password.is_empty()).then(|| draft.password.clone());
        let clear_password = draft.clear_password;
        draft.password.clear();
        draft.busy = true;
        draft.error.clear();
        let profile = HostDto {
            id: draft.id,
            name: draft.name.clone(),
            hostname: draft.hostname.clone(),
            ssh_port: draft.ssh_port,
            username: draft.username.clone(),
            auth_method: draft.auth_method.clone(),
            identity_file: draft.identity_file.clone(),
            jump_chain: draft.jump_chain.clone(),
            keepalive_seconds: draft.keepalive_seconds,
            has_password: draft.has_password,
        };
        app.host_draft = Some(draft);
        app.bridge.save_host(SaveHost {
            profile,
            password,
            clear_password,
        });
    } else {
        app.host_draft = Some(draft);
    }
}

fn render_delete_confirm(app: &mut TunnelWardenApp, ui: &mut Ui<'_>) {
    let want_open = app.deletion.is_some();
    if sync_dialog(ui, DLG_DELETE, want_open) {
        if !app.delete_busy {
            app.deletion = None;
            app.delete_error.clear();
        }
        return;
    }
    let Some(target) = app.deletion.clone() else {
        return;
    };

    let title = match target.kind {
        DeleteKind::Tunnel => app.t("Delete tunnel?"),
        DeleteKind::Host => app.t("Delete host?"),
    };
    let detail = match target.kind {
        DeleteKind::Tunnel => {
            app.t("Its active listener and connections will be stopped before removal.")
        }
        DeleteKind::Host => app.t("Its saved password will also be removed."),
    };
    let body = format!(
        "{} {detail}",
        app.tw("Delete {name}?", &[("name", &target.name)])
    );
    let cancel_lbl = app.t("Cancel");
    let delete_lbl = if app.delete_busy {
        app.t("Deleting…")
    } else {
        app.t("Delete")
    };

    let mut cancel_clicked = false;
    let mut confirm_clicked = false;

    ui.dialog(DLG_DELETE).title(&title).children(|ui| {
        ui.column().w_fill().gap(12).children(|ui| {
            ui.text(&body);
            if !app.delete_error.is_empty() {
                let err = app.t(&app.delete_error);
                ui.alert(&err).danger();
            }
            ui.row().w_fill().justify_end().gap(8).children(|ui| {
                if ui
                    .button(&cancel_lbl)
                    .outline()
                    .disabled(app.delete_busy)
                    .clicked()
                {
                    cancel_clicked = true;
                }
                if ui
                    .button(&delete_lbl)
                    .danger()
                    .icon(IconName::Trash)
                    .disabled(app.delete_busy)
                    .clicked()
                {
                    confirm_clicked = true;
                }
            });
        });
    });

    if cancel_clicked {
        app.deletion = None;
        app.delete_error.clear();
        ui.close_dialog(DLG_DELETE);
    } else if confirm_clicked {
        app.delete_busy = true;
        app.delete_error.clear();
        match target.kind {
            DeleteKind::Host => app.bridge.delete_host(target.id),
            DeleteKind::Tunnel => app.bridge.delete_tunnel(target.id),
        }
    }
}

fn render_host_key_prompt(app: &mut TunnelWardenApp, ui: &mut Ui<'_>) {
    let prompt = app.host_key_prompts.first().cloned();
    if sync_dialog(ui, DLG_HOST_KEY, prompt.is_some()) {
        if let Some(q) = prompt {
            let _ = app.bridge.service.prompts.respond(q.id, false);
        }
        return;
    }
    let Some(q) = prompt else {
        return;
    };

    let changed = q.old_fingerprint.is_some();
    let title = if changed {
        app.t("SSH host key has changed")
    } else {
        app.t("Verify SSH host key")
    };
    let desc = if changed {
        app.t("The server presented a different host key. Confirm the change with the server administrator before continuing.")
    } else {
        app.t("Verify this fingerprint with the server administrator or another trusted source before connecting.")
    };
    let server_lbl = app.t("SSH server");
    let algo_lbl = app.t("Algorithm");
    let fp_lbl = app.t("Fingerprint");
    let old_lbl = app.t("Previously trusted");
    let reject_lbl = app.t("Reject");
    let trust_lbl = app.t("Trust and connect");

    let mut choice: Option<bool> = None;

    ui.dialog(DLG_HOST_KEY).title(&title).children(|ui| {
        ui.column().w_fill().gap(12).children(|ui| {
            if changed {
                ui.alert(&desc).danger();
            } else {
                ui.text(&desc);
            }
            ui.column().w_fill().gap(6).children(|ui| {
                prompt_kv(ui, &server_lbl, &endpoint(&q.hostname, q.port), true);
                prompt_kv(ui, &algo_lbl, &q.key_type, true);
                prompt_kv(ui, &fp_lbl, &q.fingerprint, true);
                if let Some(old) = &q.old_fingerprint {
                    prompt_kv(ui, &old_lbl, old, true);
                }
            });
            if !app.host_key_error.is_empty() {
                let err = app.t(&app.host_key_error);
                ui.alert(&err).danger();
            }
            ui.row().w_fill().justify_end().gap(8).children(|ui| {
                if ui
                    .button(&reject_lbl)
                    .outline()
                    .disabled(app.host_key_busy)
                    .clicked()
                {
                    choice = Some(false);
                }
                let mut btn = ui.button(&trust_lbl).disabled(app.host_key_busy);
                btn = if changed { btn.danger() } else { btn.primary() };
                if btn.clicked() {
                    choice = Some(true);
                }
            });
        });
    });

    if let Some(trust) = choice {
        app.host_key_busy = true;
        app.host_key_error.clear();
        match app.bridge.service.prompts.respond(q.id, trust) {
            Ok(()) => {
                app.host_key_prompts = app.bridge.service.prompts.snapshot();
                app.host_key_busy = false;
            }
            Err(e) => {
                app.host_key_error = e;
                app.host_key_busy = false;
            }
        }
    }
}

fn render_key_unlock_prompt(app: &mut TunnelWardenApp, ui: &mut Ui<'_>) {
    let prompt = app.key_prompts.first().cloned();
    if sync_dialog(ui, DLG_KEY_UNLOCK, prompt.is_some()) {
        if let Some(q) = prompt {
            let _ = app.bridge.service.prompts.respond_key(q.id, None);
            app.key_passphrase.clear();
        }
        return;
    }
    let Some(q) = prompt else {
        return;
    };

    let title = app.t("Unlock private key");
    let intro = app.tw(
        "Enter the private-key passphrase for {name}.",
        &[("name", &q.host_name)],
    );
    let pass_lbl = app.t("Private-key passphrase");
    let hint = app.t("The passphrase is never saved. The unlocked key stays in memory until TunnelWarden quits, so background reconnect can continue. Closing the interface does not lock it.");
    let cancel_lbl = app.t("Cancel connection");
    let unlock_lbl = if app.key_busy {
        app.t("Unlocking…")
    } else {
        app.t("Unlock and connect")
    };

    let mut action: Option<bool> = None;

    ui.dialog(DLG_KEY_UNLOCK).title(&title).children(|ui| {
        ui.column().w_fill().gap(12).children(|ui| {
            ui.text(&intro);
            ui.text(&q.identity_file).mono().text_sm().muted();
            ui.field(&pass_lbl).required().children(|ui| {
                ui.text_input(&mut app.key_passphrase)
                    .password()
                    .revealable()
                    .autofocus()
                    .disabled(app.key_busy)
                    .w_fill();
            });
            ui.text(&hint).text_sm().muted();
            if let Some(err) = &q.error {
                let translated = app.t(err);
                ui.alert(&translated).danger();
            }
            if !app.key_error.is_empty() {
                let translated = app.t(&app.key_error);
                ui.alert(&translated).danger();
            }
            ui.row().w_fill().justify_end().gap(8).children(|ui| {
                if ui
                    .button(&cancel_lbl)
                    .outline()
                    .disabled(app.key_busy)
                    .clicked()
                {
                    action = Some(false);
                }
                if ui
                    .button(&unlock_lbl)
                    .primary()
                    .disabled(app.key_busy || app.key_passphrase.is_empty())
                    .clicked()
                {
                    action = Some(true);
                }
            });
        });
    });

    if let Some(submit) = action {
        app.key_busy = true;
        app.key_error.clear();
        let value = submit.then(|| std::mem::take(&mut app.key_passphrase));
        if !submit {
            app.key_passphrase.clear();
        }
        match app.bridge.service.prompts.respond_key(q.id, value) {
            Ok(()) => {
                app.key_prompts = app.bridge.service.prompts.key_snapshot();
                app.key_busy = false;
            }
            Err(e) => {
                app.key_error = e;
                app.key_busy = false;
            }
        }
    }
}

fn render_close_confirm(app: &mut TunnelWardenApp, ui: &mut Ui<'_>) {
    if sync_dialog(ui, DLG_CLOSE, app.close_confirm) {
        app.close_confirm = false;
        return;
    }
    if !app.close_confirm {
        return;
    }

    let title = app.t("Close the interface?");
    let line1 = app.t("Unsaved edits will be discarded. Connection tests and unanswered authentication questions will be cancelled.");
    let line2 = if app.saved_settings.close_to_tray {
        app.t("Running tunnels continue in the background. Open the tray icon to create the interface again.")
    } else {
        app.t("The app will quit and stop tunnels, according to your saved setting.")
    };
    let keep_lbl = app.t("Keep editing");
    let close_lbl = app.t("Close interface");

    let mut keep_clicked = false;
    let mut confirm_close = false;

    ui.dialog(DLG_CLOSE).title(&title).children(|ui| {
        ui.column().w_fill().gap(12).children(|ui| {
            ui.text(&line1);
            ui.text(&line2).muted();
            ui.row().w_fill().justify_end().gap(8).children(|ui| {
                if ui.button(&keep_lbl).outline().clicked() {
                    keep_clicked = true;
                }
                if ui.button(&close_lbl).primary().clicked() {
                    confirm_close = true;
                }
            });
        });
    });

    if keep_clicked {
        app.close_confirm = false;
        ui.close_dialog(DLG_CLOSE);
    } else if confirm_close {
        app.discard_transient_ui_state();
        ui.close_dialog(DLG_CLOSE);
        if app.saved_settings.close_to_tray {
            app.close_bypass = true;
            ui.close_window();
        } else {
            app.start_quit();
        }
    }
}

fn render_traffic_samples(app: &mut TunnelWardenApp, ui: &mut Ui<'_>) {
    let want_open = app.traffic.as_ref().is_some_and(|t| t.show_samples);
    if sync_dialog(ui, DLG_SAMPLES, want_open) {
        if let Some(t) = &mut app.traffic {
            t.show_samples = false;
        }
        return;
    }
    let Some(state) = app.traffic.as_ref() else {
        return;
    };
    if !state.show_samples {
        return;
    }

    let title = app.t("Recent traffic samples");
    let mut hint = app.t("Payload bytes per second; protocol overhead excluded. Collected only while this detail page is visible, up to 5 minutes. Gaps mean no measurement. Counters reset on reconnect; they do not prove final delivery or public reachability.");
    if let Some(sample) = &state.latest_sample {
        hint.push(' ');
        hint.push_str(&app.tw(
            "Current connection age: {seconds} s.",
            &[(
                "seconds",
                &sample.started_at.elapsed().as_secs().to_string(),
            )],
        ));
    }
    let caption = app.t("Latest 20 measurements; — means unavailable");
    let col_time = app.t("Time");
    let col_up = app.t("Upload B/s");
    let col_down = app.t("Download B/s");
    let close_lbl = app.t("Close samples");
    let recent: Vec<_> = state.points.iter().rev().take(20).cloned().collect();

    let mut close_clicked = false;
    ui.dialog(DLG_SAMPLES).title(&title).children(|ui| {
        ui.column().w_fill().gap(10).children(|ui| {
            ui.text(&hint).text_sm().muted();
            ui.text(&caption).text_sm().font_medium();
            ui.scroll()
                .max_h(300)
                .w_fill()
                .bordered()
                .rounded_md()
                .children(|ui| {
                    ui.column().w_fill().p(8).gap(4).children(|ui| {
                        ui.container(Style::row().w_fill().pb(4)).children(|ui| {
                            ui.text(&col_time).text_sm().font_semibold().w(110);
                            ui.text(&col_up).text_sm().font_semibold().w(140);
                            ui.text(&col_down).text_sm().font_semibold();
                        });
                        ui.separator();
                        for pt in &recent {
                            let up = pt
                                .rate
                                .map(|r| format!("{:.2}", r.up))
                                .unwrap_or_else(|| "—".into());
                            let down = pt
                                .rate
                                .map(|r| format!("{:.2}", r.down))
                                .unwrap_or_else(|| "—".into());
                            ui.row().w_fill().children(|ui| {
                                ui.text(&pt.time_label).text_sm().mono().w(110);
                                ui.text(&up).text_sm().mono().w(140);
                                ui.text(&down).text_sm().mono();
                            });
                        }
                    });
                });
            ui.row().w_fill().justify_end().children(|ui| {
                if ui.button(&close_lbl).outline().clicked() {
                    close_clicked = true;
                }
            });
        });
    });

    if close_clicked {
        if let Some(t) = &mut app.traffic {
            t.show_samples = false;
        }
        ui.close_dialog(DLG_SAMPLES);
    }
}

fn prompt_kv(ui: &mut Ui<'_>, k: &str, v: &str, mono: bool) {
    ui.row().w_fill().gap(8).children(|ui| {
        ui.text(k).text_sm().muted().w(140);
        if mono {
            ui.text(v).text_sm().mono().selectable();
        } else {
            ui.text(v).text_sm().selectable();
        }
    });
}
