use std::path::Path;

use super::event_log::{self, between};
use crate::{
    common::domain::{AppCrash, AppName},
    common::error::Result,
    common::ports::AppCrashSource,
    common::units::Timestamp,
};

const PROVIDER: &str = "Application Error";
const CRASH_EVENT_ID: u32 = 1000;

/// Reads application crashes (event 1000) from the Application log.
pub struct EventLogAppCrashes;

impl AppCrashSource for EventLogAppCrashes {
    fn crashes_since(&self, since: Timestamp) -> Result<Vec<AppCrash>> {
        let xml = event_log::query("Application", &[(PROVIDER, CRASH_EVENT_ID)], since)?;
        Ok(parse_crashes(&xml))
    }
}

fn parse_crashes(xml: &str) -> Vec<AppCrash> {
    event_log::entries(xml)
        .into_iter()
        .filter(|entry| entry.provider == PROVIDER && entry.id == CRASH_EVENT_ID)
        .filter_map(|entry| {
            // The named field is not localized; the executable name matches the tracked app names.
            let file = between(entry.xml, "<Data Name='AppName'>", "</Data>")?;
            let app = Path::new(file).file_stem()?.to_string_lossy();
            Some(AppCrash {
                at: entry.at,
                app: AppName::new(app),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_the_crashed_app_without_extension() {
        let xml = "<Event xmlns='x'><System><Provider Name='Application Error'/><EventID>1000</EventID>\
            <TimeCreated SystemTime='2026-12-10T17:13:43.9615151Z'/></System>\
            <EventData><Data Name='AppName'>Gragas Horror Game.exe</Data><Data Name='AppVersion'>1</Data></EventData></Event>";
        let crashes = parse_crashes(xml);
        assert_eq!(
            crashes,
            [AppCrash {
                at: 1_796_922_823,
                app: AppName::new("Gragas Horror Game")
            }]
        );
    }
}
