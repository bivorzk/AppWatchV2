use std::{mem::size_of, os::windows::ffi::OsStrExt, path::Path};

use windows::{
    Win32::{
        Foundation::CloseHandle,
        Graphics::Gdi::{
            BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, CreateDIBSection,
            DIB_RGB_COLORS, DeleteDC, DeleteObject, HGDIOBJ, SelectObject,
        },
        Storage::FileSystem::FILE_FLAGS_AND_ATTRIBUTES,
        System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize},
        System::Threading::{
            OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
        },
        UI::{
            Shell::{SHFILEINFOW, SHGFI_ICON, SHGetFileInfoW},
            WindowsAndMessaging::{DI_NORMAL, DestroyIcon, DrawIconEx},
        },
    },
    core::{PCWSTR, PWSTR},
};

/// Icons are square, `ICON_SIZE` pixels per side.
pub const ICON_SIZE: usize = 32;

/// RGBA8 pixels (`ICON_SIZE * ICON_SIZE * 4` bytes) of the executable's icon, or `None` when the
/// path is missing or the shell has no icon for it.
pub fn executable_icon(path: &Path) -> Option<Vec<u8>> {
    // Shell icon handlers expect an STA. If the calling thread is already in
    // another apartment, run the lookup on a fresh thread instead of changing it.
    let com = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    let uninitialise = com.is_ok();
    if com == windows::Win32::Foundation::RPC_E_CHANGED_MODE {
        let path = path.to_owned();
        return std::thread::spawn(move || executable_icon(&path))
            .join()
            .ok()
            .flatten();
    }
    if !uninitialise {
        return None;
    }
    // Shell icon handlers can be shared by the process and are not reliably
    // re-entrant. Keep lookup and rendering together while accessing them.
    static ICON_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = ICON_LOCK.lock().unwrap_or_else(|error| error.into_inner());
    let path: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    let mut info = SHFILEINFOW::default();
    let found = unsafe {
        SHGetFileInfoW(
            PCWSTR(path.as_ptr()),
            FILE_FLAGS_AND_ATTRIBUTES::default(),
            Some(&mut info),
            size_of::<SHFILEINFOW>() as u32,
            SHGFI_ICON,
        )
    };
    if found == 0 || info.hIcon.is_invalid() {
        if uninitialise {
            unsafe { CoUninitialize() };
        }
        return None;
    }
    let rgba = render(&info);
    // Best effort: the icon is ours to free whether or not rendering worked.
    let _ = unsafe { DestroyIcon(info.hIcon) };
    if uninitialise {
        unsafe { CoUninitialize() };
    }
    rgba
}

/// Icon of the process's image, or `None` for protected/exited processes we may not query.
pub fn process_icon(pid: u32) -> Option<Vec<u8>> {
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()? };
    let mut buffer = vec![0_u16; 32_768];
    let mut length = buffer.len() as u32;
    let queried = unsafe {
        QueryFullProcessImageNameW(
            process,
            Default::default(),
            PWSTR(buffer.as_mut_ptr()),
            &mut length,
        )
    };
    // Best effort: a failed close of a query-only handle changes nothing for the caller.
    let _ = unsafe { CloseHandle(process) };
    queried.ok()?;
    let path = String::from_utf16_lossy(&buffer[..length as usize]);
    executable_icon(Path::new(&path))
}

/// Draws the icon into a top-down 32-bit DIB and returns it as RGBA. Frees the DC and bitmap.
fn render(info: &SHFILEINFOW) -> Option<Vec<u8>> {
    let size = ICON_SIZE as i32;
    let bitmap_info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: size,
            biHeight: -size,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let dc = unsafe { CreateCompatibleDC(None) };
    if dc.is_invalid() {
        return None;
    }
    let mut pixels = std::ptr::null_mut();
    let bitmap =
        unsafe { CreateDIBSection(Some(dc), &bitmap_info, DIB_RGB_COLORS, &mut pixels, None, 0) };
    let rgba = bitmap.ok().and_then(|bitmap| {
        let previous = unsafe { SelectObject(dc, HGDIOBJ(bitmap.0)) };
        let drawn = unsafe { DrawIconEx(dc, 0, 0, info.hIcon, size, size, 0, None, DI_NORMAL) };
        unsafe { SelectObject(dc, previous) };
        let rgba = (drawn.is_ok() && !pixels.is_null()).then(|| {
            // Safety: the DIB section owns ICON_SIZE² BGRA pixels until `DeleteObject` below.
            let bytes = unsafe {
                std::slice::from_raw_parts(pixels.cast::<u8>(), ICON_SIZE * ICON_SIZE * 4)
            };
            bytes
                .as_chunks::<4>()
                .0
                .iter()
                .flat_map(|bgra| [bgra[2], bgra[1], bgra[0], bgra[3]])
                .collect()
        });
        let _ = unsafe { DeleteObject(HGDIOBJ(bitmap.0)) };
        rgba
    });
    let _ = unsafe { DeleteDC(dc) };
    rgba
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_an_rgba_icon_for_the_current_executable() {
        let icon = executable_icon(&std::env::current_exe().unwrap()).unwrap();
        assert_eq!(icon.len(), ICON_SIZE * ICON_SIZE * 4);
    }

    #[test]
    fn icon_lookup_works_when_thread_already_uses_multithreaded_com() {
        use windows::Win32::System::Com::COINIT_MULTITHREADED;
        let result = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        assert!(result.is_ok());
        let icon = executable_icon(&std::env::current_exe().unwrap());
        unsafe { CoUninitialize() };
        assert!(icon.is_some());
    }

    #[test]
    fn extracts_an_icon_for_the_current_process() {
        let process =
            unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, std::process::id()) }
                .expect("open current process");
        let mut buffer = vec![0_u16; 32_768];
        let mut length = buffer.len() as u32;
        let query = unsafe {
            QueryFullProcessImageNameW(
                process,
                Default::default(),
                PWSTR(buffer.as_mut_ptr()),
                &mut length,
            )
        };
        let _ = unsafe { CloseHandle(process) };
        query.expect("query current process image");
        let path = String::from_utf16_lossy(&buffer[..length as usize]);
        assert!(
            executable_icon(Path::new(&path)).is_some(),
            "shell could not load queried image: {path}"
        );
        assert!(
            process_icon(std::process::id()).is_some(),
            "process_icon failed after direct lookup succeeded"
        );
    }

    #[test]
    fn missing_path_has_no_icon() {
        assert!(executable_icon(Path::new(r"C:\definitely\not\here.exe")).is_none());
    }

    #[test]
    fn inaccessible_pid_has_no_icon() {
        // PID 0 is the idle process and PID u32::MAX is invalid: neither can be opened.
        assert!(process_icon(0).is_none());
        assert!(process_icon(u32::MAX).is_none());
    }
}
