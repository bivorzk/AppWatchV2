mod apps;
mod format;
mod network;
mod system;
mod theme;
mod timeline;

use std::time::Instant;

use eframe::egui;

use crate::{
    config::{BOOT_EVENTS_REFRESH, BOOT_HISTORY_WINDOW, TIMELINE_WINDOW, UI_REFRESH},
    domain::{AppStats, BootEvent, Session},
    network::AppTraffic,
    error::Result,
    ports::{BootEventSource, Clock, StatsRepository, TrafficView},
};

pub use theme::apply as apply_theme;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Apps,
    Timeline,
    Network,
    System,
}

impl Tab {
    const ALL: [Tab; 4] = [Tab::Apps, Tab::Timeline, Tab::Network, Tab::System];

    fn label(self) -> &'static str {
        match self {
            Tab::Apps => "Apps",
            Tab::Timeline => "Timeline",
            Tab::Network => "Network",
            Tab::System => "System",
        }
    }
}

#[derive(Default)]
struct Snapshot {
    stats: Vec<AppStats>,
    sessions: Vec<Session>,
    boot_events: Vec<BootEvent>,
    traffic_history: Vec<AppTraffic>,
}

pub struct AppWatchUi {
    stats: Box<dyn StatsRepository>,
    boot_events: Box<dyn BootEventSource>,
    traffic: Box<dyn TrafficView>,
    clock: Box<dyn Clock>,
    tab: Tab,
    snapshot: Snapshot,
    last_refresh: Option<Instant>,
    last_boot_refresh: Option<Instant>,
    error: Option<String>,
    search: String,
}

impl AppWatchUi {
    pub fn new(
        stats: impl StatsRepository + 'static,
        boot_events: impl BootEventSource + 'static,
        traffic: impl TrafficView + 'static,
        clock: impl Clock + 'static,
    ) -> Self {
        Self {
            stats: Box::new(stats),
            boot_events: Box::new(boot_events),
            traffic: Box::new(traffic),
            clock: Box::new(clock),
            tab: Tab::Apps,
            snapshot: Snapshot::default(),
            last_refresh: None,
            last_boot_refresh: None,
            error: None,
            search: String::new(),
        }
    }

    fn refresh_if_due(&mut self) {
        if self
            .last_refresh
            .is_some_and(|at| at.elapsed() < UI_REFRESH)
        {
            return;
        }
        self.last_refresh = Some(Instant::now());
        self.error = self.reload().err().map(|error| error.to_string());
    }

    fn reload(&mut self) -> Result<()> {
        let now = self.clock.now();
        self.snapshot.stats = self.stats.app_stats()?;
        self.snapshot.traffic_history = self.stats.traffic_totals()?;
        self.snapshot.sessions = self.stats.sessions_since(now - TIMELINE_WINDOW)?;
        // Only the System tab shows boot events, so only pay for the Event Log query there.
        let boot_due = self
            .last_boot_refresh
            .is_none_or(|at| at.elapsed() >= BOOT_EVENTS_REFRESH);
        if self.tab == Tab::System && boot_due {
            self.snapshot.boot_events = self.boot_events.events_since(now - BOOT_HISTORY_WINDOW)?;
            self.last_boot_refresh = Some(Instant::now());
        }
        Ok(())
    }

    fn tab_bar(&mut self, ui: &mut egui::Ui) {
        egui::Frame::new()
            .fill(theme::PANEL)
            .inner_margin(egui::Margin::symmetric(24, 15))
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(egui::RichText::new("?").size(23.0).color(theme::ACCENT));
                    ui.vertical(|ui| {
                        ui.label(egui::RichText::new("AppWatch").size(19.0).strong());
                        ui.label(
                            egui::RichText::new("YOUR ACTIVITY, ON YOUR DEVICE")
                                .size(9.0)
                                .color(theme::MUTED),
                        );
                    });
                    ui.add_space(38.0);
                    for tab in Tab::ALL {
                        if ui
                            .selectable_value(&mut self.tab, tab, tab.label())
                            .clicked()
                            && tab == Tab::System
                        {
                            self.last_refresh = None;
                        }
                    }
                });
            });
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
            Tab::Apps => apps::show(ui, &self.snapshot.stats, &mut self.search),
            Tab::Timeline => timeline::show(ui, &self.snapshot.sessions, self.clock.now()),
            Tab::Network => network::show(ui, &self.traffic.snapshot(), &self.snapshot.traffic_history),
            Tab::System => system::show(ui, &self.snapshot.boot_events),
        }
    }
}

impl eframe::App for AppWatchUi {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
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
