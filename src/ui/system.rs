use eframe::egui::{self, Color32, RichText};

use super::{apps, format, theme};
use crate::{
    common::config::BOOT_HISTORY_WINDOW,
    common::domain::{AppCrash, BootEvent, BootEventKind},
    presentation::system::{HealthNote, crash_counts, summary as summarize},
    common::units::{SECONDS_PER_DAY, Timestamp},
};

pub fn show(
    ui: &mut egui::Ui,
    events: &[BootEvent],
    crashes: &[AppCrash],
    now: Timestamp,
    loaded: bool,
) {
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.label(RichText::new("System health").size(28.0).strong());
            ui.label(
                RichText::new(format!(
                    "Windows events from the last {} days.",
                    BOOT_HISTORY_WINDOW / SECONDS_PER_DAY
                ))
                .color(theme::MUTED),
            );
            ui.add_space(22.0);
            if !loaded {
                apps::empty(
                    ui,
                    "System history unavailable",
                    "Windows event data has not been loaded yet.",
                );
                return;
            }
            summary(ui, events, crashes, now);

            if ui.available_width() >= 900.0 {
                ui.columns(2, |columns| {
                    app_crashes(&mut columns[0], crashes);
                    system_events(&mut columns[1], events);
                });
            } else {
                app_crashes(ui, crashes);
                system_events(ui, events);
            }
            ui.add_space(20.0);
        });
}

fn app_crashes(ui: &mut egui::Ui, crashes: &[AppCrash]) {
    section(
        ui,
        "Application crashes",
        "Application Error events recorded by Windows.",
    );
    if crashes.is_empty() {
        apps::empty(
            ui,
            "No application crashes found",
            "No application crash events were found in this period.",
        );
    } else {
        let counts = crash_counts(crashes);
        let bars: Vec<_> = counts
            .iter()
            .take(5)
            .map(|(app, count)| (app.as_str(), *count as i64, count.to_string()))
            .collect();
        ui.label(RichText::new("Most reported apps").color(theme::MUTED));
        ui.add_space(6.0);
        apps::bars(ui, &bars);
        ui.add_space(16.0);
        egui::ScrollArea::horizontal()
            .id_salt("app_crashes_scroll")
            .show(ui, |ui| {
                egui::Grid::new("app_crashes")
                    .striped(true)
                    .spacing(theme::GRID_SPACING)
                    .show(ui, |ui| {
                        ui.label(RichText::new("Date and time").small().color(theme::MUTED));
                        ui.label(RichText::new("Application").small().color(theme::MUTED));
                        ui.end_row();
                        for crash in crashes {
                            ui.label(format::local_time(crash.at));
                            ui.label(RichText::new(crash.app.as_str()).strong());
                            ui.end_row();
                        }
                    });
            });
    }
}

fn system_events(ui: &mut egui::Ui, events: &[BootEvent]) {
    section(
        ui,
        "System events",
        "Starts and shutdowns from the Windows System log. One unexpected shutdown may have multiple entries.",
    );
    if events.is_empty() {
        apps::empty(
            ui,
            "No system events found",
            "No starts or shutdowns were found in this period.",
        );
    } else {
        egui::ScrollArea::horizontal()
            .id_salt("boot_events_scroll")
            .show(ui, |ui| {
                egui::Grid::new("boot_events")
                    .striped(true)
                    .spacing(theme::GRID_SPACING)
                    .show(ui, |ui| {
                        ui.label(RichText::new("Date and time").small().color(theme::MUTED));
                        ui.label(RichText::new("Event").small().color(theme::MUTED));
                        ui.end_row();
                        for event in events {
                            ui.label(format::local_time(event.at));
                            let (label, color) = describe(event.kind);
                            ui.label(RichText::new(label).color(color));
                            ui.end_row();
                        }
                    });
            });
    }
}

fn describe(kind: BootEventKind) -> (&'static str, Color32) {
    match kind {
        BootEventKind::Start => ("Started", theme::SUCCESS),
        BootEventKind::Restart => ("Restarted", theme::ACCENT),
        BootEventKind::CleanShutdown => ("Shut down", theme::WARNING),
        BootEventKind::Unexpected => ("Unexpected shutdown", theme::DANGER),
    }
}

fn summary(ui: &mut egui::Ui, events: &[BootEvent], crashes: &[AppCrash], now: Timestamp) {
    let summary = summarize(events, crashes, now);
    let health = &summary.health;
    let uptime = health
        .uptime
        .map_or_else(|| "Unknown".to_owned(), format::duration);
    egui::Frame::new().fill(theme::PANEL).stroke(egui::Stroke::new(1.0, theme::LINE_SOFT))
        .corner_radius(6).inner_margin(18).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            if ui.available_width() >= 700.0 {
                ui.columns(4, |columns| {
                    metric(&mut columns[0], "Time since last start", &uptime);
                    metric(&mut columns[1], "Starts", &health.boots.to_string());
                    metric(&mut columns[2], "Unexpected shutdowns", &health.crashes.to_string());
                    metric(&mut columns[3], "App crash events", &summary.app_crash_events.to_string());
                });
            } else {
                ui.horizontal_wrapped(|ui| {
                    metric(ui, "Time since last start", &uptime);
                    metric(ui, "Starts", &health.boots.to_string());
                    metric(ui, "Unexpected shutdowns", &health.crashes.to_string());
                    metric(ui, "App crash events", &summary.app_crash_events.to_string());
                });
            }
            ui.add_space(8.0);
            let note = match summary.note {
                HealthNote::LastUnexpectedShutdown(at) => format!("Last unexpected shutdown reported around {}. Windows may record it on the next start.", format::local_time(at)),
                HealthNote::NoEvents => "No system events available to calculate uptime or shutdown history.".to_owned(),
                HealthNote::NoUnexpectedShutdowns => "No unexpected shutdowns reported in this period.".to_owned(),
            };
            ui.label(RichText::new(note).small().color(theme::MUTED));
        });
}

fn metric(ui: &mut egui::Ui, label: &str, value: &str) {
    ui.vertical(|ui| {
        ui.label(RichText::new(label).color(theme::MUTED));
        ui.label(RichText::new(value).size(24.0).strong());
    });
}

fn section(ui: &mut egui::Ui, title: &str, detail: &str) {
    ui.add_space(24.0);
    ui.label(RichText::new(title).size(19.0).strong());
    ui.label(RichText::new(detail).color(theme::MUTED));
    ui.add_space(10.0);
}
