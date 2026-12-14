//! Settings page: appearance, type size, Windows startup, and auto-reconnect.

use super::TunnelWardenApp;
use super::chrome;
use cpui::Ui;
use tunnelwarden_core::{dto::AppearancePref, i18n::Language};

pub fn render(app: &mut TunnelWardenApp, ui: &mut Ui<'_>) {
    let title = app.t("Settings");
    let subtitle = app.t("Appearance, startup and connection behavior.");

    ui.column().w_fill().gap(2).children(|ui| {
        ui.title(&title);
        ui.text(&subtitle).muted();
    });

    let ui_heading = app.t("Interface");
    let appearance_lbl = app.t("Appearance");
    let appearance_hint = app.t("Light, dark, or the same appearance as Windows.");
    let text_lbl = app.t("Text size");
    let text_hint = app.t("Automatic picks a larger size on a higher-density display.");
    let icon_lbl = app.t("Icon size");
    let icon_hint = app.t("Automatic picks a larger icon on a higher-density display. The title bar, sidebar and page icons use it. Button icons follow the text size.");
    let automatic = app.t("Automatic");
    let light = app.t("Light");
    let dark = app.t("Dark");
    let dpi = ui.scale_factor();
    let font_now = chrome::resolve_font_size(app.settings.font_size, dpi);
    let icon_now = chrome::resolve_icon_scale(app.settings.icon_scale_pct, dpi);
    let font_now_lbl = app.tw("Now {size} px.", &[("size", &format!("{font_now:.0}"))]);
    let icon_now_lbl = app.tw(
        "Now {percent}%.",
        &[("percent", &format!("{:.0}", icon_now * 100.0))],
    );

    let lang_heading = app.t("Language");
    let lang_label = app.t("Display language");
    let lang_hint = app.t("Chinese systems use Chinese; all other system languages use English.");
    let opt_system = app.t("Follow system");

    let startup_heading = app.t("Startup & window");
    let launch_lbl = app.t("Launch at Windows login");
    let launch_hint = app.t("Starts the Rust runtime and tray without opening the interface.");
    let tray_lbl = app.t("Keep running when the window closes");
    let tray_hint = app.t("Releases the interface window and buffers. The tray can reopen it or quit and stop tunnels.");

    let recovery_heading = app.t("Recovery");
    let reconnect_lbl = app.t("Reconnect after a connection drops");
    let reconnect_hint =
        app.t("Retries at 15, 30, 60, then 120 seconds. Manually stopping a tunnel cancels retry.");
    let autostart_hint = app.t("Auto-start is set per tunnel. Enabled tunnels start when the app process starts and retry failed starts independently of this setting.");

    let saved_lbl = app.t("Settings saved");
    let save_lbl = if app.busy_settings {
        app.t("Saving…")
    } else {
        app.t("Save settings")
    };

    let mut save_clicked = false;
    let mut changed = false;

    ui.scroll().fill().children(|ui| {
        ui.column().w_fill().gap(14).pr(6).children(|ui| {
            ui.card().w_fill().gap(10).children(|ui| {
                ui.heading(&ui_heading);
                ui.field(&appearance_lbl)
                    .description(&appearance_hint)
                    .children(|ui| {
                        let opts = [
                            (AppearancePref::System, opt_system.as_str()),
                            (AppearancePref::Light, light.as_str()),
                            (AppearancePref::Dark, dark.as_str()),
                        ];
                        if ui
                            .select(&mut app.settings.appearance, &opts)
                            .w(220)
                            .changed()
                        {
                            changed = true;
                        }
                    });
                ui.field(&text_lbl).description(&text_hint).children(|ui| {
                    let opts = [
                        (0, automatic.as_str()),
                        (14, "14"),
                        (15, "15"),
                        (16, "16"),
                        (17, "17"),
                        (18, "18"),
                        (20, "20"),
                        (22, "22"),
                    ];
                    if ui
                        .select(&mut app.settings.font_size, &opts)
                        .w(220)
                        .changed()
                    {
                        changed = true;
                    }
                });
                ui.text(&font_now_lbl).text_sm().muted();
                ui.field(&icon_lbl).description(&icon_hint).children(|ui| {
                    let opts = [
                        (0, automatic.as_str()),
                        (90, "90%"),
                        (100, "100%"),
                        (110, "110%"),
                        (125, "125%"),
                        (140, "140%"),
                        (160, "160%"),
                    ];
                    if ui
                        .select(&mut app.settings.icon_scale_pct, &opts)
                        .w(220)
                        .changed()
                    {
                        changed = true;
                    }
                });
                ui.text(&icon_now_lbl).text_sm().muted();
            });

            // Language section
            ui.card().w_fill().gap(10).children(|ui| {
                ui.heading(&lang_heading);
                ui.field(&lang_label)
                    .description(&lang_hint)
                    .children(|ui| {
                        let opts = [
                            (Language::System, opt_system.as_str()),
                            (Language::Chinese, "简体中文"),
                            (Language::English, "English"),
                        ];
                        if ui
                            .select(&mut app.settings.language, &opts)
                            .w(220)
                            .changed()
                        {
                            changed = true;
                        }
                    });
            });

            // Startup & window section
            ui.card().w_fill().gap(10).children(|ui| {
                ui.heading(&startup_heading);
                ui.column().w_fill().gap(2).children(|ui| {
                    if ui
                        .checkbox(&mut app.settings.launch_at_login, &launch_lbl)
                        .changed()
                    {
                        changed = true;
                    }
                    ui.text(&launch_hint).text_sm().muted();
                });
                ui.column().w_fill().gap(2).children(|ui| {
                    if ui
                        .checkbox(&mut app.settings.close_to_tray, &tray_lbl)
                        .changed()
                    {
                        changed = true;
                    }
                    ui.text(&tray_hint).text_sm().muted();
                });
            });

            // Recovery section
            ui.card().w_fill().gap(10).children(|ui| {
                ui.heading(&recovery_heading);
                ui.column().w_fill().gap(2).children(|ui| {
                    if ui
                        .checkbox(&mut app.settings.auto_reconnect, &reconnect_lbl)
                        .changed()
                    {
                        changed = true;
                    }
                    ui.text(&reconnect_hint).text_sm().muted();
                });
                ui.text(&autostart_hint).text_sm().muted();
            });

            // Footer actions
            ui.row().w_fill().items_center().gap(12).children(|ui| {
                let success = ui.theme().success;
                if app.settings_saved {
                    ui.text(&saved_lbl).text_color(success);
                }
                ui.spacer();
                if ui
                    .button(&save_lbl)
                    .primary()
                    .disabled(app.busy_settings)
                    .clicked()
                {
                    save_clicked = true;
                }
            });
        });
    });

    if changed {
        app.settings_saved = false;
    }
    if save_clicked {
        app.busy_settings = true;
        app.settings_saved = false;
        app.error.clear();
        app.bridge.save_settings(app.settings.clone());
    }
}
