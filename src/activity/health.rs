use crate::{
    common::domain::{BootEvent, BootEventKind},
    common::units::{Seconds, Timestamp},
};

/// An unclean shutdown logs both event 6008 and Kernel-Power 41; events this close are one crash.
const SAME_CRASH_WINDOW: Seconds = 300;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SystemHealth {
    /// Time since the latest start; `None` when the PC has been up longer than the history.
    pub uptime: Option<Seconds>,
    pub boots: usize,
    pub crashes: usize,
    /// shortcut: Windows logs an unclean shutdown at the next boot, so this is when the PC came
    /// back, not when it died.
    pub last_crash: Option<Timestamp>,
}

pub fn summarize(events: &[BootEvent], now: Timestamp) -> SystemHealth {
    let starts = || {
        events
            .iter()
            .filter(|e| matches!(e.kind, BootEventKind::Start | BootEventKind::Restart))
    };

    let mut crash_times: Vec<_> = events
        .iter()
        .filter(|e| e.kind == BootEventKind::Unexpected)
        .map(|e| e.at)
        .collect();
    crash_times.sort_unstable();
    let mut crashes: Vec<Timestamp> = Vec::new();
    for at in crash_times {
        match crashes.last_mut() {
            Some(last) if at - *last <= SAME_CRASH_WINDOW => *last = at,
            _ => crashes.push(at),
        }
    }

    SystemHealth {
        uptime: starts().map(|e| e.at).max().map(|at| (now - at).max(0)),
        boots: starts().count(),
        crashes: crashes.len(),
        last_crash: crashes.last().copied(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(at: Timestamp, kind: BootEventKind) -> BootEvent {
        BootEvent { at, kind }
    }

    #[test]
    fn counts_one_crash_for_the_event_pair_and_measures_uptime() {
        let events = [
            event(10_000, BootEventKind::Start),
            event(9_990, BootEventKind::Unexpected), // Kernel-Power 41
            event(9_980, BootEventKind::Unexpected), // 6008
            event(5_000, BootEventKind::CleanShutdown),
            event(1_000, BootEventKind::Start),
        ];
        let health = summarize(&events, 12_000);
        assert_eq!(
            (
                health.uptime,
                health.boots,
                health.crashes,
                health.last_crash
            ),
            (Some(2_000), 2, 1, Some(9_990))
        );
    }

    #[test]
    fn no_events_means_unknown_uptime_and_no_crashes() {
        assert_eq!(summarize(&[], 100), SystemHealth::default());
    }
}
