mod apps;
mod format;
mod inspection;
mod network;
mod system;
mod theme;
mod timeline;

use std::time::{Duration, Instant};

use eframe::egui;

use crate::{
    config::{
        BOOT_EVENTS_REFRESH, BOOT_HISTORY_WINDOW, STATS_WINDOW, TIMELINE_WINDOW,
        TRAFFIC_HISTORY_REFRESH, UI_REFRESH,
    },
    domain::{AppCrash, AppName, AppStats, BootEvent, Session},
    error::Result,
    network::AppTraffic,
    ports::{AppCrashSource, BootEventSource, Clock, StatsRepository, TrafficView, WindowControl},
    units::Seconds,
};

pub use theme::apply as apply_theme;

/// True, and restarts the timer, when `every` has passed since the last time.
fn is_due(last: &mut Option<Instant>, every: Duration) -> bool {
    let due = last.is_none_or(|at| at.elapsed() >= every);
    if due {
        *last = Some(Instant::now());
    }
    due
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Apps,
    Timeline,
    Network,
    Requests,
    System,
}

impl Tab {
    const ALL: [Tab; 5] = [
        Tab::Apps,
        Tab::Timeline,
        Tab::Network,
        Tab::Requests,
        Tab::System,
    ];

    fn label(self) -> &'static str {
        match self {
            Tab::Apps => "Apps",
            Tab::Timeline => "Timeline",
            Tab::Network => "Network",
            Tab::Requests => "Requests",
            Tab::System => "System",
        }
    }
}

#[derive(Default)]
struct Snapshot {
    stats: Vec<AppStats>,
    sessions: Vec<Session>,
    /// Window-open time within the selected Apps period, and the period it was loaded for.
    running: Vec<(AppName, Seconds)>,
    running_period: Option<apps::Period>,
    boot_events: Vec<BootEvent>,
    app_crashes: Vec<AppCrash>,
    system_loaded: bool,
    traffic_history: Vec<AppTraffic>,
}

pub struct AppWatchUi {
    stats: Box<dyn StatsRepository>,
    boot_events: Box<dyn BootEventSource>,
    app_crashes: Box<dyn AppCrashSource>,
    traffic: Box<dyn TrafficView>,
    clock: Box<dyn Clock>,
    window: Option<Box<dyn WindowControl>>,
    tab: Tab,
    snapshot: Snapshot,
    last_refresh: Option<Instant>,
    last_boot_refresh: Option<Instant>,
    last_traffic_history_refresh: Option<Instant>,
    error: Option<String>,
    search: String,
    inspection: crate::inspection::Inspection,
    selected_request: Option<u64>,
    stats_period: apps::Period,
    launch_executable: String,
    launch_args: String,
    relaunch_pid: String,
    launch_message: Option<String>,
    network_search: String,
    network_selected_app: Option<String>,
    network_action_message: Option<String>,
}

impl AppWatchUi {
    pub fn new(
        stats: impl StatsRepository + 'static,
        boot_events: impl BootEventSource + 'static,
        app_crashes: impl AppCrashSource + 'static,
        traffic: impl TrafficView + 'static,
        clock: impl Clock + 'static,
    ) -> Self {
        Self {
            stats: Box::new(stats),
            boot_events: Box::new(boot_events),
            app_crashes: Box::new(app_crashes),
            traffic: Box::new(traffic),
            clock: Box::new(clock),
            window: None,
            tab: Tab::Apps,
            snapshot: Snapshot::default(),
            last_refresh: None,
            last_boot_refresh: None,
            last_traffic_history_refresh: None,
            error: None,
            search: String::new(),
            inspection: crate::inspection::Inspection::default(),
            selected_request: None,
            stats_period: apps::Period::AllTime,
            launch_executable: String::new(),
            launch_args: String::new(),
            relaunch_pid: String::new(),
            launch_message: None,
            network_search: String::new(),
            network_selected_app: None,
            network_action_message: None,
        }
    }

    /// Closing the window then hides it instead of exiting, until the user chooses Quit.
    pub fn with_window_control(mut self, window: impl WindowControl + 'static) -> Self {
        self.window = Some(Box::new(window));
        self
    }

    fn hide_instead_of_closing(&self, ctx: &egui::Context) {
        let Some(window) = &self.window else { return };
        if ctx.input(|input| input.viewport().close_requested()) && !window.quit_requested() {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            window.hide();
        }
    }

    fn refresh_if_due(&mut self) {
        // Picking another period must not wait for the next timer tick.
        if self.tab == Tab::Apps && self.snapshot.running_period != Some(self.stats_period) {
            self.last_refresh = None;
        }
        if self
            .last_refresh
            .is_some_and(|at| at.elapsed() < UI_REFRESH)
        {
            return;
        }
        self.last_refresh = Some(Instant::now());
        if self.tab == Tab::System
            && self.error.is_some()
            && self
                .last_boot_refresh
                .is_some_and(|at| at.elapsed() < BOOT_EVENTS_REFRESH)
        {
            return;
        }
        self.error = self.reload().err().map(|error| error.to_string());
    }

    /// Loads only what the open tab shows; the history tables grow without bound, so scans stay rare.
    fn reload(&mut self) -> Result<()> {
        let now = self.clock.now();
        match self.tab {
            Tab::Apps => {
                // Remember the attempted period before any fallible query so failures
                // are retried on the refresh timer rather than on every frame.
                self.snapshot.running = Vec::new();
                self.snapshot.running_period = Some(self.stats_period);
                self.snapshot.stats = self.stats.app_stats()?;
                self.snapshot.sessions = self.stats.sessions_since(now - STATS_WINDOW)?;
                if let Some(start) = self.stats_period.since(now) {
                    self.snapshot.running = self.stats.running_between(start, now)?;
                }
            }
            Tab::Timeline => {
                self.snapshot.sessions = self.stats.sessions_since(now - TIMELINE_WINDOW)?
            }
            Tab::Network => {
                if is_due(
                    &mut self.last_traffic_history_refresh,
                    TRAFFIC_HISTORY_REFRESH,
                ) {
                    self.snapshot.traffic_history = self.stats.traffic_totals()?;
                }
            }
            Tab::Requests => {}
            Tab::System => {
                // Marked before the query so a failing Event Log read is not retried every second.
                if is_due(&mut self.last_boot_refresh, BOOT_EVENTS_REFRESH) {
                    let since = now - BOOT_HISTORY_WINDOW;
                    let events = self.boot_events.events_since(since)?;
                    let crashes = self.app_crashes.crashes_since(since)?;
                    self.snapshot.boot_events = events;
                    self.snapshot.app_crashes = crashes;
                    self.snapshot.system_loaded = true;
                }
            }
        }
        Ok(())
    }

    fn tab_bar(&mut self, ui: &mut egui::Ui) {
        egui::Frame::new()
            .fill(theme::PANEL)
            .inner_margin(egui::Margin::symmetric(24, 15))
            .show(ui, |ui| {
                let wide = ui.available_width() >= 760.0;
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        egui::RichText::new("AW")
                            .size(21.0)
                            .strong()
                            .color(theme::ACCENT),
                    );
                    ui.vertical(|ui| {
                        ui.label(egui::RichText::new("AppWatch").size(19.0).strong());
                        ui.label(
                            egui::RichText::new("Your activity, on your device")
                                .size(10.0)
                                .color(theme::MUTED),
                        );
                    });
                    if wide {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            for tab in Tab::ALL.into_iter().rev() {
                                self.tab_button(ui, tab);
                            }
                        });
                    } else {
                        ui.add_space(12.0);
                        for tab in Tab::ALL {
                            self.tab_button(ui, tab);
                        }
                    }
                });
            });
    }

    fn tab_button(&mut self, ui: &mut egui::Ui, tab: Tab) {
        if ui
            .selectable_value(&mut self.tab, tab, tab.label())
            .clicked()
        {
            self.last_refresh = None;
            self.error = None;
            if tab == Tab::System {
                self.last_boot_refresh = None;
            }
        }
    }

    fn content(&mut self, ui: &mut egui::Ui) {
        if let Some(error) = &self.error {
            egui::Frame::new().fill(theme::PANEL).stroke(egui::Stroke::new(1.0, theme::DANGER))
                .inner_margin(12).show(ui, |ui| {
                    ui.colored_label(theme::DANGER, format!("Could not refresh data: {error}"));
                    ui.label("AppWatch will try again automatically. Previously loaded data may be out of date.");
                });
            ui.add_space(14.0);
        }
        match self.tab {
            Tab::Apps => apps::show(
                ui,
                &self.snapshot.stats,
                &self.snapshot.sessions,
                &self.snapshot.running,
                &mut self.search,
                self.clock.now(),
                &mut self.stats_period,
            ),
            Tab::Timeline => timeline::show(ui, &self.snapshot.sessions, self.clock.now()),
            Tab::Network => network::show(
                ui,
                &self.traffic.snapshot(),
                &self.snapshot.traffic_history,
                &self.inspection,
                &mut self.network_search,
                &mut self.network_selected_app,
                &mut self.network_action_message,
            ),
            Tab::Requests => inspection::show(
                ui,
                &self.inspection,
                &mut self.selected_request,
                &mut self.launch_executable,
                &mut self.launch_args,
                &mut self.relaunch_pid,
                &mut self.launch_message,
            ),
            Tab::System => system::show(
                ui,
                &self.snapshot.boot_events,
                &self.snapshot.app_crashes,
                self.clock.now(),
                self.snapshot.system_loaded,
            ),
        }
    }
}

impl eframe::App for AppWatchUi {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.hide_instead_of_closing(ui.ctx());
        self.refresh_if_due();
        ui.ctx().request_repaint_after(UI_REFRESH);
        egui::Panel::top("tabs").show(ui, |ui| self.tab_bar(ui));
        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(theme::BG)
                    .inner_margin(egui::Margin::symmetric(28, 24)),
            )
            .show(ui, |ui| self.content(ui));
    }
}
