//! Session logs page and diagnostic report export via CPUI's native file dialog.

use super::{LogLevelFilter, TunnelWardenApp, format_rfc3339_local};
use cpui::{FileDialog, IconName, Style, Tone, Ui};
use tunnelwarden_core::dto::LogEntry;

const EXPORT_DIALOG_KEY: &str = "export_diagnostics";

pub fn render(app: &mut TunnelWardenApp, ui: &mut Ui<'_>) {
    let title = app.t("Logs");
    let subtitle = app.t("Recent activity from this session.");

    ui.column().w_fill().gap(2).children(|ui| {
        ui.title(&title);
        ui.text(&subtitle).muted();
    });

    // Toolbar
    let level_lbl = app.t("Level");
    let opt_all = app.t("All activity");
    let opt_info = app.t("Info");
    let opt_warn = app.t("Warnings");
    let opt_err = app.t("Errors");
    let retained = app.tw(
        "{count} / 1,000 retained",
        &[("count", &app.logs.len().to_string())],
    );
    let export_lbl = if app.busy_export {
        app.t("Exporting…")
    } else {
        app.t("Export diagnostics")
    };
    let filter_name = app.t("Diagnostic report");

    let mut trigger_export = false;
    ui.row().w_fill().items_center().gap(12).children(|ui| {
        ui.text(&level_lbl).text_sm().muted();
        let opts = [
            (LogLevelFilter::All, opt_all.as_str()),
            (LogLevelFilter::Info, opt_info.as_str()),
            (LogLevelFilter::Warn, opt_warn.as_str()),
            (LogLevelFilter::Error, opt_err.as_str()),
        ];
        ui.select(&mut app.log_filter, &opts).small().w(160);
        ui.text(&retained).text_sm().muted();
        ui.spacer();
        if ui
            .button(&export_lbl)
            .outline()
            .icon(IconName::Download)
            .disabled(app.busy_export)
            .clicked()
        {
            trigger_export = true;
        }
    });

    if trigger_export {
        app.error.clear();
        app.export_path.clear();
        let dialog = FileDialog::save_file()
            .file_name("TunnelWarden-diagnostics.json")
            .filter(&filter_name, &["json"]);
        ui.show_file_dialog(EXPORT_DIALOG_KEY, dialog);
    }
    if let Some([path]) = ui.file_dialog_result(EXPORT_DIALOG_KEY) {
        let path = path.clone();
        app.busy_export = true;
        app.bridge.export_diagnostics(path);
    }

    let hint = app.t("Export includes retained logs across app restarts, SSH health, fault snapshots and recovery attempts. Logs rotate across four 5 MiB files. Credentials and private keys are excluded; addresses and error details may remain. Review before sharing.");
    ui.text(&hint).text_sm().muted();

    if !app.export_path.is_empty() {
        let saved = app.tw("Report saved to {path}", &[("path", &app.export_path)]);
        ui.alert(&saved).success();
    }

    let visible: Vec<LogEntry> = app
        .logs
        .iter()
        .rev()
        .filter(|e| match app.log_filter {
            LogLevelFilter::All => true,
            LogLevelFilter::Info => e.level == "info",
            LogLevelFilter::Warn => e.level == "warn",
            LogLevelFilter::Error => e.level == "error",
        })
        .cloned()
        .collect();

    if visible.is_empty() {
        let heading = app.t("No activity to show");
        let desc = app.t("Tunnel state changes and errors appear here.");
        ui.column()
            .fill()
            .items_center()
            .justify_center()
            .gap(8)
            .children(|ui| {
                ui.heading(&heading);
                ui.text(&desc).muted();
            });
        return;
    }

    // Virtualized list for smooth scrolling across up to 1,000 log entries
    ui.list(visible.len())
        .estimated_row_height(64)
        .fill()
        .bordered()
        .rounded_md()
        .show(|ui, idx| {
            let entry = &visible[idx];
            ui.container(Style::column().w_fill().px(12).py(8))
                .children(|ui| {
                    render_log_row(app, ui, entry, true);
                });
        });
}

pub fn render_log_row(
    app: &mut TunnelWardenApp,
    ui: &mut Ui<'_>,
    entry: &LogEntry,
    show_tunnel_name: bool,
) {
    let time = format_rfc3339_local(&entry.timestamp);
    let level_tone = match entry.level.as_str() {
        "error" => Tone::Danger,
        "warn" => Tone::Warning,
        _ => Tone::Neutral,
    };
    let level_text = app.t(&entry.level);
    let tunnel_prefix = if show_tunnel_name {
        entry.tunnel_id.map(|id| {
            app.tunnels
                .iter()
                .find(|t| t.id == id)
                .map(|t| t.name.clone())
                .unwrap_or_else(|| app.t("Deleted tunnel"))
        })
    } else {
        None
    };
    let message = app.t(&entry.message);
    let has_details =
        !entry.source.is_empty() || !entry.session_id.is_empty() || !entry.fields.is_empty();
    let details_title = app.t("Diagnostic details");
    let source_lbl = app.t("Source");
    let session_lbl = app.t("App session");

    ui.key(entry.id, |ui| {
        ui.column().w_fill().gap(4).children(|ui| {
            ui.row().w_fill().items_center().gap(8).children(|ui| {
                ui.text(&time).text_sm().mono().muted();
                ui.badge(&level_text).tone(level_tone);
                if let Some(name) = &tunnel_prefix {
                    ui.text(format!("{name} ·")).font_semibold();
                }
                ui.text(&message).selectable();
            });

            if has_details {
                let mut open = app.expanded_logs.contains(&entry.id);
                ui.collapsible(&details_title)
                    .open(&mut open)
                    .children(|ui| {
                        ui.column().w_fill().pl(16).gap(3).children(|ui| {
                            if !entry.source.is_empty() {
                                detail_kv(ui, &source_lbl, &entry.source);
                            }
                            if !entry.session_id.is_empty() {
                                detail_kv(ui, &session_lbl, &entry.session_id);
                            }
                            for (k, v) in &entry.fields {
                                let label = app.t(k);
                                detail_kv(ui, &label, v);
                            }
                        });
                    });
                if open {
                    app.expanded_logs.insert(entry.id);
                } else {
                    app.expanded_logs.remove(&entry.id);
                }
            }
        });
    });
}

fn detail_kv(ui: &mut Ui<'_>, k: &str, v: &str) {
    ui.row().w_fill().gap(8).children(|ui| {
        ui.text(k).text_sm().muted().w(160);
        ui.text(v).text_sm().mono().selectable();
    });
}
