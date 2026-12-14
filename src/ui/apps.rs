use eframe::egui::{self, RichText};

use super::{format, theme};
use crate::{
    common::domain::{AppName, AppStats, Session},
    common::units::{Seconds, Timestamp},
};

use crate::presentation::apps::AppsViewModel;
pub(super) use crate::presentation::apps::Period;

pub fn show(
    ui: &mut egui::Ui,
    stats: &[AppStats],
    sessions: &[Session],
    running: &[(AppName, Seconds)],
    now: Timestamp,
    vm: &mut AppsViewModel,
) {
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            show_content(ui, stats, sessions, running, now, vm);
        });
}

fn show_content(
    ui: &mut egui::Ui,
    stats: &[AppStats],
    sessions: &[Session],
    running: &[(AppName, Seconds)],
    now: Timestamp,
    vm: &mut AppsViewModel,
) {
    ui.label(RichText::new("App activity").size(28.0).strong());
    ui.label(RichText::new("A closer look at how you spend your time.").color(theme::MUTED));
    ui.add_space(22.0);
    ui.horizontal(|ui| {
        ui.label(RichText::new("View").color(theme::MUTED));
        for option in [Period::AllTime, Period::Today, Period::Week] {
            ui.selectable_value(&mut vm.period, option, option.label());
        }
    });
    let (rows, estimated) = vm.rows(stats, sessions, running, now);
    let active: Seconds = rows.iter().map(|row| row.active).sum();
    let session_count: i64 = rows.iter().map(|row| row.sessions).sum();
    egui::Frame::new()
        .fill(theme::PANEL)
        .stroke(egui::Stroke::new(1.0, theme::LINE_SOFT))
        .corner_radius(6)
        .inner_margin(18)
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.columns(3, |columns| {
                metric(
                    &mut columns[0],
                    "Active time",
                    &format::duration(active),
                    if estimated {
                        "Estimated for sessions crossing the period start"
                    } else {
                        "Foreground time, excluding idle"
                    },
                );
                metric(
                    &mut columns[1],
                    "Tracked apps",
                    &rows.len().to_string(),
                    "Apps with recorded activity",
                );
                metric(
                    &mut columns[2],
                    "Sessions",
                    &session_count.to_string(),
                    "Foreground visits across all apps",
                );
            });
        });
    let top: Vec<_> = rows
        .iter()
        .filter(|row| row.active > 0)
        .take(5)
        .map(|row| (row.app.as_str(), row.active, format::duration(row.active)))
        .collect();
    if !top.is_empty() {
        ui.add_space(22.0);
        ui.label(RichText::new("Most active apps").size(19.0).strong());
        ui.label(
            RichText::new(format!(
                "{} active time, compared with your most used app.",
                vm.period.label()
            ))
            .color(theme::MUTED),
        );
        ui.add_space(8.0);
        bars(ui, &top);
    }
    ui.add_space(22.0);
    ui.horizontal_wrapped(|ui| {
        ui.vertical(|ui| {
            ui.label(RichText::new("Your apps").size(19.0).strong());
            ui.label(
                RichText::new(format!(
                    "{} usage, sorted by active time",
                    vm.period.label()
                ))
                .color(theme::MUTED),
            );
            if estimated {
                ui.label(
                    RichText::new(
                        "Running time is exact. Active time of a session that started before \
                         the period is estimated from the share of the session inside it.",
                    )
                    .small()
                    .color(theme::MUTED),
                );
            }
        });
        ui.add_space(24.0);
        ui.add(
            egui::TextEdit::singleline(&mut vm.search)
                .hint_text("Search apps")
                .desired_width(200.0),
        );
    });
    ui.add_space(12.0);
    if rows.is_empty() {
        let (title, detail) = if vm.period == Period::AllTime {
            (
                "No activity recorded yet",
                "Open and use an app, then check back here.",
            )
        } else {
            (
                "No activity in this period",
                "Pick a longer period or use an app, then check back here.",
            )
        };
        empty(ui, title, detail);
        return;
    }
    let query = vm.search.trim().to_lowercase();
    let filtered: Vec<_> = rows
        .iter()
        .filter(|row| row.app.as_str().to_lowercase().contains(&query))
        .collect();
    if filtered.is_empty() {
        empty(ui, "No matching apps", "Try a different search term.");
        return;
    }
    egui::ScrollArea::horizontal()
        .id_salt("app_stats_scroll")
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
                    for row in filtered {
                        ui.label(RichText::new(row.app.as_str()).strong().color(theme::TEXT));
                        ui.label(RichText::new(format::duration(row.active)).color(theme::ACCENT));
                        ui.label(format::duration(row.running));
                        ui.label(row.sessions.to_string());
                        ui.label(format::duration(row.longest));
                        ui.label(row.last_used.map_or("-".to_owned(), format::local_time));
                        ui.end_row();
                    }
                });
        });
}

pub(super) fn bars(ui: &mut egui::Ui, rows: &[(&str, i64, String)]) {
    let max = rows.iter().map(|row| row.1).max().unwrap_or(0);
    if max <= 0 {
        return;
    }
    for (name, value, display) in rows {
        ui.horizontal(|ui| {
            ui.add_sized([150.0, 20.0], egui::Label::new(*name).truncate())
                .on_hover_text(*name);
            let width = (ui.available_width() - 115.0).max(100.0);
            ui.add_sized(
                [width, 12.0],
                egui::ProgressBar::new((*value as f32 / max as f32).clamp(0.0, 1.0))
                    .fill(theme::ACCENT),
            );
            ui.label(RichText::new(display).color(theme::TEXT));
        });
    }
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
