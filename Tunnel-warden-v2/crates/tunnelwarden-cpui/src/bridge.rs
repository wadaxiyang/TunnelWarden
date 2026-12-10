//! Tokio <-> CPUI bridge: routes runtime/prompt/log subscriptions and async
//! AppService actions to the CPUI event loop via `mpsc` + `cpui::Waker`.

use crate::platform::{autostart, tray::TrayHandle};
use std::{
    path::PathBuf,
    sync::{Arc, Mutex, mpsc},
};
use tunnelwarden_core::{dto::*, service::AppService};
use uuid::Uuid;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeleteKind {
    Host,
    Tunnel,
}

#[derive(Debug)]
pub enum AppEvent {
    ShowMainWindow {
        only_for_prompt: bool,
    },
    QuitRequested,
    RuntimeUpdated(RuntimeSnapshot),
    ConfigChanged,
    HostKeyPrompts(Vec<HostKeyPrompt>),
    KeyPassphrasePrompts(Vec<KeyPassphrasePrompt>),
    LogAppended(LogEntry),
    LogsReset(Vec<LogEntry>),
    TunnelActionFinished {
        tunnel_id: Uuid,
        result: Result<(), String>,
    },
    HostSaved(Result<HostDto, String>),
    TunnelSaved(Result<TunnelDto, String>),
    Deleted {
        id: Uuid,
        kind: DeleteKind,
        result: Result<(), String>,
    },
    SettingsSaved {
        settings: Settings,
        result: Result<(), String>,
    },
    HostTestFinished {
        host_id: Uuid,
        result: Result<HostTestResult, String>,
    },
    TrafficSampled {
        tunnel_id: Uuid,
        result: Result<Option<TunnelTraffic>, String>,
    },
    ExportFinished(Result<String, String>),
    ShutdownComplete,
}

#[derive(Clone)]
pub struct BackendBridge {
    pub service: Arc<AppService>,
    pub rt: tokio::runtime::Handle,
    tx: mpsc::Sender<AppEvent>,
    waker: Arc<Mutex<Option<cpui::Waker>>>,
    tray: Arc<Mutex<Option<TrayHandle>>>,
}

impl BackendBridge {
    pub fn new(
        service: Arc<AppService>,
        rt: tokio::runtime::Handle,
    ) -> (Self, mpsc::Receiver<AppEvent>) {
        let (tx, rx) = mpsc::channel();
        let bridge = Self {
            service,
            rt,
            tx,
            waker: Arc::new(Mutex::new(None)),
            tray: Arc::new(Mutex::new(None)),
        };
        bridge.spawn_subscriptions();
        (bridge, rx)
    }

    pub fn set_waker(&self, waker: cpui::Waker) {
        *self.waker.lock().unwrap_or_else(|p| p.into_inner()) = Some(waker);
    }

    pub fn set_tray(&self, tray: TrayHandle) {
        *self.tray.lock().unwrap_or_else(|p| p.into_inner()) = Some(tray);
    }

    pub fn hide_tray_panel(&self) {
        if let Some(tray) = self.tray.lock().unwrap_or_else(|p| p.into_inner()).as_ref() {
            tray.hide_panel();
        }
    }

    pub fn refresh_tray(&self) {
        if let Some(tray) = self.tray.lock().unwrap_or_else(|p| p.into_inner()).as_ref() {
            tray.refresh();
        }
    }

    pub fn shutdown_tray(&self) {
        if let Some(tray) = self.tray.lock().unwrap_or_else(|p| p.into_inner()).take() {
            tray.shutdown();
        }
    }

    pub fn emit(&self, event: AppEvent) {
        let _ = self.tx.send(event);
        if let Some(waker) = self
            .waker
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .as_ref()
        {
            waker.wake();
        }
    }

    fn spawn_subscriptions(&self) {
        // Runtime snapshot updates
        {
            let bridge = self.clone();
            let mut runtime = self.service.runtime.subscribe();
            self.rt.spawn(async move {
                while runtime.changed().await.is_ok() {
                    let snapshot = runtime.borrow_and_update().clone();
                    bridge.refresh_tray();
                    bridge.emit(AppEvent::RuntimeUpdated(snapshot));
                }
            });
        }
        // Saved config updates
        {
            let bridge = self.clone();
            let mut config = self.service.subscribe_config();
            self.rt.spawn(async move {
                while config.changed().await.is_ok() {
                    let _ = config.borrow_and_update();
                    bridge.refresh_tray();
                    bridge.emit(AppEvent::ConfigChanged);
                }
            });
        }
        // Host key verification prompts
        {
            let bridge = self.clone();
            let mut prompts = self.service.prompts.subscribe();
            self.rt.spawn(async move {
                while prompts.changed().await.is_ok() {
                    let list = prompts.borrow_and_update().clone();
                    let non_empty = !list.is_empty();
                    bridge.emit(AppEvent::HostKeyPrompts(list));
                    if non_empty {
                        bridge.emit(AppEvent::ShowMainWindow {
                            only_for_prompt: true,
                        });
                    }
                }
            });
        }
        // Encrypted private key unlock prompts
        {
            let bridge = self.clone();
            let mut keys = self.service.prompts.key_subscribe();
            self.rt.spawn(async move {
                while keys.changed().await.is_ok() {
                    let list = keys.borrow_and_update().clone();
                    let non_empty = !list.is_empty();
                    bridge.emit(AppEvent::KeyPassphrasePrompts(list));
                    if non_empty {
                        bridge.emit(AppEvent::ShowMainWindow {
                            only_for_prompt: true,
                        });
                    }
                }
            });
        }
        // Live structured logs
        {
            let bridge = self.clone();
            let mut logs = self.service.logs.subscribe();
            self.rt.spawn(async move {
                loop {
                    match logs.recv().await {
                        Ok(entry) => bridge.emit(AppEvent::LogAppended(entry)),
                        Err(tokio::sync::broadcast::error::RecvError::Lagged(count)) => {
                            tracing::warn!(
                                stage = "ui_delivery",
                                count,
                                "Live log view lagged; records remain in the diagnostic journal"
                            );
                            let all = bridge.service.get_logs(None);
                            bridge.emit(AppEvent::LogsReset(all));
                        }
                        Err(_) => break,
                    }
                }
            });
        }
    }

    pub fn load_settings_with_autostart(&self) -> Settings {
        let mut settings = self.service.get_settings();
        if let Ok(enabled) = autostart::is_enabled() {
            settings.launch_at_login = enabled;
        }
        settings
    }

    pub fn start_tunnel(&self, tunnel_id: Uuid) {
        let bridge = self.clone();
        self.rt.spawn(async move {
            let result = bridge.service.start_tunnel(tunnel_id).await;
            bridge.emit(AppEvent::TunnelActionFinished { tunnel_id, result });
        });
    }

    pub fn stop_tunnel(&self, tunnel_id: Uuid) {
        let bridge = self.clone();
        self.rt.spawn(async move {
            let result = bridge.service.stop_tunnel(tunnel_id).await;
            bridge.emit(AppEvent::TunnelActionFinished { tunnel_id, result });
        });
    }

    pub fn restart_tunnel(&self, tunnel_id: Uuid) {
        let bridge = self.clone();
        self.rt.spawn(async move {
            let result = bridge.service.restart_tunnel(tunnel_id).await;
            bridge.emit(AppEvent::TunnelActionFinished { tunnel_id, result });
        });
    }

    pub fn save_host(&self, input: SaveHost) {
        let bridge = self.clone();
        self.rt.spawn(async move {
            let result = bridge.service.save_host(input).await;
            bridge.emit(AppEvent::HostSaved(result));
        });
    }

    pub fn delete_host(&self, host_id: Uuid) {
        let bridge = self.clone();
        self.rt.spawn(async move {
            let result = bridge.service.delete_host(host_id).await;
            bridge.emit(AppEvent::Deleted {
                id: host_id,
                kind: DeleteKind::Host,
                result,
            });
        });
    }

    pub fn save_tunnel(&self, tunnel: TunnelDto) {
        let bridge = self.clone();
        self.rt.spawn(async move {
            let result = bridge.service.save_tunnel(tunnel).await;
            bridge.emit(AppEvent::TunnelSaved(result));
        });
    }

    pub fn delete_tunnel(&self, tunnel_id: Uuid) {
        let bridge = self.clone();
        self.rt.spawn(async move {
            let result = bridge.service.delete_tunnel(tunnel_id).await;
            bridge.emit(AppEvent::Deleted {
                id: tunnel_id,
                kind: DeleteKind::Tunnel,
                result,
            });
        });
    }

    pub fn save_settings(&self, settings: Settings) {
        let bridge = self.clone();
        self.rt.spawn(async move {
            let previous = match autostart::is_enabled() {
                Ok(v) => v,
                Err(e) => {
                    bridge.emit(AppEvent::SettingsSaved {
                        settings,
                        result: Err(e),
                    });
                    return;
                }
            };
            if let Err(e) = autostart::set_enabled(settings.launch_at_login) {
                bridge.emit(AppEvent::SettingsSaved {
                    settings,
                    result: Err(e),
                });
                return;
            }
            if let Err(e) = bridge.service.set_settings(settings.clone()).await {
                if let Err(rollback) = autostart::set_enabled(previous) {
                    bridge.emit(AppEvent::SettingsSaved {
                        settings,
                        result: Err(format!("{e}; restoring launch-at-login failed: {rollback}")),
                    });
                } else {
                    bridge.emit(AppEvent::SettingsSaved {
                        settings,
                        result: Err(e),
                    });
                }
                return;
            }
            bridge.emit(AppEvent::SettingsSaved {
                settings,
                result: Ok(()),
            });
        });
    }

    pub fn test_host(&self, host_id: Uuid) {
        let bridge = self.clone();
        self.rt.spawn(async move {
            let result = bridge.service.test_host(host_id).await;
            bridge.emit(AppEvent::HostTestFinished { host_id, result });
        });
    }

    pub fn cancel_host_test(&self, host_id: Uuid) {
        self.service.cancel_host_test(host_id);
    }

    pub fn sample_traffic(&self, tunnel_id: Uuid) {
        let bridge = self.clone();
        self.rt.spawn(async move {
            let result = bridge
                .service
                .runtime
                .traffic()
                .await
                .map(|list| list.into_iter().find(|item| item.id == tunnel_id));
            bridge.emit(AppEvent::TrafficSampled { tunnel_id, result });
        });
    }

    pub fn export_diagnostics(&self, path: PathBuf) {
        let bridge = self.clone();
        self.rt.spawn(async move {
            let service = bridge.service.clone();
            let result = tokio::task::spawn_blocking(move || {
                let report = service.diagnostic_report()?;
                std::fs::write(&path, report).map_err(|e| format!("Cannot export report: {e}"))?;
                Ok(path.to_string_lossy().into_owned())
            })
            .await
            .map_err(|e| e.to_string())
            .and_then(|inner| inner);
            bridge.emit(AppEvent::ExportFinished(result));
        });
    }

    pub fn begin_shutdown(&self) {
        self.shutdown_tray();
        let bridge = self.clone();
        self.rt.spawn(async move {
            bridge.service.cancel_ui_questions();
            if let Err(e) = bridge.service.runtime.shutdown().await {
                tracing::error!("Shutdown: {e}");
            }
            bridge.emit(AppEvent::ShutdownComplete);
        });
    }
}
