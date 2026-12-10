//! CPUI immediate-mode desktop interface for TunnelWarden.

pub mod about;
mod chrome;
pub mod dialogs;
pub mod hosts;
pub mod logs;
pub mod settings;
pub mod tunnel_details;
pub mod tunnels;

use crate::{
    bridge::{AppEvent, BackendBridge, DeleteKind},
    platform,
};
use cpui::{App, AppControl, IconName, Locale, Options, Style, Theme, Tone, Ui, Window};
use oryxis_core::models::{connection::AuthMethod, port_forward_rule::ForwardKind};
use std::{
    collections::{HashMap, HashSet},
    sync::mpsc,
    time::{Duration, Instant},
};
use tunnelwarden_core::{
    dto::*,
    i18n::{Language, translate, translate_with},
};
use uuid::Uuid;

pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const ORYXIS_COMMIT: &str = "16ad2af83b424780ff60b6420a6c20a3b30c7143";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Tunnels,
    Hosts,
    Logs,
    Settings,
    About,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DetailTab {
    Overview,
    Traffic,
    History,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LogLevelFilter {
    All,
    Info,
    Warn,
    Error,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HistoryFilter {
    All,
    Error,
}

#[derive(Clone, Debug)]
pub struct HostTestState {
    pub running: bool,
    pub error: bool,
    pub message: String,
}

#[derive(Clone, Debug)]
pub struct DeleteTarget {
    pub kind: DeleteKind,
    pub id: Uuid,
    pub name: String,
}

#[derive(Clone, Debug)]
pub struct TunnelDraft {
    pub is_edit: bool,
    pub id: Uuid,
    pub name: String,
    pub kind: ForwardKind,
    pub host_id: Option<Uuid>,
    pub listen_address: String,
    pub listen_port: u16,
    pub target_host: String,
    pub target_port: u16,
    pub auto_start: bool,
    pub error: String,
    pub busy: bool,
}

impl TunnelDraft {
    pub fn new(hosts: &[HostDto]) -> Self {
        Self {
            is_edit: false,
            id: Uuid::new_v4(),
            name: String::new(),
            kind: ForwardKind::Local,
            host_id: hosts.first().map(|h| h.id),
            listen_address: String::new(),
            listen_port: 15432,
            target_host: String::new(),
            target_port: 5432,
            auto_start: false,
            error: String::new(),
            busy: false,
        }
    }

    pub fn from_tunnel(t: &TunnelDto) -> Self {
        Self {
            is_edit: true,
            id: t.id,
            name: t.name.clone(),
            kind: t.kind,
            host_id: Some(t.host_id),
            listen_address: t.listen_address.clone(),
            listen_port: t.listen_port,
            target_host: t.target_host.clone(),
            target_port: t.target_port,
            auto_start: t.auto_start,
            error: String::new(),
            busy: false,
        }
    }
}

#[derive(Clone, Debug)]
pub struct HostDraft {
    pub is_edit: bool,
    pub id: Uuid,
    pub name: String,
    pub hostname: String,
    pub ssh_port: u16,
    pub username: String,
    pub auth_method: AuthMethod,
    pub identity_file: String,
    pub has_password: bool,
    pub password: String,
    pub clear_password: bool,
    pub jump_chain: Vec<Uuid>,
    pub selected_hop: Option<Uuid>,
    pub keepalive_seconds: u32,
    pub error: String,
    pub busy: bool,
}

impl HostDraft {
    pub fn new() -> Self {
        Self {
            is_edit: false,
            id: Uuid::new_v4(),
            name: String::new(),
            hostname: String::new(),
            ssh_port: 22,
            username: String::new(),
            auth_method: AuthMethod::Agent,
            identity_file: String::new(),
            has_password: false,
            password: String::new(),
            clear_password: false,
            jump_chain: Vec::new(),
            selected_hop: None,
            keepalive_seconds: 30,
            error: String::new(),
            busy: false,
        }
    }

    pub fn from_host(h: &HostDto) -> Self {
        Self {
            is_edit: true,
            id: h.id,
            name: h.name.clone(),
            hostname: h.hostname.clone(),
            ssh_port: h.ssh_port,
            username: h.username.clone(),
            auth_method: h.auth_method.clone(),
            identity_file: h.identity_file.clone(),
            has_password: h.has_password,
            password: String::new(),
            clear_password: false,
            jump_chain: h.jump_chain.clone(),
            selected_hop: None,
            keepalive_seconds: h.keepalive_seconds,
            error: String::new(),
            busy: false,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct TrafficRate {
    pub up: f64,
    pub down: f64,
}

#[derive(Clone, Debug)]
pub struct TrafficPoint {
    pub at: Instant,
    pub time_label: String,
    pub rate: Option<TrafficRate>,
}

#[derive(Clone, Debug)]
pub struct TrafficState {
    pub tunnel_id: Uuid,
    pub previous_sample: Option<(Instant, TunnelTraffic)>,
    pub latest_sample: Option<TunnelTraffic>,
    pub current_rate: Option<TrafficRate>,
    pub points: Vec<TrafficPoint>,
    pub error: String,
    pub ready: bool,
    pub pending: bool,
    pub last_poll: Option<Instant>,
    pub window_seconds: u32,
    pub show_samples: bool,
}

impl TrafficState {
    pub fn new(tunnel_id: Uuid) -> Self {
        Self {
            tunnel_id,
            previous_sample: None,
            latest_sample: None,
            current_rate: None,
            points: Vec::new(),
            error: String::new(),
            ready: false,
            pending: false,
            last_poll: None,
            window_seconds: 60,
            show_samples: false,
        }
    }
}

pub struct TunnelWardenApp {
    pub bridge: BackendBridge,
    rx: mpsc::Receiver<AppEvent>,
    waker_installed: bool,
    initial_open_done: bool,
    open_on_startup: bool,
    shutting_down: bool,
    shutdown_ready: bool,

    // Domain snapshots
    pub hosts: Vec<HostDto>,
    pub tunnels: Vec<TunnelDto>,
    pub runtime: RuntimeSnapshot,
    pub logs: Vec<LogEntry>,
    pub settings: Settings,
    pub saved_settings: Settings,
    pub host_key_prompts: Vec<HostKeyPrompt>,
    pub key_prompts: Vec<KeyPassphrasePrompt>,

    // Navigation & filters
    pub page: Page,
    pub detail_id: Option<Uuid>,
    pub detail_tab: DetailTab,
    pub search: String,
    pub log_filter: LogLevelFilter,
    pub history_filter: HistoryFilter,
    pub history_page: usize,
    pub expanded_logs: HashSet<Uuid>,

    // Per-view transient state
    pub error: String,
    pub busy_tunnel: Option<Uuid>,
    pub busy_settings: bool,
    pub settings_saved: bool,
    pub busy_export: bool,
    pub export_path: String,
    pub host_tests: HashMap<Uuid, HostTestState>,
    pub traffic: Option<TrafficState>,

    // Dialog states
    pub tunnel_draft: Option<TunnelDraft>,
    pub host_draft: Option<HostDraft>,
    pub deletion: Option<DeleteTarget>,
    pub delete_busy: bool,
    pub delete_error: String,
    pub host_key_busy: bool,
    pub host_key_error: String,
    pub key_passphrase: String,
    pub key_prompt_id: Option<Uuid>,
    pub key_busy: bool,
    pub key_error: String,
    pub close_confirm: bool,
    pub close_bypass: bool,
}

impl TunnelWardenApp {
    pub fn new(bridge: BackendBridge, rx: mpsc::Receiver<AppEvent>, open_on_startup: bool) -> Self {
        let hosts = bridge.service.list_hosts().unwrap_or_default();
        let tunnels = bridge.service.list_tunnels();
        let runtime = bridge.service.get_runtime_snapshot();
        let logs = bridge.service.get_logs(None);
        let settings = bridge.load_settings_with_autostart();
        let saved_settings = settings.clone();
        let host_key_prompts = bridge.service.prompts.snapshot();
        let key_prompts = bridge.service.prompts.key_snapshot();

        Self {
            bridge,
            rx,
            waker_installed: false,
            initial_open_done: false,
            open_on_startup,
            shutting_down: false,
            shutdown_ready: false,
            hosts,
            tunnels,
            runtime,
            logs,
            settings,
            saved_settings,
            host_key_prompts,
            key_prompts,
            page: Page::Tunnels,
            detail_id: None,
            detail_tab: DetailTab::Overview,
            search: String::new(),
            log_filter: LogLevelFilter::All,
            history_filter: HistoryFilter::All,
            history_page: 0,
            expanded_logs: HashSet::new(),
            error: String::new(),
            busy_tunnel: None,
            busy_settings: false,
            settings_saved: false,
            busy_export: false,
            export_path: String::new(),
            host_tests: HashMap::new(),
            traffic: None,
            tunnel_draft: None,
            host_draft: None,
            deletion: None,
            delete_busy: false,
            delete_error: String::new(),
            host_key_busy: false,
            host_key_error: String::new(),
            key_passphrase: String::new(),
            key_prompt_id: None,
            key_busy: false,
            key_error: String::new(),
            close_confirm: false,
            close_bypass: false,
        }
    }

    pub fn language(&self) -> Language {
        self.settings.language
    }

    pub fn t(&self, key: &str) -> String {
        translate(self.language(), key)
    }

    pub fn tw(&self, key: &str, params: &[(&str, &str)]) -> String {
        translate_with(self.language(), key, params)
    }

    pub fn refresh_lists(&mut self) {
        match self.bridge.service.list_hosts() {
            Ok(hosts) => self.hosts = hosts,
            Err(e) => self.error = e,
        }
        self.tunnels = self.bridge.service.list_tunnels();
        self.runtime = self.bridge.service.get_runtime_snapshot();
        if let Some(id) = self.detail_id
            && !self.tunnels.iter().any(|t| t.id == id)
        {
            self.detail_id = None;
            self.traffic = None;
        }
    }

    pub fn main_window_options(&self) -> Options {
        let font = chrome::resolve_font_size(self.settings.font_size, 1.0);
        let mut opts = Options::new("TunnelWarden")
            .size(1080.0, 720.0)
            .min_size(760.0, 520.0)
            .centered()
            .decorations(false)
            .appearance(chrome::appearance_of(self.settings.appearance))
            .themes(
                Theme::light().with_font_size(font),
                Theme::dark().with_font_size(font),
            )
            .locale(cpui_locale(self.settings.language));
        if let Some(icon) = platform::app_icon_bitmap() {
            opts = opts.icon(icon);
        }
        opts
    }

    pub fn has_unsaved_or_active_work(&self) -> bool {
        self.tunnel_draft.is_some()
            || self.host_draft.is_some()
            || self.deletion.is_some()
            || self.busy_tunnel.is_some()
            || self.busy_settings
            || self.busy_export
            || !self.host_key_prompts.is_empty()
            || !self.key_prompts.is_empty()
            || self.host_tests.values().any(|t| t.running)
            || self.settings != self.saved_settings
    }

    pub fn discard_transient_ui_state(&mut self) {
        self.tunnel_draft = None;
        self.host_draft = None;
        self.deletion = None;
        self.delete_error.clear();
        self.close_confirm = false;
        self.key_passphrase.clear();
        self.key_error.clear();
        self.host_key_error.clear();
        self.settings = self.saved_settings.clone();
        self.settings_saved = false;
        self.traffic = None;
        self.bridge.service.cancel_ui_questions();
    }

    pub fn select_detail(&mut self, tunnel_id: Uuid) {
        self.detail_id = Some(tunnel_id);
        self.detail_tab = DetailTab::Overview;
        self.history_filter = HistoryFilter::All;
        self.history_page = 0;
        self.traffic = Some(TrafficState::new(tunnel_id));
    }

    pub fn runtime_for(&self, id: Uuid) -> Option<&RuntimeTunnel> {
        self.runtime.tunnels.iter().find(|r| r.id == id)
    }

    pub fn host_by_id(&self, id: Uuid) -> Option<&HostDto> {
        self.hosts.iter().find(|h| h.id == id)
    }

    pub fn drain_events(&mut self, mut app: Option<&mut AppControl<'_>>) {
        while let Ok(event) = self.rx.try_recv() {
            match event {
                AppEvent::ShowMainWindow { only_for_prompt } => {
                    if self.shutting_down {
                        continue;
                    }
                    if only_for_prompt
                        && self.host_key_prompts.is_empty()
                        && self.key_prompts.is_empty()
                    {
                        continue;
                    }
                    self.bridge.hide_tray_panel();
                    if let Some(ctrl) = app.as_deref_mut() {
                        if ctrl.windows().contains(&Window::MAIN) {
                            ctrl.focus_window(Window::MAIN);
                        } else {
                            let opts = self.main_window_options();
                            ctrl.open_window(Window::MAIN, opts);
                        }
                    }
                }
                AppEvent::QuitRequested => {
                    self.start_quit();
                }
                AppEvent::RuntimeUpdated(snapshot) => {
                    self.runtime = snapshot;
                }
                AppEvent::ConfigChanged => {
                    self.refresh_lists();
                }
                AppEvent::HostKeyPrompts(list) => {
                    self.host_key_prompts = list;
                    self.host_key_busy = false;
                    self.host_key_error.clear();
                }
                AppEvent::KeyPassphrasePrompts(list) => {
                    let current_first = list.first().map(|p| p.id);
                    if current_first != self.key_prompt_id {
                        self.key_prompt_id = current_first;
                        self.key_passphrase.clear();
                        self.key_error.clear();
                    }
                    self.key_prompts = list;
                    self.key_busy = false;
                }
                AppEvent::LogAppended(entry) => {
                    self.logs.push(entry);
                    if self.logs.len() > 1000 {
                        let excess = self.logs.len() - 1000;
                        self.logs.drain(..excess);
                    }
                }
                AppEvent::LogsReset(entries) => {
                    self.logs = entries;
                }
                AppEvent::TunnelActionFinished { tunnel_id, result } => {
                    if self.busy_tunnel == Some(tunnel_id) {
                        self.busy_tunnel = None;
                    }
                    if let Err(e) = result {
                        self.error = e;
                    }
                    self.runtime = self.bridge.service.get_runtime_snapshot();
                }
                AppEvent::HostSaved(result) => match result {
                    Ok(_) => {
                        self.host_draft = None;
                        self.refresh_lists();
                    }
                    Err(e) => {
                        if let Some(draft) = &mut self.host_draft {
                            draft.busy = false;
                            draft.error = e;
                        } else {
                            self.error = e;
                        }
                    }
                },
                AppEvent::TunnelSaved(result) => match result {
                    Ok(_) => {
                        self.tunnel_draft = None;
                        self.refresh_lists();
                    }
                    Err(e) => {
                        if let Some(draft) = &mut self.tunnel_draft {
                            draft.busy = false;
                            draft.error = e;
                        } else {
                            self.error = e;
                        }
                    }
                },
                AppEvent::Deleted { id, kind, result } => {
                    self.delete_busy = false;
                    match result {
                        Ok(()) => {
                            self.deletion = None;
                            self.delete_error.clear();
                            if kind == DeleteKind::Tunnel && self.detail_id == Some(id) {
                                self.detail_id = None;
                                self.traffic = None;
                            } else if kind == DeleteKind::Host {
                                self.host_tests.remove(&id);
                            }
                            self.refresh_lists();
                        }
                        Err(e) => {
                            self.delete_error = e;
                        }
                    }
                }
                AppEvent::SettingsSaved { settings, result } => {
                    self.busy_settings = false;
                    match result {
                        Ok(()) => {
                            self.settings = settings.clone();
                            self.saved_settings = settings;
                            self.settings_saved = true;
                            self.error.clear();
                        }
                        Err(e) => {
                            self.error = e;
                        }
                    }
                }
                AppEvent::HostTestFinished { host_id, result } => match result {
                    Ok(res) => {
                        let msg = format!("{} ({} ms)", self.t(&res.message), res.elapsed_ms);
                        self.host_tests.insert(
                            host_id,
                            HostTestState {
                                running: false,
                                error: false,
                                message: msg,
                            },
                        );
                    }
                    Err(e) => {
                        self.host_tests.insert(
                            host_id,
                            HostTestState {
                                running: false,
                                error: true,
                                message: e,
                            },
                        );
                    }
                },
                AppEvent::TrafficSampled { tunnel_id, result } => {
                    if let Some(state) = &mut self.traffic
                        && state.tunnel_id == tunnel_id
                    {
                        state.pending = false;
                        let now = Instant::now();
                        let time_label = chrono::Local::now().format("%H:%M:%S").to_string();
                        match result {
                            Ok(Some(sample)) => {
                                let rate =
                                    state.previous_sample.as_ref().and_then(|(prev_at, prev)| {
                                        if prev.started_at != sample.started_at {
                                            return None;
                                        }
                                        let seconds =
                                            now.saturating_duration_since(*prev_at).as_secs_f64();
                                        if seconds <= 0.0
                                            || seconds > 5.0
                                            || sample.sent_bytes < prev.sent_bytes
                                            || sample.received_bytes < prev.received_bytes
                                        {
                                            return None;
                                        }
                                        Some(TrafficRate {
                                            up: (sample.sent_bytes - prev.sent_bytes) as f64
                                                / seconds,
                                            down: (sample.received_bytes - prev.received_bytes)
                                                as f64
                                                / seconds,
                                        })
                                    });
                                state.current_rate = rate;
                                state.previous_sample = Some((now, sample.clone()));
                                state.latest_sample = Some(sample);
                                state.error.clear();
                                state.ready = true;
                                push_traffic_point(
                                    &mut state.points,
                                    TrafficPoint {
                                        at: now,
                                        time_label,
                                        rate,
                                    },
                                );
                            }
                            Ok(None) => {
                                state.current_rate = None;
                                state.previous_sample = None;
                                state.latest_sample = None;
                                state.error.clear();
                                state.ready = true;
                                push_traffic_point(
                                    &mut state.points,
                                    TrafficPoint {
                                        at: now,
                                        time_label,
                                        rate: None,
                                    },
                                );
                            }
                            Err(e) => {
                                state.error = e;
                                state.current_rate = None;
                                state.previous_sample = None;
                                state.latest_sample = None;
                                push_traffic_point(
                                    &mut state.points,
                                    TrafficPoint {
                                        at: now,
                                        time_label,
                                        rate: None,
                                    },
                                );
                            }
                        }
                    }
                }
                AppEvent::ExportFinished(result) => {
                    self.busy_export = false;
                    match result {
                        Ok(path) => {
                            self.export_path = path;
                            self.error.clear();
                        }
                        Err(e) => {
                            self.error = e;
                        }
                    }
                }
                AppEvent::ShutdownComplete => {
                    self.shutdown_ready = true;
                    if let Some(ctrl) = app.as_deref_mut() {
                        ctrl.quit();
                    }
                }
            }
        }
    }

    pub fn start_quit(&mut self) {
        if !self.shutting_down {
            self.shutting_down = true;
            self.bridge.begin_shutdown();
        }
    }

    fn render_sidebar(&mut self, ui: &mut Ui<'_>) {
        let running = self
            .runtime
            .tunnels
            .iter()
            .filter(|r| r.status == TunnelStatus::Running)
            .count();
        let tunnel_count = self.tunnels.len();
        let t_subtitle = self.t("SSH tunnel manager");
        let t_tunnels = self.t("Tunnels");
        let t_hosts = self.t("SSH Hosts");
        let t_logs = self.t("Logs");
        let t_settings = self.t("Settings");
        let t_about = self.t("About");
        let t_running = self.tw("{count} running", &[("count", &running.to_string())]);
        let dpi = ui.scale_factor();
        let content_font = chrome::resolve_font_size(self.settings.font_size, dpi);
        let icon_scale = chrome::resolve_icon_scale(self.settings.icon_scale_pct, dpi);
        let icon_font = chrome::sidebar_font(content_font, icon_scale);
        let text_scale = ui.theme().text_scale.max(1.0);
        let sidebar_w = (212.0 * (icon_font / 16.0) * text_scale).clamp(212.0, 360.0);

        let mut next_page = self.page;
        chrome::with_sidebar_icons(ui, content_font, icon_font, |ui| {
            let theme = ui.theme();
            let dot_color = if running > 0 {
                theme.success
            } else {
                theme.muted_foreground
            };
            ui.column()
                .w(sidebar_w)
                .h_fill()
                .bg_muted()
                .p(12)
                .gap(12)
                .children(|ui| {
                    // Brand header
                    ui.row()
                        .w_fill()
                        .gap(10)
                        .items_center()
                        .px(6)
                        .py(4)
                        .drag_window()
                        .children(|ui| {
                            let mark = ui.theme().font_size + 14.0;
                            let accent = ui.theme().accent;
                            ui.container(
                                Style::row()
                                    .w(mark)
                                    .h(mark)
                                    .bg(accent.alpha(0.14))
                                    .rounded(8)
                                    .items_center()
                                    .justify_center(),
                            )
                            .children(|ui| {
                                ui.icon(IconName::ArrowLeftRight).text_color(accent);
                            });
                            ui.column().gap(1).children(|ui| {
                                ui.text("TunnelWarden").font_semibold();
                                ui.text(&t_subtitle).text_sm().muted();
                            });
                        });

                    ui.separator();

                    // Navigation links
                    ui.column().w_fill().gap(2).children(|ui| {
                        if tunnel_count > 0 {
                            ui.sidebar_item(&mut next_page, Page::Tunnels, &t_tunnels)
                                .icon(IconName::ArrowLeftRight)
                                .badge(tunnel_count);
                        } else {
                            ui.sidebar_item(&mut next_page, Page::Tunnels, &t_tunnels)
                                .icon(IconName::ArrowLeftRight);
                        }
                        ui.sidebar_item(&mut next_page, Page::Hosts, &t_hosts)
                            .icon(IconName::Server);
                        ui.sidebar_item(&mut next_page, Page::Logs, &t_logs)
                            .icon(IconName::FileText);
                        ui.sidebar_item(&mut next_page, Page::Settings, &t_settings)
                            .icon(IconName::Settings);
                        ui.sidebar_item(&mut next_page, Page::About, &t_about)
                            .icon(IconName::Info);
                    });

                    ui.spacer();
                    ui.separator();

                    // Footer status indicator
                    ui.row()
                        .w_fill()
                        .px(6)
                        .py(2)
                        .gap(8)
                        .items_center()
                        .children(|ui| {
                            ui.canvas(8, 8).paint(|p| {
                                p.circle((4.0, 4.0), 4.0, 0.0, dot_color);
                                p.rounded(cpui::Rect::new(0.0, 0.0, 8.0, 8.0), 4.0, dot_color);
                            });
                            ui.text(&t_running).text_sm().muted();
                            ui.spacer();
                            ui.text(format!("v{APP_VERSION}")).text_sm().muted();
                        });
                });
        });

        if next_page != self.page {
            self.page = next_page;
            self.detail_id = None;
            self.traffic = None;
            self.error.clear();
        }
    }
}

impl App for TunnelWardenApp {
    fn update(&mut self, app: &mut AppControl<'_>) {
        if !self.waker_installed {
            self.bridge.set_waker(app.waker());
            self.waker_installed = true;
        }
        if !self.initial_open_done {
            self.initial_open_done = true;
            if self.open_on_startup {
                let opts = self.main_window_options();
                app.open_window(Window::MAIN, opts);
            }
        }
        self.drain_events(Some(app));
        if self.shutdown_ready {
            app.quit();
        }
        // Keep running even when 0 windows are open (tray-resident daemon).
    }

    fn close_requested(&mut self, _window: Window) -> bool {
        if self.close_bypass || self.shutdown_ready {
            self.close_bypass = false;
            return true;
        }
        if self.has_unsaved_or_active_work() {
            self.close_confirm = true;
            return false;
        }
        self.bridge.service.cancel_ui_questions();
        self.traffic = None;
        if self.saved_settings.close_to_tray {
            true
        } else {
            self.start_quit();
            false
        }
    }

    fn ui(&mut self, ui: &mut Ui<'_>) {
        // Ensure events arriving during frames (or in headless tests) are applied immediately.
        self.drain_events(None);

        let desired_locale = cpui_locale(self.settings.language);
        if ui.locale() != desired_locale {
            ui.set_locale(desired_locale);
        }
        chrome::apply_presentation(self, ui);

        let background = ui.theme().background;
        let shutting_down = self.shutting_down;
        ui.column().fill().bg(background).children(|ui| {
            if shutting_down {
                chrome::title_bar(self, ui);
                let msg = self.t("Working…");
                ui.column()
                    .fill()
                    .items_center()
                    .justify_center()
                    .gap(12)
                    .children(|ui| {
                        ui.spinner();
                        ui.text(&msg).muted();
                    });
                return;
            }

            ui.row().fill().children(|ui| {
                self.render_sidebar(ui);
                ui.vertical_separator();

                let page_bg = ui.theme().background;
                ui.column().fill().bg(page_bg).children(|ui| {
                    chrome::title_bar(self, ui);
                    ui.column()
                        .fill()
                        .px(24)
                        .pb(24)
                        .pt(4)
                        .gap(16)
                        .children(|ui| {
                            // Global error banner (when no modal owns the error)
                            if !self.error.is_empty()
                                && self.deletion.is_none()
                                && self.host_key_prompts.is_empty()
                            {
                                let err_text = self.t(&self.error);
                                if ui.alert(&err_text).danger().closable().closed() {
                                    self.error.clear();
                                }
                            }

                            match self.page {
                                Page::Tunnels => {
                                    if let Some(detail_id) = self.detail_id {
                                        tunnel_details::render(self, ui, detail_id);
                                    } else {
                                        tunnels::render(self, ui);
                                    }
                                }
                                Page::Hosts => hosts::render(self, ui),
                                Page::Logs => logs::render(self, ui),
                                Page::Settings => settings::render(self, ui),
                                Page::About => about::render(self, ui),
                            }
                        });
                });
            });
        });

        if !shutting_down {
            dialogs::render_all(self, ui);
        }
    }
}

pub fn cpui_locale(language: Language) -> Locale {
    match language.resolved() {
        Language::Chinese => Locale::zh_cn(),
        Language::English | Language::System => Locale::en(),
    }
}

pub fn endpoint(host: &str, port: u16) -> String {
    if host.contains(':') && !host.starts_with('[') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    }
}

pub fn status_tone(status: TunnelStatus) -> Tone {
    match status {
        TunnelStatus::Running => Tone::Success,
        TunnelStatus::Connecting | TunnelStatus::Retrying => Tone::Warning,
        TunnelStatus::Error => Tone::Danger,
        TunnelStatus::Stopped => Tone::Neutral,
    }
}

pub fn status_key(status: TunnelStatus) -> &'static str {
    match status {
        TunnelStatus::Stopped => "stopped",
        TunnelStatus::Connecting => "connecting",
        TunnelStatus::Running => "running",
        TunnelStatus::Retrying => "retrying",
        TunnelStatus::Error => "error",
    }
}

pub fn mode_badge(kind: ForwardKind) -> &'static str {
    match kind {
        ForwardKind::Local => "L",
        ForwardKind::Remote => "R",
        ForwardKind::Dynamic => "D",
    }
}

pub fn format_local_time_ms(epoch_ms: u64) -> String {
    let secs = (epoch_ms / 1000) as i64;
    let nanos = ((epoch_ms % 1000) * 1_000_000) as u32;
    chrono::DateTime::from_timestamp(secs, nanos)
        .map(|dt| {
            dt.with_timezone(&chrono::Local)
                .format("%H:%M:%S")
                .to_string()
        })
        .unwrap_or_else(|| epoch_ms.to_string())
}

pub fn format_rfc3339_local(ts: &str) -> String {
    chrono::DateTime::parse_from_rfc3339(ts)
        .map(|dt| {
            dt.with_timezone(&chrono::Local)
                .format("%Y-%m-%d %H:%M:%S")
                .to_string()
        })
        .unwrap_or_else(|_| ts.to_string())
}

fn push_traffic_point(points: &mut Vec<TrafficPoint>, point: TrafficPoint) {
    let cutoff = point.at.checked_sub(Duration::from_secs(300));
    if let Some(cutoff) = cutoff {
        points.retain(|p| p.at >= cutoff);
    }
    points.push(point);
    if points.len() > 301 {
        let excess = points.len() - 301;
        points.drain(..excess);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};
    use tunnelwarden_core::{credentials::SecretStore, service::AppService, storage::ConfigStore};

    #[derive(Default)]
    struct MemorySecrets(Mutex<HashMap<Uuid, String>>);
    impl SecretStore for MemorySecrets {
        fn get(&self, host: Uuid) -> Result<Option<String>, String> {
            Ok(self.0.lock().unwrap().get(&host).cloned())
        }
        fn set(&self, host: Uuid, password: &str) -> Result<(), String> {
            self.0.lock().unwrap().insert(host, password.to_string());
            Ok(())
        }
        fn delete(&self, host: Uuid) -> Result<(), String> {
            self.0.lock().unwrap().remove(&host);
            Ok(())
        }
    }

    fn test_app() -> (tokio::runtime::Runtime, tempfile::TempDir, TunnelWardenApp) {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .unwrap();
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(ConfigStore::open(dir.path().join("config.json")).unwrap());
        let service =
            rt.block_on(async { AppService::new(store, Arc::new(MemorySecrets::default())) });
        let (bridge, rx) = BackendBridge::new(service, rt.handle().clone());
        let app = TunnelWardenApp::new(bridge, rx, true);
        (rt, dir, app)
    }

    #[test]
    fn offscreen_renders_all_pages_and_bilingual_switch() {
        let (rt, _dir, mut app) = test_app();
        let mut target = cpui::Offscreen::new(1080.0, 720.0, 1.0).unwrap();
        let mut ctx = cpui::Context::new(cpui::Theme::light());

        for lang in [Language::English, Language::Chinese] {
            app.settings.language = lang;
            for page in [
                Page::Tunnels,
                Page::Hosts,
                Page::Logs,
                Page::Settings,
                Page::About,
            ] {
                app.page = page;
                let out = ctx.frame(&mut target, &mut app);
                assert!(out.drawn || page == Page::Tunnels);
                let tree = ctx.accessibility();
                assert!(!tree.nodes.is_empty());
            }
        }
        rt.block_on(app.bridge.service.runtime.shutdown()).unwrap();
    }

    #[test]
    fn offscreen_renders_tunnel_details_and_dialogs_cleanly() {
        let (rt, _dir, mut app) = test_app();
        let host = HostDto {
            id: Uuid::new_v4(),
            name: "Prod Bastion".into(),
            hostname: "bastion.example.test".into(),
            ssh_port: 22,
            username: "deploy".into(),
            auth_method: AuthMethod::Agent,
            identity_file: String::new(),
            jump_chain: vec![],
            keepalive_seconds: 30,
            has_password: false,
        };
        let saved_host = rt
            .block_on(app.bridge.service.save_host(SaveHost {
                profile: host,
                password: None,
                clear_password: false,
            }))
            .unwrap();
        let tunnel = TunnelDto {
            id: Uuid::new_v4(),
            name: "Postgres".into(),
            kind: ForwardKind::Local,
            host_id: saved_host.id,
            listen_address: "127.0.0.1".into(),
            listen_port: 15432,
            target_host: "127.0.0.1".into(),
            target_port: 5432,
            auto_start: true,
        };
        let saved_tunnel = rt.block_on(app.bridge.service.save_tunnel(tunnel)).unwrap();
        app.refresh_lists();

        let mut target = cpui::Offscreen::new(1080.0, 720.0, 1.0).unwrap();
        let mut ctx = cpui::Context::new(cpui::Theme::dark());

        // Render details tabs including Traffic canvas
        app.select_detail(saved_tunnel.id);
        for tab in [DetailTab::Overview, DetailTab::Traffic, DetailTab::History] {
            app.detail_tab = tab;
            ctx.frame(&mut target, &mut app);
        }

        // Render editor dialogs and verify close_requested guards unsaved edits
        app.detail_id = None;
        app.tunnel_draft = Some(TunnelDraft::from_tunnel(&saved_tunnel));
        assert!(!app.close_requested(Window::MAIN));
        assert!(app.close_confirm);
        ctx.frame(&mut target, &mut app);

        app.discard_transient_ui_state();
        app.saved_settings.close_to_tray = true;
        assert!(app.close_requested(Window::MAIN));

        rt.block_on(app.bridge.service.runtime.shutdown()).unwrap();
    }
}
