use std::path::PathBuf;

use windows::{
    Win32::{
        Foundation::CloseHandle,
        System::Threading::{
            OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
        },
    },
    core::PWSTR,
};

use crate::common::domain::AppName;

/// Windows allows extended paths of up to 32,767 UTF-16 units.
const MAX_PATH_UTF16: usize = 32_768;

/// The executable name without extension, or `None` for processes we may not inspect.
pub fn app_name(pid: u32) -> Option<AppName> {
    let path = image_path(pid)?;
    path.file_stem()
        .map(|stem| AppName::new(stem.to_string_lossy()))
}

fn image_path(pid: u32) -> Option<PathBuf> {
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()? };
    let mut buffer = vec![0_u16; MAX_PATH_UTF16];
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
    Some(PathBuf::from(String::from_utf16_lossy(
        &buffer[..length as usize],
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_the_current_process_name() {
        let expected = std::env::current_exe()
            .unwrap()
            .file_stem()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        assert_eq!(app_name(std::process::id()).unwrap().as_str(), expected);
    }
}
