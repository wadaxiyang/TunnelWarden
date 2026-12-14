//! Platform integration for the CPUI desktop shell (paths, autostart, single
//! instance, system tray, and native Win32 hover panel).

pub mod autostart;
pub mod single_instance;
pub mod tray;
#[cfg(windows)]
pub mod tray_panel;
pub mod tray_view;

use std::path::PathBuf;

const ICON_PNG: &[u8] = include_bytes!("../../assets/icon.png");

/// Application data directory, kept identical to v1 (`%APPDATA%\dev.tunnelwarden.app`)
/// so existing configuration and diagnostic journals migrate seamlessly.
pub fn app_data_dir() -> PathBuf {
    dirs::data_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("dev.tunnelwarden.app")
}

/// Decode the embedded application icon into RGBA8 pixels for `tray-icon`.
pub fn app_icon_rgba() -> Option<(Vec<u8>, u32, u32)> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(ICON_PNG));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::ALPHA);
    let mut reader = decoder.read_info().ok()?;
    let mut buf = vec![0u8; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buf).ok()?;
    let bytes = &buf[..info.buffer_size()];
    let rgba = match info.color_type {
        png::ColorType::Rgba => bytes.to_vec(),
        png::ColorType::Rgb => bytes
            .chunks_exact(3)
            .flat_map(|c| [c[0], c[1], c[2], 255])
            .collect(),
        png::ColorType::GrayscaleAlpha => bytes
            .chunks_exact(2)
            .flat_map(|c| [c[0], c[0], c[0], c[1]])
            .collect(),
        png::ColorType::Grayscale => bytes.iter().flat_map(|&g| [g, g, g, 255]).collect(),
        _ => return None,
    };
    Some((rgba, info.width, info.height))
}

/// Decode the embedded PNG icon as a `cpui::Bitmap` for the window chrome/taskbar.
pub fn app_icon_bitmap() -> Option<cpui::Bitmap> {
    cpui::Bitmap::from_png(ICON_PNG).ok()
}

pub fn open_source_repo() -> Result<(), String> {
    open::that("https://github.com/wadaxiyang/TunnelWarden").map_err(|e| e.to_string())
}
