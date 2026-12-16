mod apps;
mod database;
mod inspection;
mod network;
mod process_icons;
mod system;
mod theme;
mod timeline;
mod widgets;

use eframe::egui;

use crate::{
    common::config::UI_REFRESH,
    common::ports::{AppCrashSource, BootEventSource, Clock, DatabaseInspector, RequestStoreFactory, StatsRepository,
        TrafficView, WindowControl},
    presentation::{
        format,
        shell::{ShellViewModel, Tab},
    },
};

pub use theme::apply as apply_theme;

/// The widest the page content grows; beyond this the sides stay empty.
const CONTENT_MAX_WIDTH: f32 = 1280.0;

/// egui view over [`ShellViewModel`]: draws its state and forwards user input to it.
pub struct AppWatchUi {
    vm: ShellViewModel,
    window: Option<Box<dyn WindowControl>>,
}

impl AppWatchUi {
    pub fn new(
        stats: impl StatsRepository + DatabaseInspector + 'static,
        boot_events: impl BootEventSource + 'static,
        app_crashes: impl AppCrashSource + 'static,
        traffic: impl TrafficView + 'static,
        clock: impl Clock + 'static,
        request_store: RequestStoreFactory,
    ) -> Self {
        Self {
            vm: ShellViewModel::new(stats, boot_events, app_crashes, traffic, clock, request_store),
            window: None,
        }
    }

    /// Starts the inspection proxy right away instead of waiting for the Start proxy button.
    pub fn with_proxy_started(mut self) -> Self {
        self.vm.start_proxy();
        self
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

    fn tab_bar(&mut self, ui: &mut egui::Ui) {
        egui::Frame::new()
            .fill(theme::PANEL)
            .inner_margin(egui::Margin::symmetric(24, 15))
            .show(ui, |ui| {
                // Brand and tabs line up with the content column below; the bar itself spans the window.
                ui.set_min_width(ui.available_width());
                let full = ui.max_rect();
                let side = ((full.width() - CONTENT_MAX_WIDTH) / 2.0).max(0.0);
                ui.scope_builder(egui::UiBuilder::new().max_rect(full.shrink2(egui::vec2(side, 0.0))), |ui| {
                let wide = ui.available_width() >= 760.0;
                ui.horizontal_wrapped(|ui| {
                    egui::Frame::new()
                        .fill(theme::SURFACE_HOVER)
                        .stroke(egui::Stroke::new(1.0, theme::ACCENT.gamma_multiply(0.45)))
                        .corner_radius(theme::CARD_RADIUS)
                        .inner_margin(egui::Margin::symmetric(8, 4))
                        .show(ui, |ui| {
                            ui.label(
                                egui::RichText::new("AW")
                                    .size(20.0)
                                    .strong()
                                    .color(theme::ACCENT),
                            );
                        });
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
            });
    }

    fn tab_button(&mut self, ui: &mut egui::Ui, tab: Tab) {
        let selected = self.vm.tab == tab;
        let response = ui.selectable_label(selected, tab.label());
        // The accent underline grows out from the middle, so a change of tab is followed by eye.
        let grown = ui.ctx().animate_bool_with_time_and_easing(
            response.id.with("underline"),
            selected,
            0.18,
            egui::emath::easing::cubic_out,
        );
        if grown > 0.0 {
            let rect = response.rect;
            let line = egui::Rect::from_center_size(
                egui::pos2(rect.center().x, rect.bottom() + 2.0),
                egui::vec2((rect.width() - 12.0) * grown, 2.0),
            );
            ui.painter().rect_filled(line, 1.0, theme::ACCENT);
        }
        if response.clicked() {
            self.vm.select_tab(tab);
        }
    }

    fn content(&mut self, ui: &mut egui::Ui) {
        let vm = &mut self.vm;
        if let Some(error) = &vm.error {
            widgets::card(ui, theme::DANGER, 14, |ui| {
                ui.colored_label(theme::DANGER, format!("Could not refresh data: {error}"));
                ui.label("AppWatch will try again automatically. Previously loaded data may be out of date.");
            });
            ui.add_space(14.0);
        }
        let now = vm.now();
        match vm.tab {
            Tab::Apps => apps::show(
                ui,
                &vm.snapshot.stats,
                &vm.snapshot.sessions,
                &vm.snapshot.running,
                now,
                &mut vm.apps,
            ),
            Tab::Timeline => timeline::show(ui, &vm.snapshot.sessions, now),
            Tab::Network => {
                let label = if vm.network.is_paused() {
                    "Resume live traffic view"
                } else {
                    "Pause live traffic view"
                };
                if ui.button(label).clicked() {
                    vm.toggle_traffic_pause();
                }
                if vm.network.is_paused() {
                    ui.label("Traffic figures are paused at their last values. Capture, saved history and request inspection continue.");
                }
                let live = vm.live_traffic();
                network::show(
                    ui,
                    &live,
                    &vm.running_processes,
                    &vm.snapshot.traffic_history,
                    &vm.snapshot.saved_connections,
                    &vm.inspection,
                    &mut vm.network,
                );
            }
            Tab::Requests => inspection::show(ui, &vm.inspection, &mut vm.requests),
            Tab::Database => database::show(ui, &mut vm.database),
            Tab::System => system::show(
                ui,
                &vm.snapshot.boot_events,
                &vm.snapshot.app_crashes,
                now,
                vm.snapshot.system_loaded,
            ),
        }
    }
}

impl eframe::App for AppWatchUi {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.hide_instead_of_closing(ui.ctx());
        self.vm.refresh_if_due();
        self.vm.load_saved_requests_if_asked();
        ui.ctx().request_repaint_after(UI_REFRESH);
        egui::Panel::top("tabs").show(ui, |ui| self.tab_bar(ui));
        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(theme::BG)
                    .inner_margin(egui::Margin::symmetric(28, 24)),
            )
            .show(ui, |ui| {
                // On a wide window the content stays one readable column in the middle,
                // not stretched edge to edge or stuck against the left.
                let full = ui.max_rect();
                let side = ((full.width() - CONTENT_MAX_WIDTH) / 2.0).max(0.0);
                ui.scope_builder(
                    egui::UiBuilder::new().max_rect(full.shrink2(egui::vec2(side, 0.0))),
                    |ui| self.content(ui),
                );
            });
    }
}
