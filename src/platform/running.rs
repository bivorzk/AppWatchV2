use std::collections::HashSet;

use windows::{
    Win32::{
        Foundation::{HWND, LPARAM},
        UI::WindowsAndMessaging::{
            EnumWindows, GetWindowTextLengthW, GetWindowThreadProcessId, IsWindowVisible,
        },
    },
    core::BOOL,
};

use super::process;
use crate::{common::domain::AppName, common::ports::RunningProbe};

/// shortcut: "running" means owning a visible, titled window, so tray-only apps are missed;
/// upgrade to a process snapshot plus an allowlist if that matters.
pub struct WindowsRunning;

impl RunningProbe for WindowsRunning {
    fn running_apps(&self) -> HashSet<AppName> {
        let mut pids = HashSet::new();
        // On failure the set is simply incomplete for this tick.
        let _ = unsafe { EnumWindows(Some(collect_pid), LPARAM(&mut pids as *mut _ as isize)) };
        pids.into_iter().filter_map(process::app_name).collect()
    }
}

unsafe extern "system" fn collect_pid(window: HWND, data: LPARAM) -> BOOL {
    if unsafe { IsWindowVisible(window).as_bool() && GetWindowTextLengthW(window) > 0 } {
        let mut pid = 0;
        unsafe { GetWindowThreadProcessId(window, Some(&mut pid)) };
        if pid != 0 {
            unsafe { &mut *(data.0 as *mut HashSet<u32>) }.insert(pid);
        }
    }
    true.into()
}
