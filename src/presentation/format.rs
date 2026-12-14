use chrono::{DateTime, Local};

use crate::{
    traffic::network::Bytes,
    common::units::{SECONDS_PER_HOUR, SECONDS_PER_MINUTE, Seconds, Timestamp},
};

pub fn duration(seconds: Seconds) -> String {
    let hours = seconds / SECONDS_PER_HOUR;
    let minutes = seconds % SECONDS_PER_HOUR / SECONDS_PER_MINUTE;
    match (hours, minutes) {
        (0, 0) => format!("{seconds}s"),
        (0, _) => format!("{minutes}m"),
        _ => format!("{hours}h {minutes:02}m"),
    }
}

const BYTE_UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
const BYTE_UNIT_STEP: f64 = 1024.0;

pub fn bytes(count: Bytes) -> String {
    let mut value = count as f64;
    let mut unit = 0;
    while value >= BYTE_UNIT_STEP && unit < BYTE_UNITS.len() - 1 {
        value /= BYTE_UNIT_STEP;
        unit += 1;
    }
    if unit == 0 {
        format!("{count} B")
    } else {
        format!("{value:.1} {}", BYTE_UNITS[unit])
    }
}

pub fn local_time(timestamp: Timestamp) -> String {
    DateTime::from_timestamp(timestamp, 0)
        .map(|utc| {
            utc.with_timezone(&Local)
                .format("%Y-%m-%d %H:%M")
                .to_string()
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_durations_at_each_scale() {
        assert_eq!(duration(42), "42s");
        assert_eq!(duration(5 * SECONDS_PER_MINUTE + 3), "5m");
        assert_eq!(
            duration(2 * SECONDS_PER_HOUR + 5 * SECONDS_PER_MINUTE),
            "2h 05m"
        );
    }

    #[test]
    fn formats_byte_counts() {
        assert_eq!(bytes(512), "512 B");
        assert_eq!(bytes(1536), "1.5 KiB");
    }
}
