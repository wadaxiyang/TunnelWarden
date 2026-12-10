//! TunnelWarden v2 — native CPU-rendered desktop SSH tunnel manager (CPUI + Oryxis).
//!
//! No SSH, forwarding, reconnect, or channel lifecycle lives in this crate;
//! all networking comes from `tunnelwarden-core` and the pinned Oryxis engine.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod bridge;
mod platform;
mod ui;

use bridge::{AppEvent, BackendBridge};
use platform::{
    single_instance::SingleInstance,
    tray::{TrayAction, TrayHandle},
};
use std::sync::Arc;
use tunnelwarden_core::{
    credentials::PlatformSecrets,
    logs::{LogBook, install as install_logs},
    service::AppService,
    storage::ConfigStore,
};

fn main() {
    if let Err(err) = run() {
        eprintln!("TunnelWarden failed to start: {err}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), String> {
    let Some(mut instance) = SingleInstance::acquire()? else {
        // Another instance was woken to foreground; exit quietly.
        return Ok(());
    };

    let data_dir = platform::app_data_dir();
    let config_path = data_dir.join("config.json");
    let logs = Arc::new(LogBook::open(
        config_path
            .with_file_name("diagnostics")
            .join("events.jsonl"),
    ));
    install_logs(logs.clone())?;

    let store = Arc::new(ConfigStore::open(config_path)?);

    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .map_err(|e| format!("Cannot start async runtime: {e}"))?;

    let service =
        rt.block_on(async { AppService::with_logs(store, Arc::new(PlatformSecrets), logs) });

    let (bridge, rx) = BackendBridge::new(service.clone(), rt.handle().clone());

    let wake_bridge = bridge.clone();
    instance.watch(move || {
        wake_bridge.emit(AppEvent::ShowMainWindow {
            only_for_prompt: false,
        });
    });

    let tray_bridge = bridge.clone();
    match TrayHandle::spawn(
        service.clone(),
        rt.handle().clone(),
        move |action| match action {
            TrayAction::ShowMain => tray_bridge.emit(AppEvent::ShowMainWindow {
                only_for_prompt: false,
            }),
            TrayAction::Quit => tray_bridge.emit(AppEvent::QuitRequested),
        },
    ) {
        Ok(tray) => bridge.set_tray(tray),
        Err(e) => service.logs.push("error", None, e),
    }

    tracing::info!(
        "TunnelWarden {} starting (CPUI); Oryxis {}",
        ui::APP_VERSION,
        ui::ORYXIS_COMMIT
    );

    let autostart_launch = std::env::args().any(|arg| arg == "--autostart");
    let boot_service = service.clone();
    rt.spawn(async move {
        if let Err(e) = boot_service.runtime.auto_start().await {
            boot_service.logs.push("error", None, e);
        }
    });

    let app = ui::TunnelWardenApp::new(bridge.clone(), rx, !autostart_launch);
    let base_options = app.main_window_options();

    let run_result = cpui::run_in_background(base_options, app)
        .map_err(|e| format!("CPUI event loop error: {e}"));

    // Ensure tray & runtime are cleanly shut down even if the event loop exits abruptly.
    bridge.shutdown_tray();
    rt.block_on(async {
        service.cancel_ui_questions();
        let _ = service.runtime.shutdown().await;
    });
    drop(instance);
    run_result
}
