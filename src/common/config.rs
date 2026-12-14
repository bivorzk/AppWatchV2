use std::{path::PathBuf, time::Duration};

use crate::common::units::{SECONDS_PER_DAY, SECONDS_PER_MINUTE, Seconds};

pub const APP_TITLE: &str = "AppWatch v2";
const DATA_DIR_NAME: &str = "AppWatch";
const DATABASE_FILE_NAME: &str = "appwatch.db";

pub const WINDOW_SIZE: [f32; 2] = [1100.0, 720.0];

/// How often the foreground window and input state are sampled.
pub const POLL_INTERVAL: Duration = Duration::from_secs(1);
/// No input for this long counts as away from keyboard.
pub const IDLE_THRESHOLD: Duration = Duration::from_secs(300);
/// A gap between samples longer than this means the PC slept or the app was frozen,
/// so the running session is closed instead of crediting the missing time.
pub const SUSPEND_GAP: Seconds = 30;

pub const UI_REFRESH: Duration = Duration::from_secs(1);
/// Reading the Event Log spawns a process, so it is refreshed far less often.
pub const BOOT_EVENTS_REFRESH: Duration = Duration::from_secs(60);

/// A flow with no packets for this long is considered closed.
pub const CONNECTION_INACTIVITY: Seconds = 30;
/// Socket-table lookups per flow before its traffic is filed under "unknown".
pub const MAX_OWNER_LOOKUPS: u32 = 3;
/// How long the traffic worker waits for a packet before doing housekeeping.
pub const TRAFFIC_WAIT: Duration = Duration::from_millis(250);
pub const TRAFFIC_HISTORY_REFRESH: Duration = Duration::from_secs(10);
pub const TRAFFIC_FLUSH_INTERVAL: Seconds = 10;
/// Traffic history is stored in buckets of this length.
pub const TRAFFIC_BUCKET: Seconds = SECONDS_PER_MINUTE;
pub const MAX_LISTED_CONNECTIONS: usize = 200;
/// Connection records kept in memory while storage is failing; the oldest are dropped first.
pub const MAX_PENDING_CONNECTION_RECORDS: usize = 10_000;

pub const TIMELINE_WINDOW: Seconds = SECONDS_PER_DAY;
pub const STATS_WINDOW: Seconds = 7 * SECONDS_PER_DAY;
pub const BOOT_HISTORY_WINDOW: Seconds = 30 * SECONDS_PER_DAY;
pub const MAX_TIMELINE_LANES: usize = 8;

/// `%LOCALAPPDATA%\AppWatch\appwatch.db`, creating the folder if needed.
pub fn database_path() -> std::io::Result<PathBuf> {
    // Debug builds can use a separate database for safe UI and integration checks.
    #[cfg(debug_assertions)]
    if let Some(directory) = std::env::var_os("APPWATCH_DEBUG_DATA_DIR") {
        let directory = PathBuf::from(directory);
        std::fs::create_dir_all(&directory)?;
        return Ok(directory.join(DATABASE_FILE_NAME));
    }
    let directory = dirs::data_local_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join(DATA_DIR_NAME);
    std::fs::create_dir_all(&directory)?;
    Ok(directory.join(DATABASE_FILE_NAME))
}
