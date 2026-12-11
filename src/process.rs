//! Ported from AppProcessWatcher's apppw-windows (process snapshot + visible-window PIDs).
use std::{collections::HashSet, mem::size_of, path::PathBuf};

use windows::{
    Win32::{
        Foundation::{CloseHandle, HWND, LPARAM},
        System::{
            Diagnostics::ToolHelp::{
                CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
                TH32CS_SNAPPROCESS,
            },
            Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW},
        },
        UI::WindowsAndMessaging::{
            EnumWindows, GetWindowTextLengthW, GetWindowThreadProcessId, IsWindowVisible,
        },
    },
    core::{BOOL, PWSTR, Result as WindowsResult},
};

pub struct ProcessInfo {
    pub pid: u32,
    pub name: String,
    pub path: Option<PathBuf>,
}

pub fn list_processes() -> WindowsResult<Vec<ProcessInfo>> {
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0)? };
    let result = (|| {
        let mut entry = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut processes = Vec::new();
        unsafe { Process32FirstW(snapshot, &mut entry)? };
        loop {
            let len = entry.szExeFile.iter().position(|c| *c == 0).unwrap_or(entry.szExeFile.len());
            let pid = entry.th32ProcessID;
            processes.push(ProcessInfo {
                pid,
                name: String::from_utf16_lossy(&entry.szExeFile[..len]),
                path: image_path(pid),
            });
            if unsafe { Process32NextW(snapshot, &mut entry) }.is_err() {
                break;
            }
        }
        Ok(processes)
    })();
    unsafe { CloseHandle(snapshot)? };
    result
}

/// PIDs owning a visible, titled window, i.e. what the user would call an "open app".
pub fn open_application_pids() -> WindowsResult<HashSet<u32>> {
    let mut pids = HashSet::new();
    unsafe { EnumWindows(Some(collect_pid), LPARAM(&mut pids as *mut _ as isize))? };
    Ok(pids)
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

fn image_path(pid: u32) -> Option<PathBuf> {
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()? };
    let mut path = vec![0_u16; 32_768];
    let mut len = path.len() as u32;
    let result = unsafe {
        QueryFullProcessImageNameW(process, Default::default(), PWSTR(path.as_mut_ptr()), &mut len)
    };
    unsafe { CloseHandle(process).ok()? };
    result.ok()?;
    Some(PathBuf::from(String::from_utf16_lossy(&path[..len as usize])))
}

#[cfg(test)]
mod tests {
    #[test]
    fn finds_current_process() {
        let me = std::process::id();
        assert!(super::list_processes().unwrap().iter().any(|p| p.pid == me));
    }
}
