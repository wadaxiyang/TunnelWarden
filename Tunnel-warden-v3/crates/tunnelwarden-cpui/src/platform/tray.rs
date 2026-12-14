//! System tray icon & native context menu hosted on a dedicated Win32 message
//! thread so it coexists cleanly with CPUI's zero-window background lifecycle.

use super::tray_view::{can_stop, menu_name, status_text};
use muda::{Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu};
use std::sync::{Arc, mpsc};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
use tunnelwarden_core::{
    dto::TunnelStatus,
    i18n::{Language, text},
    service::AppService,
};
use uuid::Uuid;

#[derive(Clone, Copy, Debug)]
pub enum TrayAction {
    ShowMain,
    Quit,
}

enum TrayCommand {
    Refresh,
    HidePanel,
    TrayEvent(TrayIconEvent),
    MenuEvent(MenuEvent),
    Quit,
}

#[derive(Clone)]
pub struct TrayHandle {
    tx: mpsc::Sender<TrayCommand>,
    #[cfg(windows)]
    thread_id: u32,
}

impl TrayHandle {
    pub fn spawn(
        service: Arc<AppService>,
        rt: tokio::runtime::Handle,
        on_action: impl Fn(TrayAction) + Send + Sync + 'static,
    ) -> Result<Self, String> {
        let (tx, rx) = mpsc::channel();
        let (ready_tx, ready_rx) = mpsc::channel::<Result<u32, String>>();
        let on_action = Arc::new(on_action);
        let thread_tx = tx.clone();

        std::thread::Builder::new()
            .name("tray-icon".into())
            .spawn(move || {
                run_tray_thread(service, rt, thread_tx, rx, ready_tx, on_action);
            })
            .map_err(|e| format!("Cannot spawn tray thread: {e}"))?;

        let thread_id = ready_rx
            .recv()
            .map_err(|_| "Tray thread exited during initialization".to_string())??;

        let handle = Self {
            tx,
            #[cfg(windows)]
            thread_id,
        };
        Ok(handle)
    }

    fn send(&self, cmd: TrayCommand) {
        let _ = self.tx.send(cmd);
        #[cfg(windows)]
        unsafe {
            windows_sys::Win32::UI::WindowsAndMessaging::PostThreadMessageW(
                self.thread_id,
                windows_sys::Win32::UI::WindowsAndMessaging::WM_APP,
                0,
                0,
            );
        }
    }

    pub fn refresh(&self) {
        self.send(TrayCommand::Refresh);
    }

    pub fn hide_panel(&self) {
        self.send(TrayCommand::HidePanel);
    }

    pub fn shutdown(&self) {
        self.send(TrayCommand::Quit);
    }
}

struct RuleMenu {
    id: Uuid,
    name: String,
    submenu: Submenu,
    start: MenuItem,
    stop: MenuItem,
}

struct TrayState {
    service: Arc<AppService>,
    rt: tokio::runtime::Handle,
    tray: TrayIcon,
    show: MenuItem,
    start_all: MenuItem,
    stop_all: MenuItem,
    quit: MenuItem,
    tunnels: Submenu,
    language: Language,
    rules: Vec<RuleMenu>,
    #[cfg(windows)]
    panel: Option<super::tray_panel::TrayPanel>,
    on_action: Arc<dyn Fn(TrayAction) + Send + Sync>,
    self_tx: mpsc::Sender<TrayCommand>,
    #[cfg(windows)]
    thread_id: u32,
}

impl TrayState {
    fn refresh(&mut self) {
        let language = self.service.get_settings().language.resolved();
        let language_changed = self.language != language;
        self.show.set_text(text(language, "Open TunnelWarden"));
        self.start_all.set_text(text(language, "Start all tunnels"));
        self.stop_all.set_text(text(language, "Stop all tunnels"));
        self.quit.set_text(text(language, "Quit and stop tunnels"));
        self.tunnels.set_text(text(language, "Tunnels"));
        if language_changed {
            self.hide_panel();
            let _ = self
                .tray
                .set_tooltip(Some(text(language, "TunnelWarden — SSH tunnels")));
        }

        let tunnels = self.service.list_tunnels();
        let runtime = self.service.get_runtime_snapshot();
        if language_changed
            || self.rules.len() != tunnels.len()
            || !self
                .rules
                .iter()
                .zip(&tunnels)
                .all(|(m, t)| m.id == t.id && m.name == t.name)
        {
            while self.tunnels.remove_at(0).is_some() {}
            self.rules.clear();
            if tunnels.is_empty() {
                let _ = self.tunnels.append(&MenuItem::new(
                    text(language, "No tunnels configured"),
                    false,
                    None,
                ));
            }
            for t in &tunnels {
                let start =
                    MenuItem::with_id(format!("tunnel-start:{}", t.id), "Start", true, None);
                let stop = MenuItem::with_id(format!("tunnel-stop:{}", t.id), "Stop", false, None);
                if let Ok(submenu) = Submenu::with_items(menu_name(&t.name), true, &[&start, &stop])
                {
                    let _ = self.tunnels.append(&submenu);
                    self.rules.push(RuleMenu {
                        id: t.id,
                        name: t.name.clone(),
                        submenu,
                        start,
                        stop,
                    });
                }
            }
        }

        for item in &self.rules {
            let status = runtime
                .tunnels
                .iter()
                .find(|s| s.id == item.id)
                .map(|s| s.status)
                .unwrap_or(TunnelStatus::Stopped);
            item.submenu.set_text(format!(
                "{} — {}",
                menu_name(&item.name),
                status_text(status, language)
            ));
            item.start.set_text(text(language, "Start"));
            item.stop.set_text(text(language, "Stop"));
            item.start.set_enabled(!can_stop(status));
            item.stop.set_enabled(can_stop(status));
        }
        self.language = language;
    }

    fn hide_panel(&self) {
        #[cfg(windows)]
        if let Some(panel) = &self.panel {
            panel.hide();
        }
    }

    fn handle_tray_event(&self, event: TrayIconEvent) {
        match event {
            TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } => {
                self.hide_panel();
                (self.on_action)(TrayAction::ShowMain);
            }
            TrayIconEvent::Click { .. } | TrayIconEvent::DoubleClick { .. } => {
                self.hide_panel();
            }
            #[cfg(windows)]
            TrayIconEvent::Enter { rect, .. } => {
                let _ = self.tray.set_tooltip(None::<&str>);
                if let Some(panel) = &self.panel {
                    panel.enter(rect);
                }
            }
            #[cfg(windows)]
            TrayIconEvent::Leave { .. } => {
                let language = self.service.get_settings().language;
                let _ = self
                    .tray
                    .set_tooltip(Some(text(language, "TunnelWarden — SSH tunnels")));
                if let Some(panel) = &self.panel {
                    panel.leave();
                }
            }
            _ => {}
        }
    }

    fn handle_menu_event(&self, event: MenuEvent) {
        self.hide_panel();
        let id = event.id().0.as_str();
        match id {
            "show" => (self.on_action)(TrayAction::ShowMain),
            "quit" => (self.on_action)(TrayAction::Quit),
            _ => {
                let rule = id.split_once(':').and_then(|(action, raw)| {
                    let start = match action {
                        "tunnel-start" => true,
                        "tunnel-stop" => false,
                        _ => return None,
                    };
                    Some((start, Uuid::parse_str(raw).ok()?))
                });
                if rule.is_none() && id != "start" && id != "stop" {
                    return;
                }
                let start_all = id == "start";
                let service = self.service.clone();
                let tx = self.self_tx.clone();
                #[cfg(windows)]
                let tid = self.thread_id;
                self.rt.spawn(async move {
                    let result = match rule {
                        Some((true, id)) => service.start_tunnel(id).await,
                        Some((false, id)) => service.stop_tunnel(id).await,
                        None if start_all => service.start_all().await,
                        None => service.stop_all().await,
                    };
                    if let Err(e) = result {
                        service.logs.push("error", rule.map(|(_, id)| id), e);
                    }
                    let _ = tx.send(TrayCommand::Refresh);
                    #[cfg(windows)]
                    unsafe {
                        windows_sys::Win32::UI::WindowsAndMessaging::PostThreadMessageW(
                            tid,
                            windows_sys::Win32::UI::WindowsAndMessaging::WM_APP,
                            0,
                            0,
                        );
                    }
                });
            }
        }
    }

    fn shutdown(&mut self) {
        #[cfg(windows)]
        if let Some(panel) = self.panel.take() {
            panel.shutdown();
        }
    }
}

fn run_tray_thread(
    service: Arc<AppService>,
    rt: tokio::runtime::Handle,
    self_tx: mpsc::Sender<TrayCommand>,
    rx: mpsc::Receiver<TrayCommand>,
    ready_tx: mpsc::Sender<Result<u32, String>>,
    on_action: Arc<dyn Fn(TrayAction) + Send + Sync>,
) {
    #[cfg(windows)]
    let thread_id = unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() };
    #[cfg(not(windows))]
    let thread_id = 0u32;

    let build_result = (|| -> Result<TrayState, String> {
        let show = MenuItem::with_id("show", "Open TunnelWarden", true, None);
        let tunnels = Submenu::new("Tunnels", true);
        let _ = tunnels.append(&MenuItem::new("No tunnels configured", false, None));
        let start_all = MenuItem::with_id("start", "Start all tunnels", true, None);
        let stop_all = MenuItem::with_id("stop", "Stop all tunnels", true, None);
        let separator = PredefinedMenuItem::separator();
        let quit = MenuItem::with_id("quit", "Quit and stop tunnels", true, None);
        let menu = Menu::with_items(&[&show, &tunnels, &start_all, &stop_all, &separator, &quit])
            .map_err(|e| format!("Cannot build tray menu: {e}"))?;

        let mut builder = TrayIconBuilder::new()
            .with_id("tunnelwarden")
            .with_tooltip("TunnelWarden — SSH tunnels")
            .with_menu(Box::new(menu))
            .with_menu_on_left_click(false);

        if let Some((rgba, w, h)) = super::app_icon_rgba()
            && let Ok(icon) = Icon::from_rgba(rgba, w, h)
        {
            builder = builder.with_icon(icon);
        }

        let tray = builder
            .build()
            .map_err(|e| format!("Cannot create tray icon: {e}"))?;

        #[cfg(windows)]
        let panel = super::tray_panel::TrayPanel::new(service.clone(), rt.clone()).ok();

        let tx_icon = self_tx.clone();
        TrayIconEvent::set_event_handler(Some(move |event| {
            let _ = tx_icon.send(TrayCommand::TrayEvent(event));
            #[cfg(windows)]
            unsafe {
                windows_sys::Win32::UI::WindowsAndMessaging::PostThreadMessageW(
                    thread_id,
                    windows_sys::Win32::UI::WindowsAndMessaging::WM_APP,
                    0,
                    0,
                );
            }
        }));

        let tx_menu = self_tx.clone();
        MenuEvent::set_event_handler(Some(move |event| {
            let _ = tx_menu.send(TrayCommand::MenuEvent(event));
            #[cfg(windows)]
            unsafe {
                windows_sys::Win32::UI::WindowsAndMessaging::PostThreadMessageW(
                    thread_id,
                    windows_sys::Win32::UI::WindowsAndMessaging::WM_APP,
                    0,
                    0,
                );
            }
        }));

        let mut state = TrayState {
            service,
            rt,
            tray,
            show,
            start_all,
            stop_all,
            quit,
            tunnels,
            language: Language::System,
            rules: Vec::new(),
            #[cfg(windows)]
            panel,
            on_action,
            self_tx,
            #[cfg(windows)]
            thread_id,
        };
        state.refresh();
        Ok(state)
    })();

    let mut state = match build_result {
        Ok(state) => {
            let _ = ready_tx.send(Ok(thread_id));
            state
        }
        Err(e) => {
            let _ = ready_tx.send(Err(e));
            return;
        }
    };

    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            DispatchMessageW, GetMessageW, MSG, TranslateMessage,
        };
        let mut msg: MSG = unsafe { std::mem::zeroed() };
        loop {
            let mut should_quit = false;
            while let Ok(cmd) = rx.try_recv() {
                match cmd {
                    TrayCommand::Refresh => state.refresh(),
                    TrayCommand::HidePanel => state.hide_panel(),
                    TrayCommand::TrayEvent(ev) => state.handle_tray_event(ev),
                    TrayCommand::MenuEvent(ev) => state.handle_menu_event(ev),
                    TrayCommand::Quit => {
                        should_quit = true;
                        break;
                    }
                }
            }
            if should_quit {
                break;
            }
            let res = unsafe { GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) };
            if res <= 0 {
                break;
            }
            unsafe {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }

    #[cfg(not(windows))]
    {
        while let Ok(cmd) = rx.recv() {
            match cmd {
                TrayCommand::Refresh => state.refresh(),
                TrayCommand::HidePanel => state.hide_panel(),
                TrayCommand::TrayEvent(ev) => state.handle_tray_event(ev),
                TrayCommand::MenuEvent(ev) => state.handle_menu_event(ev),
                TrayCommand::Quit => break,
            }
        }
    }

    state.shutdown();
}
