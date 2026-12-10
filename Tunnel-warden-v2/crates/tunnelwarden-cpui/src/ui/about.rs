//! About page: version, Oryxis provenance, source link, NOTICE & AGPL license.

use super::{APP_VERSION, ORYXIS_COMMIT, TunnelWardenApp};
use crate::platform;
use cpui::{IconName, Ui};

const LICENSE_TEXT: &str = include_str!("../../../../LICENSE");
const NOTICE_ORYXIS: &str = include_str!("../../../../NOTICE.ORYXIS");

pub fn render(app: &mut TunnelWardenApp, ui: &mut Ui<'_>) {
    let title = app.t("About");
    let subtitle = app.t("A focused utility, powered by Oryxis.");
    let tagline = app.t("Persistent SSH tunnels. A small, dedicated desktop utility.");
    let oryxis_desc = app.t("SSH transport, authentication, jump routes and forwarding are provided by Oryxis. The standalone forwarding runtime is adapted from its application.");
    let source_lbl = app.t("Source & releases");
    let upstream_lbl = app.t("Oryxis upstream");
    let license_lbl = app.t("License");
    let notice_lbl = app.t("Oryxis attribution");
    let agpl_lbl = app.t("GNU Affero General Public License");

    let mut open_repo = false;

    ui.column().w_fill().gap(2).children(|ui| {
        ui.title(&title);
        ui.text(&subtitle).muted();
    });

    ui.scroll().fill().children(|ui| {
        ui.column().w_fill().gap(14).pr(6).children(|ui| {
            ui.card().w_fill().gap(10).children(|ui| {
                let accent = ui.theme().accent;
                let icon_px = super::chrome::icon_px(app, ui, 20.0);
                ui.row().items_center().gap(10).children(|ui| {
                    ui.icon(IconName::ArrowLeftRight)
                        .size(icon_px)
                        .text_color(accent);
                    ui.heading(format!("TunnelWarden v{APP_VERSION}"));
                    ui.badge("CPUI").primary();
                });
                ui.text(&tagline).muted();
                ui.text(&oryxis_desc);
                ui.separator();

                ui.row().w_fill().items_center().gap(12).children(|ui| {
                    ui.text(&source_lbl).text_sm().muted().w(160);
                    if ui
                        .button("github.com/wadaxiyang/TunnelWarden")
                        .link()
                        .icon_end(IconName::ExternalLink)
                        .clicked()
                    {
                        open_repo = true;
                    }
                });
                ui.row().w_fill().items_center().gap(12).children(|ui| {
                    ui.text(&upstream_lbl).text_sm().muted().w(160);
                    ui.text(ORYXIS_COMMIT).mono().text_sm().selectable();
                });
                ui.row().w_fill().items_center().gap(12).children(|ui| {
                    ui.text(&license_lbl).text_sm().muted().w(160);
                    ui.text("GNU AGPL-3.0-or-later");
                });
            });

            ui.card().w_fill().children(|ui| {
                ui.collapsible(&notice_lbl).children(|ui| {
                    ui.text(NOTICE_ORYXIS).mono().text_sm().selectable();
                });
            });

            ui.card().w_fill().children(|ui| {
                ui.collapsible(&agpl_lbl).children(|ui| {
                    ui.text(LICENSE_TEXT).mono().text_sm().selectable();
                });
            });
        });
    });

    if open_repo && let Err(e) = platform::open_source_repo() {
        app.error = e;
    }
}
