use chrono::TimeZone;
use eframe::egui::{self, RichText};

use super::{format, theme};
use crate::{
    domain::{AppName, AppStats, Session},
    units::{Seconds, Timestamp},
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
    pub(super) fn since(self, now: Timestamp) -> Option<Timestamp> {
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

/// One row of the per-app table, for all time or for a period.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Row {
    app: AppName,
    active: Seconds,
    running: Seconds,
    sessions: i64,
    longest: Seconds,
    /// None when the app only ran in the background during the period.
    last_used: Option<Timestamp>,
}

impl Row {
    fn new(app: &AppName) -> Self {
        Self {
            app: app.clone(),
            active: 0,
            running: 0,
            sessions: 0,
            longest: 0,
            last_used: None,
        }
    }
}

impl From<&AppStats> for Row {
    fn from(stats: &AppStats) -> Self {
        Self {
            app: stats.app.clone(),
            active: stats.active_seconds,
            running: stats.running_seconds,
            sessions: stats.session_count,
            longest: stats.longest_session,
            last_used: Some(stats.last_used),
        }
    }
}

/// Per-app rows for `start..end`, busiest first, and whether any active time is an estimate.
///
/// `running` arrives already clipped to the period and is exact. A session stores only its
/// total active time, not when idle periods occurred, so a session crossing a boundary gets
/// active time in proportion to its overlap; sessions fully inside the period are exact.
fn period_rows(
    sessions: &[Session],
    running: &[(AppName, Seconds)],
    start: Timestamp,
    end: Timestamp,
) -> (Vec<Row>, bool) {
    let mut rows = std::collections::HashMap::<AppName, Row>::new();
    let mut estimated = false;
    for session in sessions {
        let overlap = session.end.min(end) - session.start.max(start);
        if overlap <= 0 {
            continue;
        }
        let duration = session.end - session.start;
        let active = session.active_seconds.clamp(0, duration);
        let row = rows
            .entry(session.app.clone())
            .or_insert_with(|| Row::new(&session.app));
        row.sessions += 1;
        row.longest = row.longest.max(overlap);
        row.last_used = row.last_used.max(Some(session.end.min(end)));
        if overlap < duration {
            estimated |= active > 0;
            row.active += (active as i128 * overlap as i128 / duration as i128) as i64;
        } else {
            row.active += active;
        }
    }
    for (app, seconds) in running.iter().filter(|(_, seconds)| *seconds > 0) {
        rows.entry(app.clone())
            .or_insert_with(|| Row::new(app))
            .running = *seconds;
    }
    let mut rows: Vec<_> = rows.into_values().collect();
    rows.sort_by(|a, b| {
        (b.active, b.running)
            .cmp(&(a.active, a.running))
            .then_with(|| a.app.as_str().cmp(b.app.as_str()))
    });
    (rows, estimated)
}

pub fn show(
    ui: &mut egui::Ui,
    stats: &[AppStats],
    sessions: &[Session],
    running: &[(AppName, Seconds)],
    search: &mut String,
    now: Timestamp,
    period: &mut Period,
) {
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            show_content(ui, stats, sessions, running, search, now, period);
        });
}

fn show_content(
    ui: &mut egui::Ui,
    stats: &[AppStats],
    sessions: &[Session],
    running: &[(AppName, Seconds)],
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
    let (rows, estimated) = match period.since(now) {
        None => (stats.iter().map(Row::from).collect(), false),
        Some(start) => period_rows(sessions, running, start, now),
    };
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
            ui.label(
                RichText::new(format!("{} usage, sorted by active time", period.label()))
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
            egui::TextEdit::singleline(search)
                .hint_text("Search apps")
                .desired_width(200.0),
        );
    });
    ui.add_space(12.0);
    if rows.is_empty() {
        let (title, detail) = if *period == Period::AllTime {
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
    let query = search.trim().to_lowercase();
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::AppName;

    fn session(app: &str, start: Timestamp, end: Timestamp, active: Seconds) -> Session {
        Session {
            app: AppName::new(app),
            start,
            end,
            active_seconds: active,
        }
    }

    #[test]
    fn session_crossing_the_start_is_clipped_and_marked_estimated() {
        let (rows, estimated) = period_rows(&[session("app", 100, 200, 80)], &[], 150, 250);
        assert!(estimated);
        assert_eq!(
            (rows[0].active, rows[0].longest, rows[0].last_used),
            (40, 50, Some(200))
        );
        // A session still open at the end of the period is clipped there too.
        let (rows, _) = period_rows(&[session("app", 100, 200, 80)], &[], 0, 150);
        assert_eq!(
            (rows[0].active, rows[0].longest, rows[0].last_used),
            (40, 50, Some(150))
        );
    }

    #[test]
    fn sessions_inside_the_period_are_exact_and_outside_ones_dropped() {
        let sessions = [
            session("a", 100, 200, 80),
            session("a", 300, 350, 10),
            session("old", 0, 100, 50), // ends exactly at the period start
            session("new", 400, 500, 50), // starts after the period end
        ];
        let (rows, estimated) = period_rows(&sessions, &[], 100, 400);
        assert!(!estimated);
        assert_eq!(rows.len(), 1);
        assert_eq!(
            (rows[0].active, rows[0].sessions, rows[0].longest),
            (90, 2, 100)
        );
    }

    #[test]
    fn running_time_is_kept_and_background_only_apps_get_a_row() {
        let running = [
            (AppName::new("a"), 70),
            (AppName::new("tray"), 300),
            (AppName::new("zero"), 0),
        ];
        let (rows, estimated) = period_rows(&[session("a", 100, 200, 80)], &running, 100, 400);
        assert!(!estimated);
        let names: Vec<_> = rows.iter().map(|row| row.app.as_str()).collect();
        assert_eq!(names, ["a", "tray"]);
        assert_eq!((rows[0].active, rows[0].running), (80, 70));
        assert_eq!(
            (rows[1].active, rows[1].running, rows[1].last_used),
            (0, 300, None)
        );
    }

    #[test]
    fn fully_idle_boundary_session_is_not_an_estimate() {
        let (rows, estimated) = period_rows(&[session("a", 0, 200, 0)], &[], 100, 300);
        assert!(!estimated);
        assert_eq!((rows[0].active, rows[0].sessions), (0, 1));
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
