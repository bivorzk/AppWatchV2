use eframe::egui::{self, Color32, RichText};

use super::{apps, format, theme};
use crate::domain::{BootEvent, BootEventKind};

pub fn show(ui: &mut egui::Ui, events: &[BootEvent]) {
    ui.label(RichText::new("System history").size(28.0).strong());
    ui.label(
        RichText::new("Starts and shutdowns recorded by Windows over the last 7 days.")
            .color(theme::MUTED),
    );
    ui.add_space(24.0);
    if events.is_empty() {
        apps::empty(
            ui,
            "No system events found",
            "Windows has not reported any events in this period.",
        );
        return;
    }
    egui::ScrollArea::vertical().show(ui, |ui| {
        egui::Grid::new("boot_events")
            .striped(true)
            .spacing(theme::GRID_SPACING)
            .show(ui, |ui| {
                ui.label(RichText::new("Date and time").color(theme::MUTED));
                ui.label(RichText::new("Event").color(theme::MUTED));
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

fn describe(kind: BootEventKind) -> (&'static str, Color32) {
    match kind {
        BootEventKind::Start => ("Started", theme::SUCCESS),
        BootEventKind::Restart => ("Restarted", theme::ACCENT),
        BootEventKind::CleanShutdown => ("Shut down", theme::WARNING),
        BootEventKind::Unexpected => ("Unexpected shutdown", theme::DANGER),
    }
}
