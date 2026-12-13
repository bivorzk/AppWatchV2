use chrono::TimeZone;
use eframe::egui::{self, RichText};

use super::{format, theme};
use crate::{
    domain::{AppStats, Session},
    units::Timestamp,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Period {
    AllTime,
    Today,
    Week,
}

impl Period {
    fn label(self) -> &'static str {
        match self {
            Self::AllTime => "All time",
            Self::Today => "Today",
            Self::Week => "Last 7 days",
        }
    }
    fn since(self, now: Timestamp) -> Option<Timestamp> {
        match self {
            Self::AllTime => None,
            Self::Today => chrono::DateTime::from_timestamp(now, 0)
                .and_then(|at| {
                    at.with_timezone(&chrono::Local)
                        .date_naive()
                        .and_hms_opt(0, 0, 0)
                })
                .and_then(|midnight| {
                    // Some time zones move their clocks forward at midnight.
                    (0..=180).find_map(|minutes| {
                        chrono::Local
                            .from_local_datetime(&(midnight + chrono::Duration::minutes(minutes)))
                            .earliest()
                    })
                })
                .map(|midnight| midnight.timestamp()),
            Self::Week => Some(now - 604_800),
        }
    }
}

/// A session stores only its total active time, not when idle periods occurred.
/// Estimate the share within the selected period in proportion to overlap.
fn active_in_period(session: &Session, start: Timestamp, end: Timestamp) -> i64 {
    let duration = session.end.saturating_sub(session.start);
    if duration <= 0 {
        return 0;
    }
    let overlap = session
        .end
        .min(end)
        .saturating_sub(session.start.max(start))
        .max(0);
    ((session.active_seconds.max(0) as i128 * overlap as i128) / duration as i128) as i64
}

pub fn show(
    ui: &mut egui::Ui,
    stats: &[AppStats],
    sessions: &[Session],
    search: &mut String,
    now: Timestamp,
    period: &mut Period,
) {
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            show_content(ui, stats, sessions, search, now, period);
        });
}

fn show_content(
    ui: &mut egui::Ui,
    stats: &[AppStats],
    sessions: &[Session],
    search: &mut String,
    now: Timestamp,
    period: &mut Period,
) {
    ui.label(RichText::new("App activity").size(28.0).strong());
    ui.label(RichText::new("A closer look at how you spend your time.").color(theme::MUTED));
    ui.add_space(22.0);
    ui.horizontal(|ui| {
        ui.label(RichText::new("View").color(theme::MUTED));
        for option in [Period::AllTime, Period::Today, Period::Week] {
            ui.selectable_value(period, option, option.label());
        }
    });
    let since = period.since(now);
    let period_sessions: Vec<_> = sessions
        .iter()
        .filter(|session| since.is_none_or(|start| session.end > start && session.start < now))
        .collect();
    let active = if since.is_none() {
        stats.iter().map(|app| app.active_seconds).sum()
    } else {
        period_sessions
            .iter()
            .map(|session| active_in_period(session, since.unwrap(), now))
            .sum()
    };
    let session_count = if since.is_none() {
        stats.iter().map(|app| app.session_count).sum()
    } else {
        period_sessions.len() as i64
    };
    let tracked_apps = if since.is_none() {
        stats.len()
    } else {
        period_sessions
            .iter()
            .map(|session| session.app.as_str())
            .collect::<std::collections::HashSet<_>>()
            .len()
    };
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
                    if since.is_some() {
                        "Estimated at period boundaries"
                    } else {
                        "Foreground time, excluding idle"
                    },
                );
                metric(
                    &mut columns[1],
                    "Tracked apps",
                    &tracked_apps.to_string(),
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
    let mut top: Vec<(&str, i64, String)> = if since.is_none() {
        stats
            .iter()
            .map(|app| {
                (
                    app.app.as_str(),
                    app.active_seconds,
                    format::duration(app.active_seconds),
                )
            })
            .collect()
    } else {
        let mut totals = std::collections::HashMap::<&str, i64>::new();
        for session in &period_sessions {
            *totals.entry(session.app.as_str()).or_default() +=
                active_in_period(session, since.unwrap(), now);
        }
        totals
            .into_iter()
            .map(|(name, value)| (name, value, format::duration(value)))
            .collect()
    };
    top.sort_by(|a, b| b.1.cmp(&a.1));
    top.truncate(5);
    top.retain(|row| row.1 > 0);
    if !top.is_empty() {
        ui.add_space(22.0);
        ui.label(RichText::new("Most active apps").size(19.0).strong());
        ui.label(
            RichText::new(format!(
                "{} active time, compared with your most used app.",
                period.label()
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
            ui.label(RichText::new("All-time usage, sorted by active time").color(theme::MUTED));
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::AppName;

    #[test]
    fn estimates_only_the_overlapping_part_of_a_session() {
        let session = Session {
            app: AppName::new("app"),
            start: 100,
            end: 200,
            active_seconds: 80,
        };
        assert_eq!(active_in_period(&session, 150, 250), 40);
        assert_eq!(active_in_period(&session, 0, 150), 40);
        assert_eq!(active_in_period(&session, 200, 300), 0);
        assert_eq!(active_in_period(&session, 0, 300), 80);
    }

    #[test]
    fn today_starts_at_local_midnight() {
        let now = chrono::Local::now();
        let start = Period::Today.since(now.timestamp()).unwrap();
        let local_start = chrono::DateTime::from_timestamp(start, 0)
            .unwrap()
            .with_timezone(&chrono::Local);
        assert_eq!(local_start.date_naive(), now.date_naive());
        assert_eq!(
            local_start.time(),
            chrono::NaiveTime::from_hms_opt(0, 0, 0).unwrap()
        );
    }
}
