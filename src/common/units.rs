/// Unix time in whole seconds.
pub type Timestamp = i64;
/// A length of time in whole seconds.
pub type Seconds = i64;

pub const SECONDS_PER_MINUTE: Seconds = 60;
pub const SECONDS_PER_HOUR: Seconds = 60 * SECONDS_PER_MINUTE;
pub const SECONDS_PER_DAY: Seconds = 24 * SECONDS_PER_HOUR;
pub const MILLIS_PER_SECOND: Seconds = 1_000;
