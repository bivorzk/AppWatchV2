use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};

use super::process;
use crate::{common::domain::AppName, common::ports::ForegroundProbe};

const PROTECTED_APP: &str = "(protected)";

pub struct WindowsForeground;

impl ForegroundProbe for WindowsForeground {
    fn foreground_app(&self) -> Option<AppName> {
        let window = unsafe { GetForegroundWindow() };
        if window.is_invalid() {
            return None;
        }
        let mut pid = 0;
        unsafe { GetWindowThreadProcessId(window, Some(&mut pid)) };
        // A window we cannot inspect (e.g. elevated) is still time spent, not a gap.
        Some(process::app_name(pid).unwrap_or_else(|| AppName::new(PROTECTED_APP)))
    }
}
