use std::collections::{HashMap, HashSet};

use crate::{
    common::config::SUSPEND_GAP,
    common::domain::{AppName, Sample, SessionId},
    common::error::Result,
    common::ports::{RunRepository, SessionRepository},
    common::units::{Seconds, Timestamp},
};

/// Records `at` as the latest tick and returns the time since the previous one,
/// or `None` on the first tick or after a suspend-sized gap or clock jump.
fn gap_since(last_tick: &mut Option<Timestamp>, at: Timestamp) -> Option<Seconds> {
    let gap = last_tick.replace(at).map(|previous| at - previous)?;
    (0..=SUSPEND_GAP).contains(&gap).then_some(gap)
}

struct OpenSession {
    id: SessionId,
    app: AppName,
    active_seconds: Seconds,
}

/// Turns a stream of samples into persisted sessions.
///
/// The session's end is rewritten on every tick, so a crash loses at most one tick.
#[derive(Default)]
pub struct Tracker {
    current: Option<OpenSession>,
    last_tick: Option<Timestamp>,
}

impl Tracker {
    pub fn tick(&mut self, sample: &Sample, repository: &mut dyn SessionRepository) -> Result<()> {
        let gap = gap_since(&mut self.last_tick, sample.at);
        if gap.is_none() {
            self.current = None;
        }

        let Some(app) = &sample.app else {
            self.current = None;
            return Ok(());
        };

        match &mut self.current {
            Some(session) if session.app == *app => {
                if !sample.idle {
                    session.active_seconds += gap.unwrap_or_default();
                }
            }
            _ => {
                let id = repository.open_session(app, sample.at)?;
                self.current = Some(OpenSession {
                    id,
                    app: app.clone(),
                    active_seconds: 0,
                });
            }
        }

        match &self.current {
            Some(session) => {
                repository.update_session(session.id, sample.at, session.active_seconds)
            }
            None => Ok(()),
        }
    }
}

/// Records how long each app keeps a window open, regardless of focus.
#[derive(Default)]
pub struct RunTracker {
    open: HashMap<AppName, SessionId>,
    last_tick: Option<Timestamp>,
}

impl RunTracker {
    pub fn tick(
        &mut self,
        at: Timestamp,
        running: &HashSet<AppName>,
        repository: &mut dyn RunRepository,
    ) -> Result<()> {
        if gap_since(&mut self.last_tick, at).is_none() {
            self.open.clear();
        }
        self.open.retain(|app, _| running.contains(app));
        for app in running {
            if !self.open.contains_key(app) {
                self.open.insert(app.clone(), repository.open_run(app, at)?);
            }
        }
        self.open
            .values()
            .try_for_each(|&id| repository.update_run(id, at))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct FakeRepository {
        /// (app, start, end, active_seconds)
        rows: Vec<(String, Timestamp, Timestamp, Seconds)>,
    }

    impl SessionRepository for FakeRepository {
        fn open_session(&mut self, app: &AppName, start: Timestamp) -> Result<SessionId> {
            self.rows.push((app.to_string(), start, start, 0));
            Ok(self.rows.len() as SessionId - 1)
        }

        fn update_session(&mut self, id: SessionId, end: Timestamp, active: Seconds) -> Result<()> {
            let row = &mut self.rows[id as usize];
            (row.2, row.3) = (end, active);
            Ok(())
        }
    }

    fn sample(at: Timestamp, app: Option<&str>, idle: bool) -> Sample {
        Sample {
            at,
            app: app.map(AppName::new),
            idle,
        }
    }

    fn run(samples: &[Sample]) -> Vec<(String, Timestamp, Timestamp, Seconds)> {
        let (mut tracker, mut repository) = (Tracker::default(), FakeRepository::default());
        for sample in samples {
            tracker.tick(sample, &mut repository).unwrap();
        }
        repository.rows
    }

    #[test]
    fn accumulates_active_time_in_one_session() {
        let rows = run(&[
            sample(0, Some("a"), false),
            sample(1, Some("a"), false),
            sample(2, Some("a"), false),
        ]);
        assert_eq!(rows, [("a".into(), 0, 2, 2)]);
    }

    #[test]
    fn switching_apps_starts_a_new_session() {
        let rows = run(&[
            sample(0, Some("a"), false),
            sample(1, Some("a"), false),
            sample(2, Some("b"), false),
        ]);
        assert_eq!(rows, [("a".into(), 0, 1, 1), ("b".into(), 2, 2, 0)]);
    }

    #[test]
    fn idle_time_is_not_active() {
        let rows = run(&[
            sample(0, Some("a"), false),
            sample(1, Some("a"), true),
            sample(2, Some("a"), false),
        ]);
        assert_eq!(rows, [("a".into(), 0, 2, 1)]);
    }

    #[test]
    fn suspend_gap_closes_the_session() {
        let resume = 1 + SUSPEND_GAP + 1; // one tick after the last sample at t=1
        let rows = run(&[
            sample(0, Some("a"), false),
            sample(1, Some("a"), false),
            sample(resume, Some("a"), false),
        ]);
        assert_eq!(
            rows,
            [("a".into(), 0, 1, 1), ("a".into(), resume, resume, 0)]
        );
    }

    #[test]
    fn no_foreground_window_closes_the_session() {
        let rows = run(&[
            sample(0, Some("a"), false),
            sample(1, None, false),
            sample(2, Some("a"), false),
        ]);
        assert_eq!(rows, [("a".into(), 0, 0, 0), ("a".into(), 2, 2, 0)]);
    }

    #[derive(Default)]
    struct FakeRuns {
        /// (app, start, end)
        rows: Vec<(String, Timestamp, Timestamp)>,
    }

    impl RunRepository for FakeRuns {
        fn open_run(&mut self, app: &AppName, start: Timestamp) -> Result<SessionId> {
            self.rows.push((app.to_string(), start, start));
            Ok(self.rows.len() as SessionId - 1)
        }

        fn update_run(&mut self, id: SessionId, end: Timestamp) -> Result<()> {
            self.rows[id as usize].2 = end;
            Ok(())
        }
    }

    #[test]
    fn run_lasts_while_the_app_stays_open() {
        let (mut tracker, mut runs) = (RunTracker::default(), FakeRuns::default());
        let open: HashSet<_> = [AppName::new("a")].into();
        for (at, running) in [(0, &open), (1, &open), (2, &HashSet::new()), (3, &open)] {
            tracker.tick(at, running, &mut runs).unwrap();
        }
        assert_eq!(runs.rows, [("a".into(), 0, 1), ("a".into(), 3, 3)]);
    }
}
