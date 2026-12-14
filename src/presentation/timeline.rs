use std::collections::HashMap;

use crate::{
    common::config::MAX_TIMELINE_LANES,
    common::domain::{AppName, Session},
};

/// The apps shown as timeline lanes: most active time first, capped at `MAX_TIMELINE_LANES`.
pub(crate) fn busiest_apps(sessions: &[Session]) -> Vec<AppName> {
    let mut totals: HashMap<&AppName, i64> = HashMap::new();
    for session in sessions {
        *totals.entry(&session.app).or_default() += session.active_seconds;
    }
    let mut apps: Vec<_> = totals.into_iter().collect();
    apps.sort_by_key(|&(_, total)| std::cmp::Reverse(total));
    apps.into_iter()
        .take(MAX_TIMELINE_LANES)
        .map(|(app, _)| app.clone())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(app: &str, active_seconds: i64) -> Session {
        Session {
            app: AppName::new(app),
            start: 0,
            end: 0,
            active_seconds,
        }
    }

    #[test]
    fn lanes_are_ordered_by_total_active_time() {
        let sessions = [session("a", 5), session("b", 20), session("a", 30)];
        assert_eq!(
            busiest_apps(&sessions),
            [AppName::new("a"), AppName::new("b")]
        );
        assert!(busiest_apps(&[]).is_empty());
    }
}
