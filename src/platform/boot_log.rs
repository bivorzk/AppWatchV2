use std::{os::windows::process::CommandExt, process::Command};

use chrono::DateTime;

use crate::{
    clock::SystemClock,
    domain::{BootEvent, BootEventKind},
    error::Result,
    ports::{BootEventSource, Clock},
    units::{MILLIS_PER_SECOND, Seconds, Timestamp},
};

/// Keeps `wevtutil` from flashing a console window.
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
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
    EventSpec { provider: EVENT_LOG, id: 6005, kind: BootEventKind::Start },
    EventSpec { provider: EVENT_LOG, id: 6006, kind: BootEventKind::CleanShutdown },
    EventSpec { provider: EVENT_LOG, id: 6008, kind: BootEventKind::Unexpected },
    EventSpec { provider: KERNEL_POWER, id: 41, kind: BootEventKind::Unexpected },
];

/// Reads boot and shutdown events from the System log through `wevtutil`.
pub struct EventLogBootEvents;

impl BootEventSource for EventLogBootEvents {
    fn events_since(&self, since: Timestamp) -> Result<Vec<BootEvent>> {
        let age_millis = (SystemClock.now() - since).max(0) * MILLIS_PER_SECOND;
        let output = Command::new("wevtutil")
            .args(["qe", "System", &format!("/q:{}", build_query(age_millis)), "/rd:true", "/f:xml"])
            .creation_flags(CREATE_NO_WINDOW)
            .output()?;
        Ok(mark_restarts(parse_events(&String::from_utf8_lossy(&output.stdout))))
    }
}

fn build_query(age_millis: i64) -> String {
    let sources = EVENT_SPECS
        .iter()
        .map(|spec| format!("(Provider[@Name='{}'] and EventID={})", spec.provider, spec.id))
        .collect::<Vec<_>>()
        .join(" or ");
    format!("*[System[({sources}) and TimeCreated[timediff(@SystemTime) <= {age_millis}]]]")
}

fn parse_events(xml: &str) -> Vec<BootEvent> {
    xml.split("<Event ").skip(1).filter_map(parse_event).collect()
}

fn parse_event(event: &str) -> Option<BootEvent> {
    let provider = between(event, "Provider Name='", "'")?;
    let id: u32 = between(event.split_once("<EventID")?.1.split_once('>')?.1, "", "<")?.trim().parse().ok()?;
    let time = between(event, "SystemTime='", "'")?;
    let spec = EVENT_SPECS.iter().find(|spec| spec.provider == provider && spec.id == id)?;
    Some(BootEvent { at: DateTime::parse_from_rfc3339(time).ok()?.timestamp(), kind: spec.kind })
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

fn between<'a>(text: &'a str, start: &str, end: &str) -> Option<&'a str> {
    let rest = text.split_once(start)?.1;
    Some(rest.split_once(end)?.0)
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
        assert_eq!(events, [BootEvent { at: 1_796_990_087, kind: BootEventKind::Start }]);
    }

    #[test]
    fn start_soon_after_clean_shutdown_is_a_restart() {
        let event = |at, kind| BootEvent { at, kind };
        let kinds = |events| -> Vec<_> { mark_restarts(events).iter().map(|e| e.kind).collect() };

        let quick = vec![event(1_050, BootEventKind::Start), event(1_000, BootEventKind::CleanShutdown)];
        assert_eq!(kinds(quick), [BootEventKind::Restart, BootEventKind::CleanShutdown]);

        let late = vec![event(5_000, BootEventKind::Start), event(1_000, BootEventKind::CleanShutdown)];
        assert_eq!(kinds(late), [BootEventKind::Start, BootEventKind::CleanShutdown]);
    }
}
