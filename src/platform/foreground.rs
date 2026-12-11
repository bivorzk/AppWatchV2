use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};

use super::process;
use crate::{domain::AppName, ports::ForegroundProbe};

pub struct WindowsForeground;

impl ForegroundProbe for WindowsForeground {
    fn foreground_app(&self) -> Option<AppName> {
        let window = unsafe { GetForegroundWindow() };
        if window.is_invalid() {
            return None;
        }
        let mut pid = 0;
        unsafe { GetWindowThreadProcessId(window, Some(&mut pid)) };
        process::app_name(pid)
    }
}
