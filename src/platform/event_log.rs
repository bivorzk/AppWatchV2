//! Shared `wevtutil` access for the boot-history and app-crash readers.
use std::{os::windows::process::CommandExt, process::Command};

use chrono::DateTime;

use crate::{
    common::clock::SystemClock,
    common::error::Result,
    common::ports::Clock,
    common::units::{MILLIS_PER_SECOND, Timestamp},
};

/// Keeps `wevtutil` from flashing a console window.
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// One event with the fields every reader needs; `xml` is the raw event for extra fields.
pub struct Entry<'a> {
    pub provider: &'a str,
    pub id: u32,
    pub at: Timestamp,
    pub xml: &'a str,
}

/// Events of `channel` matching any (provider, event id) pair, newer than `since`, newest first.
pub fn query(channel: &str, filters: &[(&str, u32)], since: Timestamp) -> Result<String> {
    let age_millis = (SystemClock.now() - since).max(0) * MILLIS_PER_SECOND;
    let output = Command::new("wevtutil")
        .args([
            "qe",
            channel,
            &format!("/q:{}", build_filter(filters, age_millis)),
            "/rd:true",
            "/f:xml",
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .output()?;
    if !output.status.success() {
        let detail = String::from_utf8_lossy(&output.stderr);
        return Err(std::io::Error::other(format!(
            "wevtutil could not read {channel} ({}): {}",
            output.status,
            detail.trim()
        ))
        .into());
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

fn build_filter(filters: &[(&str, u32)], age_millis: i64) -> String {
    let sources = filters
        .iter()
        .map(|(provider, id)| format!("(Provider[@Name='{provider}'] and EventID={id})"))
        .collect::<Vec<_>>()
        .join(" or ");
    format!("*[System[({sources}) and TimeCreated[timediff(@SystemTime) <= {age_millis}]]]")
}

pub fn entries(xml: &str) -> Vec<Entry<'_>> {
    xml.split("<Event ")
        .skip(1)
        .filter_map(parse_entry)
        .collect()
}

fn parse_entry(xml: &str) -> Option<Entry<'_>> {
    let provider = between(xml, "Provider Name='", "'")?;
    let id = between(xml.split_once("<EventID")?.1.split_once('>')?.1, "", "<")?
        .trim()
        .parse()
        .ok()?;
    let time = between(xml, "SystemTime='", "'")?;
    Some(Entry {
        provider,
        id,
        at: DateTime::parse_from_rfc3339(time).ok()?.timestamp(),
        xml,
    })
}

pub fn between<'a>(text: &'a str, start: &str, end: &str) -> Option<&'a str> {
    let rest = text.split_once(start)?.1;
    Some(rest.split_once(end)?.0)
}

#[cfg(test)]
mod tests {
    #[test]
    fn reports_an_invalid_event_log_channel() {
        assert!(super::query("AppWatch-nonexistent-channel", &[("AppWatch", 1)], 0).is_err());
    }
}
