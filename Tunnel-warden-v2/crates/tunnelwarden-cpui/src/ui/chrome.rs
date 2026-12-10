//! Self-drawn window chrome and the display-scale defaults for text and icons.
//!
//! CPUI draws this bar: dragging its empty space moves the window, a double click
//! maximizes it, and the caption buttons call CPUI's window controls.

use super::TunnelWardenApp;
use cpui::{Appearance, CursorIcon, IconName, Theme, Ui};
use tunnelwarden_core::dto::AppearancePref;

/// Body text at a text scale of 1. An explicit setting in 14..=24 wins; otherwise the size
/// grows with the display scale, starting above CPUI's 14 px default.
pub fn resolve_font_size(saved: u16, dpi: f32) -> f32 {
    if (14..=24).contains(&saved) {
        return f32::from(saved);
    }
    let dpi = finite_dpi(dpi);
    (14.0 + dpi * 2.0).round().clamp(16.0, 20.0)
}

/// Multiplier for icons drawn against the body text. An explicit percent in 80..=180 wins;
/// otherwise the icon grows with the display scale.
pub fn resolve_icon_scale(saved_pct: u16, dpi: f32) -> f32 {
    if (80..=180).contains(&saved_pct) {
        return f32::from(saved_pct) / 100.0;
    }
    let dpi = finite_dpi(dpi);
    (1.0 + dpi * 0.08).clamp(1.08, 1.28)
}

/// A standalone icon at `base` px (text scale 1), multiplied by the saved icon scale.
pub fn icon_px(app: &TunnelWardenApp, ui: &Ui<'_>, base: f32) -> f32 {
    let scale = resolve_icon_scale(app.settings.icon_scale_pct, ui.scale_factor());
    (ui.theme().text_size(base) * scale).round().max(12.0)
}

pub fn appearance_of(pref: AppearancePref) -> Appearance {
    match pref {
        AppearancePref::System => Appearance::System,
        AppearancePref::Light => Appearance::Light,
        AppearancePref::Dark => Appearance::Dark,
    }
}

/// Installs the saved appearance and type size. CPUI still applies the system's text scale.
pub fn apply_presentation(app: &TunnelWardenApp, ui: &mut Ui<'_>) {
    let font = resolve_font_size(app.settings.font_size, ui.scale_factor());
    set_font(ui, font);
    ui.set_appearance(appearance_of(app.settings.appearance));
}

pub fn title_bar(app: &TunnelWardenApp, ui: &mut Ui<'_>) {
    let font = resolve_font_size(app.settings.font_size, ui.scale_factor());
    let icons = resolve_icon_scale(app.settings.icon_scale_pct, ui.scale_factor());
    let icon_px = ui.theme().text_size(font + 2.0) * icons;
    let bar_h = (icon_px + 22.0).clamp(40.0, 72.0);
    let theme = ui.theme();
    let title_color = if ui.window_focused() {
        theme.foreground
    } else {
        theme.muted_foreground
    };
    let accent = theme.accent;
    let fg = theme.foreground;
    let muted = theme.muted;
    let danger = theme.danger;
    let maximized = ui.window_maximized();

    let menu_tip = app.t("Window menu");
    let min_tip = app.t("Minimize");
    let max_tip = if maximized {
        app.t("Restore")
    } else {
        app.t("Maximize")
    };
    let close_tip = app.t("Close");
    let max_icon = if maximized {
        IconName::WindowRestore
    } else {
        IconName::WindowMaximize
    };

    let mut menu_at = None;
    let mut minimize = false;
    let mut toggle_max = false;
    let mut close = false;

    ui.column().w_fill().children(|ui| {
        ui.row().w_fill().h(bar_h).items_center().children(|ui| {
            let ((), menu) = caption(ui, icon_px, bar_h, muted, |ui| {
                ui.icon(IconName::ArrowLeftRight)
                    .size(icon_px)
                    .text_color(accent);
            });
            ui.tooltip(&menu, &menu_tip);
            if menu.clicked() {
                let at = menu.rect();
                menu_at = Some((at.x, at.bottom()));
            }

            ui.row()
                .w_fill()
                .h_fill()
                .items_center()
                .px(4)
                .drag_window()
                .children(|ui| {
                    ui.text("TunnelWarden")
                        .font_semibold()
                        .text_color(title_color);
                });

            let ((), min_btn) = caption(ui, icon_px, bar_h, muted, |ui| {
                ui.icon(IconName::Minus).size(icon_px);
            });
            ui.tooltip(&min_btn, &min_tip);
            minimize = min_btn.clicked();

            let ((), max_btn) = caption(ui, icon_px, bar_h, muted, |ui| {
                ui.icon(max_icon).size(icon_px);
            });
            ui.tooltip(&max_btn, &max_tip);
            toggle_max = max_btn.clicked();

            let ((), close_btn) = caption(ui, icon_px, bar_h, danger, |ui| {
                ui.icon(IconName::Close).size(icon_px).text_color(fg);
            });
            ui.tooltip(&close_btn, &close_tip);
            close = close_btn.clicked();
        });
        ui.separator();
    });

    if let Some((x, y)) = menu_at {
        ui.show_window_menu(x, y);
    }
    if minimize {
        ui.minimize_window();
    }
    if toggle_max {
        ui.set_window_maximized(!maximized);
    }
    if close {
        ui.close_window();
    }
}

/// Draws `draw` at `icon_font`, then restores `content_font`. Both sizes are at a text scale of 1.
pub fn with_sidebar_icons(
    ui: &mut Ui<'_>,
    content_font: f32,
    icon_font: f32,
    draw: impl FnOnce(&mut Ui<'_>),
) {
    set_font(ui, icon_font);
    draw(ui);
    set_font(ui, content_font);
}

/// Sidebar type size whose built-in icons match the requested icon scale.
pub fn sidebar_font(content_font: f32, icon_scale: f32) -> f32 {
    ((content_font + 2.0) * icon_scale - 2.0).clamp(13.0, 28.0)
}

fn set_font(ui: &mut Ui<'_>, font: f32) {
    ui.set_themes(
        Theme::light().with_font_size(font),
        Theme::dark().with_font_size(font),
    );
}

fn finite_dpi(dpi: f32) -> f32 {
    if dpi.is_finite() {
        dpi.clamp(1.0, 3.0)
    } else {
        1.0
    }
}

fn caption(
    ui: &mut Ui<'_>,
    icon_px: f32,
    bar_h: f32,
    hover: cpui::Color,
    icon: impl FnOnce(&mut Ui<'_>),
) -> ((), cpui::Response) {
    let width = (icon_px + 28.0).max(46.0);
    let (result, response) = ui
        .row()
        .w(width)
        .h(bar_h)
        .items_center()
        .justify_center()
        .hover(|style| style.bg(hover))
        .children_with_response(icon);
    if response.hovered() {
        ui.set_cursor(CursorIcon::Pointer);
    }
    (result, response)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_grow_with_display_scale_and_explicit_values_win() {
        assert_eq!(resolve_font_size(0, 1.0), 16.0);
        assert!(resolve_font_size(0, 2.0) > resolve_font_size(0, 1.0));
        assert_eq!(resolve_font_size(18, 3.0), 18.0);
        assert_eq!(resolve_font_size(0, f32::NAN), 16.0);

        let compact = resolve_icon_scale(0, 1.0);
        let dense = resolve_icon_scale(0, 2.0);
        assert!(dense > compact);
        assert!((compact - 1.08).abs() < 0.001);
        assert!((resolve_icon_scale(125, 3.0) - 1.25).abs() < 0.001);
        assert!((resolve_icon_scale(0, f32::INFINITY) - resolve_icon_scale(0, 1.0)).abs() < 0.001);
    }
}
