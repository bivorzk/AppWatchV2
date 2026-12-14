use windows::Win32::{
    Foundation::CloseHandle,
    System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
    },
};

/// One running process: PID and executable file name (e.g. `chrome.exe`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcessEntry {
    pub pid: u32,
    pub exe_name: String,
}

/// Snapshot of every running process, needing no privileges and no network activity.
/// Returns an empty list if the snapshot cannot be taken.
pub fn running_processes() -> Vec<ProcessEntry> {
    let Ok(snapshot) = (unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }) else {
        return Vec::new();
    };
    let mut entry = PROCESSENTRY32W {
        dwSize: size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    let mut processes = Vec::new();
    let mut next = unsafe { Process32FirstW(snapshot, &mut entry) };
    while next.is_ok() {
        let len = entry
            .szExeFile
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(entry.szExeFile.len());
        processes.push(ProcessEntry {
            pid: entry.th32ProcessID,
            exe_name: String::from_utf16_lossy(&entry.szExeFile[..len]),
        });
        next = unsafe { Process32NextW(snapshot, &mut entry) };
    }
    // Best effort: a failed close of a snapshot handle changes nothing for the caller.
    let _ = unsafe { CloseHandle(snapshot) };
    processes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_the_current_process_by_pid_and_exe_name() {
        let expected = std::env::current_exe()
            .unwrap()
            .file_name()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        let me = running_processes()
            .into_iter()
            .find(|p| p.pid == std::process::id())
            .expect("current process is listed");
        // szExeFile is limited by the system, but test binaries are well under that.
        assert!(me.exe_name.eq_ignore_ascii_case(&expected), "{me:?} vs {expected}");
    }
}
