use std::{
    collections::HashSet,
    net::{SocketAddr, TcpStream},
    path::Path,
    process::Command,
    time::Duration,
};

use windows::Win32::System::{
    Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
        TH32CS_SNAPPROCESS,
    },
    Threading::{
        OpenProcess, PROCESS_ACCESS_RIGHTS, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE,
        QueryFullProcessImageNameW, TerminateProcess, WaitForSingleObject,
    },
};
use windows::Win32::{
    Foundation::{HWND, LPARAM},
    UI::WindowsAndMessaging::{
        EnumWindows, GetWindowTextLengthW, GetWindowThreadProcessId, IsWindowVisible,
    },
};
use windows::core::BOOL;
use windows::core::PWSTR;

const MAX_PATH_UTF16: usize = 32_768;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Frameworks {
    pub chromium: bool,
    pub electron_or_cef: bool,
    pub qt_web_engine: bool,
    pub webview2: bool,
}

fn ensure_proxy_available(proxy: &str) -> Result<(), String> {
    let address: SocketAddr = proxy
        .strip_prefix("http://")
        .unwrap_or(proxy)
        .parse()
        .map_err(|_| "invalid proxy address".to_owned())?;
    TcpStream::connect_timeout(&address, Duration::from_millis(500))
        .map(|_| ())
        .map_err(|_| {
            "Start the AppWatch proxy before launching or relaunching an application.".to_owned()
        })
}

pub fn launch_through_proxy(
    executable: &Path,
    arguments: &[String],
    proxy: &str,
) -> Result<u32, String> {
    ensure_proxy_available(proxy)?;
    let mut command = Command::new(executable);
    if let Some(directory) = executable.parent() {
        command.current_dir(directory);
    }
    command.args(arguments);
    apply_proxy_settings(&mut command, executable, proxy);
    command
        .spawn()
        .map(|child| child.id())
        .map_err(|error| format!("could not start {}: {error}", executable.display()))
}

pub fn relaunch_through_proxy(pid: u32, proxy: &str) -> Result<(), String> {
    // Check before terminating the process, so an offline proxy cannot strand it.
    ensure_proxy_available(proxy)?;
    if pid == std::process::id() {
        return Err("AppWatch cannot relaunch itself".into());
    }
    let executable = image_path(pid).ok_or_else(|| "executable path is unavailable".to_owned())?;
    let process = unsafe {
        OpenProcess(
            PROCESS_TERMINATE | PROCESS_ACCESS_RIGHTS(0x0010_0000),
            false,
            pid,
        )
    }
    .map_err(|error| format!("could not open process: {error}"))?;
    let result = unsafe { TerminateProcess(process, 0) };
    if result.is_ok() {
        unsafe {
            WaitForSingleObject(process, 5_000);
        }
    }
    let _ = unsafe { windows::Win32::Foundation::CloseHandle(process) };
    result.map_err(|error| format!("could not stop process: {error}"))?;
    launch_through_proxy(&executable, &[], proxy).map(|_| ())
}

pub fn relaunch_application_through_proxy(name: &str, proxy: &str) -> Result<u32, String> {
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }
        .map_err(|error| format!("could not enumerate processes: {error}"))?;
    let mut entry = PROCESSENTRY32W {
        dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    let mut matched = Vec::new();
    if unsafe { Process32FirstW(snapshot, &mut entry) }.is_ok() {
        loop {
            let length = entry
                .szExeFile
                .iter()
                .position(|character| *character == 0)
                .unwrap_or(entry.szExeFile.len());
            let executable = String::from_utf16_lossy(&entry.szExeFile[..length]);
            if executable
                .trim_end_matches(".exe")
                .eq_ignore_ascii_case(name.trim_end_matches(".exe"))
            {
                matched.push(entry.th32ProcessID);
            }
            if unsafe { Process32NextW(snapshot, &mut entry) }.is_err() {
                break;
            }
        }
    }
    let _ = unsafe { windows::Win32::Foundation::CloseHandle(snapshot) };
    matched.retain(|pid| *pid != std::process::id());
    let pid = match matched.as_slice() {
        [pid] => *pid,
        [] => return Err(format!("could not find a running process named {name}")),
        _ => {
            return Err(format!(
                "Several processes are named {name}; use a PID to choose one in Requests."
            ));
        }
    };
    relaunch_through_proxy(pid, proxy)?;
    Ok(pid)
}

/// Relaunch each distinct process with a visible titled window, excluding AppWatch itself.
pub fn relaunch_open_apps_through_proxy(proxy: &str) -> Result<(usize, usize), String> {
    ensure_proxy_available(proxy)?;
    let mut pids = HashSet::new();
    unsafe {
        EnumWindows(
            Some(collect_visible_pid),
            LPARAM(&mut pids as *mut _ as isize),
        )
    }
    .map_err(|error| format!("Could not enumerate open applications: {error}"))?;
    pids.remove(&std::process::id());
    let (mut succeeded, mut failed) = (0, 0);
    for pid in pids {
        match relaunch_through_proxy(pid, proxy) {
            Ok(()) => succeeded += 1,
            Err(_) => failed += 1,
        }
    }
    Ok((succeeded, failed))
}

unsafe extern "system" fn collect_visible_pid(window: HWND, data: LPARAM) -> BOOL {
    if unsafe { IsWindowVisible(window).as_bool() && GetWindowTextLengthW(window) > 0 } {
        let mut pid = 0;
        unsafe { GetWindowThreadProcessId(window, Some(&mut pid)) };
        if pid != 0 {
            unsafe { &mut *(data.0 as *mut HashSet<u32>) }.insert(pid);
        }
    }
    true.into()
}

pub fn detect_frameworks(executable: &Path) -> Frameworks {
    let directory = executable.parent().unwrap_or_else(|| Path::new("."));
    let chromium = has_chromium_files(directory);
    let nested_chromium = std::fs::read_dir(directory).is_ok_and(|entries| {
        entries
            .filter_map(Result::ok)
            .any(|entry| entry.path().is_dir() && has_chromium_files(&entry.path()))
    });
    Frameworks {
        chromium,
        electron_or_cef: chromium || nested_chromium,
        qt_web_engine: ["Qt5WebEngineCore.dll", "Qt6WebEngineCore.dll"]
            .iter()
            .any(|name| directory.join(name).exists()),
        webview2: [
            directory.join("WebView2Loader.dll"),
            directory.join("runtimes/win-x64/native/WebView2Loader.dll"),
            directory.join("runtimes/win-x86/native/WebView2Loader.dll"),
            directory.join("runtimes/win-arm64/native/WebView2Loader.dll"),
        ]
        .iter()
        .any(|path| path.exists()),
    }
}

fn apply_proxy_settings(command: &mut Command, executable: &Path, proxy: &str) {
    command.env("HTTP_PROXY", proxy).env("HTTPS_PROXY", proxy);
    let frameworks = detect_frameworks(executable);
    let flags = format!("--proxy-server={proxy} --disable-quic");
    if frameworks.electron_or_cef {
        command
            .arg(format!("--proxy-server={proxy}"))
            .arg("--disable-quic");
    }
    if frameworks.qt_web_engine {
        command.env("QTWEBENGINE_CHROMIUM_FLAGS", &flags);
    }
    if frameworks.webview2 {
        command.env("WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS", &flags);
    }
}

fn has_chromium_files(directory: &Path) -> bool {
    [
        directory.join("chrome_elf.dll"),
        directory.join("libcef.dll"),
        directory.join("resources/app.asar"),
    ]
    .iter()
    .any(|path| path.exists())
        || (directory.join("icudtl.dat").exists() && directory.join("resources.pak").exists())
}

fn image_path(pid: u32) -> Option<std::path::PathBuf> {
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()? };
    let mut buffer = vec![0_u16; MAX_PATH_UTF16];
    let mut length = buffer.len() as u32;
    let result = unsafe {
        QueryFullProcessImageNameW(
            process,
            Default::default(),
            PWSTR(buffer.as_mut_ptr()),
            &mut length,
        )
    };
    let _ = unsafe { windows::Win32::Foundation::CloseHandle(process) };
    result
        .is_ok()
        .then(|| std::path::PathBuf::from(String::from_utf16_lossy(&buffer[..length as usize])))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_plain_executable_without_browser_runtime() {
        let path = std::env::temp_dir().join("appwatch-plain.exe");
        assert_eq!(detect_frameworks(&path), Frameworks::default());
    }

    #[test]
    fn relaunch_does_not_stop_a_process_when_proxy_is_offline() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        drop(listener);
        let error =
            relaunch_through_proxy(std::process::id(), &format!("http://{address}")).unwrap_err();
        assert!(error.contains("Start the AppWatch proxy"));
    }
}
