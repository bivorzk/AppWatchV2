use std::fmt;

use crate::units::{Seconds, Timestamp};

pub type SessionId = i64;

/// Display name of an application (its executable name without extension).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct AppName(String);

impl AppName {
    pub fn new(name: impl Into<String>) -> Self {
        Self(name.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for AppName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// One observation of what the user is doing.
#[derive(Clone, Debug)]
pub struct Sample {
    pub at: Timestamp,
    /// `None` when no window has focus (e.g. the lock screen).
    pub app: Option<AppName>,
    pub idle: bool,
}

/// An uninterrupted stretch with one app in the foreground.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Session {
    pub app: AppName,
    pub start: Timestamp,
    pub end: Timestamp,
    /// Time within the session where the user was not idle.
    pub active_seconds: Seconds,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppStats {
    pub app: AppName,
    /// Foreground time with the user not idle.
    pub active_seconds: Seconds,
    /// Time the app had a visible window open, foreground or not.
    pub running_seconds: Seconds,
    pub session_count: i64,
    pub longest_session: Seconds,
    pub last_used: Timestamp,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BootEventKind {
    Start,
    /// A start shortly after a clean shutdown.
    Restart,
    CleanShutdown,
    Unexpected,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BootEvent {
    pub at: Timestamp,
    pub kind: BootEventKind,
}
