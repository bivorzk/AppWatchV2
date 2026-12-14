use super::event_log;
use crate::{
    common::domain::{BootEvent, BootEventKind},
    common::error::Result,
    common::ports::BootEventSource,
    common::units::{Seconds, Timestamp},
};

const KERNEL_POWER: &str = "Microsoft-Windows-Kernel-Power";
const EVENT_LOG: &str = "EventLog";
/// shortcut: a start this soon after a clean shutdown counts as a restart (event 1074 only names
/// restart vs shutdown in localized text); a manual power-on within the window is misread.
const RESTART_MAX_DOWNTIME: Seconds = 120;

struct EventSpec {
    provider: &'static str,
    id: u32,
    kind: BootEventKind,
}

/// Event Log (not `LastBootUpTime`) is used because Fast Startup makes "Shut down" a partial hibernate.
const EVENT_SPECS: [EventSpec; 4] = [
    EventSpec {
        provider: EVENT_LOG,
        id: 6005,
        kind: BootEventKind::Start,
    },
    EventSpec {
        provider: EVENT_LOG,
        id: 6006,
        kind: BootEventKind::CleanShutdown,
    },
    EventSpec {
        provider: EVENT_LOG,
        id: 6008,
        kind: BootEventKind::Unexpected,
    },
    EventSpec {
        provider: KERNEL_POWER,
        id: 41,
        kind: BootEventKind::Unexpected,
    },
];

/// Reads boot and shutdown events from the System log through `wevtutil`.
pub struct EventLogBootEvents;

impl BootEventSource for EventLogBootEvents {
    fn events_since(&self, since: Timestamp) -> Result<Vec<BootEvent>> {
        let filters = EVENT_SPECS.map(|spec| (spec.provider, spec.id));
        let xml = event_log::query("System", &filters, since)?;
        Ok(mark_restarts(parse_events(&xml)))
    }
}

fn parse_events(xml: &str) -> Vec<BootEvent> {
    event_log::entries(xml)
        .into_iter()
        .filter_map(|entry| {
            let spec = EVENT_SPECS
                .iter()
                .find(|spec| spec.provider == entry.provider && spec.id == entry.id)?;
            Some(BootEvent {
                at: entry.at,
                kind: spec.kind,
            })
        })
        .collect()
}

/// Expects newest first: a `Start` directly after (older than) a `CleanShutdown` becomes a `Restart`.
fn mark_restarts(mut events: Vec<BootEvent>) -> Vec<BootEvent> {
    for newer in 0..events.len().saturating_sub(1) {
        let (start, before) = (events[newer], events[newer + 1]);
        if start.kind == BootEventKind::Start
            && before.kind == BootEventKind::CleanShutdown
            && start.at - before.at <= RESTART_MAX_DOWNTIME
        {
            events[newer].kind = BootEventKind::Restart;
        }
    }
    events
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "<Event xmlns='x'><System><Provider Name='EventLog'/>\
        <EventID Qualifiers='32768'>6005</EventID>\
        <TimeCreated SystemTime='2026-12-11T11:54:47.0213843Z'/></System></Event>\
        <Event xmlns='x'><System><Provider Name='Other'/><EventID>41</EventID>\
        <TimeCreated SystemTime='2026-12-11T10:00:00.0000000Z'/></System></Event>";

    #[test]
    fn parses_known_events_and_ignores_other_providers() {
        let events = parse_events(SAMPLE);
        assert_eq!(
            events,
            [BootEvent {
                at: 1_796_990_087,
                kind: BootEventKind::Start
            }]
        );
    }

    #[test]
    fn start_soon_after_clean_shutdown_is_a_restart() {
        let event = |at, kind| BootEvent { at, kind };
        let kinds = |events| -> Vec<_> { mark_restarts(events).iter().map(|e| e.kind).collect() };

        let quick = vec![
            event(1_050, BootEventKind::Start),
            event(1_000, BootEventKind::CleanShutdown),
        ];
        assert_eq!(
            kinds(quick),
            [BootEventKind::Restart, BootEventKind::CleanShutdown]
        );

        let late = vec![
            event(5_000, BootEventKind::Start),
            event(1_000, BootEventKind::CleanShutdown),
        ];
        assert_eq!(
            kinds(late),
            [BootEventKind::Start, BootEventKind::CleanShutdown]
        );
    }
}
