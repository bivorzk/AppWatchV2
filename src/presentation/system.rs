use std::collections::HashMap;

use crate::{
    common::domain::{AppCrash, BootEvent},
    activity::health::{self, SystemHealth},
    common::units::Timestamp,
};

/// What the note under the System summary says.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum HealthNote {
    LastUnexpectedShutdown(Timestamp),
    NoEvents,
    NoUnexpectedShutdowns,
}

pub(crate) struct SystemSummary {
    pub(crate) health: SystemHealth,
    pub(crate) app_crash_events: usize,
    pub(crate) note: HealthNote,
}

pub(crate) fn summary(events: &[BootEvent], crashes: &[AppCrash], now: Timestamp) -> SystemSummary {
    let health = health::summarize(events, now);
    let note = match health.last_crash {
        Some(at) => HealthNote::LastUnexpectedShutdown(at),
        None if events.is_empty() => HealthNote::NoEvents,
        None => HealthNote::NoUnexpectedShutdowns,
    };
    SystemSummary {
        health,
        app_crash_events: crashes.len(),
        note,
    }
}

/// Crash events per application, most reported first, ties by name.
pub(crate) fn crash_counts(crashes: &[AppCrash]) -> Vec<(String, usize)> {
    let mut counts = HashMap::new();
    for crash in crashes {
        *counts.entry(crash.app.as_str()).or_insert(0) += 1;
    }
    let mut counts: Vec<_> = counts
        .into_iter()
        .map(|(app, count)| (app.to_owned(), count))
        .collect();
    counts.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    counts
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::common::domain::{AppName, BootEventKind};

    #[test]
    fn crash_chart_counts_and_sorts_application_events() {
        let crashes = ["browser", "editor", "browser", "app"].map(|name| AppCrash {
            at: 0,
            app: AppName::new(name),
        });
        assert_eq!(
            crash_counts(&crashes),
            [
                ("browser".into(), 2),
                ("app".into(), 1),
                ("editor".into(), 1)
            ]
        );
        assert!(crash_counts(&[]).is_empty());
    }

    #[test]
    fn note_distinguishes_no_data_from_a_clean_history() {
        assert_eq!(summary(&[], &[], 100).note, HealthNote::NoEvents);
        let start = [BootEvent {
            at: 50,
            kind: BootEventKind::Start,
        }];
        assert_eq!(
            summary(&start, &[], 100).note,
            HealthNote::NoUnexpectedShutdowns
        );
    }
}
