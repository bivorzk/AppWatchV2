use eframe::egui::{self, RichText};

use super::{format, theme};
use crate::domain::AppStats;

pub fn show(ui: &mut egui::Ui, stats: &[AppStats], search: &mut String) {
    ui.label(RichText::new("App activity").size(28.0).strong());
    ui.label(RichText::new("A closer look at how you spend your time.").color(theme::MUTED));
    ui.add_space(22.0);

    let active: i64 = stats.iter().map(|app| app.active_seconds).sum();
    let sessions: i64 = stats.iter().map(|app| app.session_count).sum();
    egui::Frame::new()
        .fill(theme::PANEL)
        .stroke(egui::Stroke::new(1.0, theme::LINE_SOFT))
        .corner_radius(6)
        .inner_margin(18)
        .show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                metric(
                    ui,
                    "Active time",
                    &format::duration(active),
                    "Foreground time, excluding idle",
                );
                ui.add_space(48.0);
                metric(
                    ui,
                    "Tracked apps",
                    &stats.len().to_string(),
                    "Apps with recorded activity",
                );
                ui.add_space(48.0);
                metric(
                    ui,
                    "Sessions",
                    &sessions.to_string(),
                    "Foreground visits across all apps",
                );
            });
        });
    ui.add_space(22.0);
    ui.horizontal_wrapped(|ui| {
        ui.vertical(|ui| {
            ui.label(RichText::new("Your apps").size(19.0).strong());
            ui.label(RichText::new("All-time usage ? sorted by active time").color(theme::MUTED));
        });
        ui.add_space(24.0);
        ui.add(
            egui::TextEdit::singleline(search)
                .hint_text("Search apps")
                .desired_width(200.0),
        );
    });
    ui.add_space(12.0);
    if stats.is_empty() {
        empty(
            ui,
            "No activity recorded yet",
            "Open and use an app, then check back here.",
        );
        return;
    }
    let query = search.trim().to_lowercase();
    let filtered: Vec<_> = stats
        .iter()
        .filter(|app| app.app.as_str().to_lowercase().contains(&query))
        .collect();
    if filtered.is_empty() {
        empty(ui, "No matching apps", "Try a different search term.");
        return;
    }
    egui::ScrollArea::both()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            egui::Grid::new("app_stats")
                .striped(true)
                .min_col_width(90.0)
                .spacing([24.0, 12.0])
                .show(ui, |ui| {
                    for title in [
                        "App",
                        "Active",
                        "Running",
                        "Sessions",
                        "Longest",
                        "Last used",
                    ] {
                        ui.label(RichText::new(title).color(theme::MUTED).small());
                    }
                    ui.end_row();
                    for app in filtered {
                        ui.label(RichText::new(app.app.as_str()).strong().color(theme::TEXT));
                        ui.label(
                            RichText::new(format::duration(app.active_seconds))
                                .color(theme::ACCENT),
                        );
                        ui.label(format::duration(app.running_seconds));
                        ui.label(app.session_count.to_string());
                        ui.label(format::duration(app.longest_session));
                        ui.label(format::local_time(app.last_used));
                        ui.end_row();
                    }
                });
        });
}

fn metric(ui: &mut egui::Ui, label: &str, value: &str, detail: &str) {
    ui.vertical(|ui| {
        ui.label(RichText::new(label).color(theme::MUTED));
        ui.label(RichText::new(value).size(25.0).strong());
        ui.label(RichText::new(detail).small().color(theme::MUTED));
    });
}

pub(super) fn empty(ui: &mut egui::Ui, title: &str, detail: &str) {
    egui::Frame::new()
        .fill(theme::PANEL)
        .stroke(egui::Stroke::new(1.0, theme::LINE_SOFT))
        .corner_radius(6)
        .inner_margin(20)
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.label(RichText::new(title).strong());
            ui.label(RichText::new(detail).color(theme::MUTED));
        });
}
