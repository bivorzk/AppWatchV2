use crate::{
    common::domain::{AppName, AppStats, Session},
    common::units::{Seconds, Timestamp},
};
use chrono::TimeZone;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Period {
    AllTime,
    Today,
    Week,
}

/// State and calculations for the Apps screen; independent of the UI toolkit.
pub(crate) struct AppsViewModel {
    pub(crate) search: String,
    pub(crate) period: Period,
}

impl Default for AppsViewModel {
    fn default() -> Self {
        Self {
            search: String::new(),
            period: Period::AllTime,
        }
    }
}

impl AppsViewModel {
    pub(crate) fn rows(
        &self,
        stats: &[AppStats],
        sessions: &[Session],
        running: &[(AppName, Seconds)],
        now: Timestamp,
    ) -> (Vec<Row>, bool) {
        match self.period.since(now) {
            None => (stats.iter().map(Row::from).collect(), false),
            Some(start) => period_rows(sessions, running, start, now),
        }
    }
}

impl Period {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::AllTime => "All time",
            Self::Today => "Today",
            Self::Week => "Last 7 days",
        }
    }
    pub(crate) fn since(self, now: Timestamp) -> Option<Timestamp> {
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
pub(crate) struct Row {
    pub(crate) app: AppName,
    pub(crate) active: Seconds,
    pub(crate) running: Seconds,
    pub(crate) sessions: i64,
    pub(crate) longest: Seconds,
    /// None when the app only ran in the background during the period.
    pub(crate) last_used: Option<Timestamp>,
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
pub(crate) fn period_rows(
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::common::domain::AppName;

    fn session(app: &str, start: Timestamp, end: Timestamp, active: Seconds) -> Session {
        Session {
            app: AppName::new(app),
            start,
            end,
            active_seconds: active,
        }
    }

    #[test]
    fn view_model_uses_the_selected_period() {
        let vm = AppsViewModel {
            period: Period::Week,
            ..Default::default()
        };
        let now = 1_000_000;
        let sessions = [
            session("old", 1, 100, 50),
            session("recent", now - 20, now - 10, 10),
        ];
        let (rows, estimated) = vm.rows(&[], &sessions, &[], now);
        assert!(!estimated);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].app.as_str(), "recent");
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
