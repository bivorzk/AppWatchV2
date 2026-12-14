use std::{
    iter,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use tray_icon::{
    Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent,
    menu::{Menu, MenuEvent, MenuItem},
};
use windows::{
    Win32::{
        Foundation::{HWND, LPARAM, WPARAM},
        UI::WindowsAndMessaging::{
            FindWindowW, PostMessageW, SW_HIDE, SW_RESTORE, SetForegroundWindow, ShowWindow,
            WM_CLOSE,
        },
    },
    core::PCWSTR,
};

use crate::{
    common::config::APP_TITLE,
    common::error::{Error, Result},
    common::ports::WindowControl,
};

const ICON_SIZE: u32 = 32;
const ICON_COLOR: [u8; 4] = [101, 217, 255, 255];
const OPEN_LABEL: &str = "Open AppWatch";
const QUIT_LABEL: &str = "Quit AppWatch";

/// Set by the tray's Quit item; the window then closes for real instead of hiding.
static QUIT_REQUESTED: AtomicBool = AtomicBool::new(false);

/// A notification-area icon that keeps the app alive while its window is hidden.
/// Must be created on the thread that runs the window's event loop.
pub struct Tray {
    _icon: TrayIcon,
}

impl Tray {
    pub fn start() -> Result<Self> {
        let open = MenuItem::new(OPEN_LABEL, true, None);
        let quit = MenuItem::new(QUIT_LABEL, true, None);
        let menu = Menu::new();
        menu.append_items(&[&open, &quit]).map_err(tray_error)?;

        let (open_id, quit_id) = (open.id().clone(), quit.id().clone());
        MenuEvent::set_event_handler(Some(Arc::new(move |event: MenuEvent| {
            if event.id == open_id {
                show_main_window();
            } else if event.id == quit_id {
                QUIT_REQUESTED.store(true, Ordering::Relaxed);
                // A hidden window gets no redraws, so show it first for the close request to be handled.
                show_main_window();
                if let Some(window) = main_window() {
                    // Failing to post means the window is already gone.
                    let _ = unsafe { PostMessageW(Some(window), WM_CLOSE, WPARAM(0), LPARAM(0)) };
                }
            }
        })));
        TrayIconEvent::set_event_handler(Some(|event: TrayIconEvent| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                show_main_window();
            }
        }));

        let icon = TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_menu_on_left_click(false)
            .with_tooltip(APP_TITLE)
            .with_icon(icon()?)
            .build()
            .map_err(tray_error)?;
        Ok(Self { _icon: icon })
    }
}

impl WindowControl for Tray {
    fn hide(&self) {
        if let Some(window) = main_window() {
            // The return value only says whether the window was visible before.
            let _ = unsafe { ShowWindow(window, SW_HIDE) };
        }
    }

    fn quit_requested(&self) -> bool {
        QUIT_REQUESTED.load(Ordering::Relaxed)
    }
}

fn show_main_window() {
    if let Some(window) = main_window() {
        let _ = unsafe { ShowWindow(window, SW_RESTORE) };
        let _ = unsafe { SetForegroundWindow(window) };
    }
}

/// shortcut: found by title, so another top-level window with the same title could be matched;
/// store the HWND from the creation context if that ever happens.
fn main_window() -> Option<HWND> {
    let title: Vec<u16> = APP_TITLE.encode_utf16().chain(iter::once(0)).collect();
    unsafe { FindWindowW(PCWSTR::null(), PCWSTR(title.as_ptr())) }.ok()
}

/// A filled circle in the accent colour on a transparent background.
fn icon() -> Result<Icon> {
    let center = (ICON_SIZE as f32 - 1.0) / 2.0;
    let rgba = (0..ICON_SIZE * ICON_SIZE)
        .flat_map(|index| {
            let (x, y) = ((index % ICON_SIZE) as f32, (index / ICON_SIZE) as f32);
            let inside = (x - center).hypot(y - center) <= ICON_SIZE as f32 / 2.0;
            if inside { ICON_COLOR } else { [0; 4] }
        })
        .collect();
    Icon::from_rgba(rgba, ICON_SIZE, ICON_SIZE).map_err(tray_error)
}

fn tray_error(error: impl std::fmt::Display) -> Error {
    Error::Tray(error.to_string())
}

#[cfg(test)]
mod tests {
    #[test]
    fn builds_the_tray_icon_image() {
        assert!(super::icon().is_ok());
    }
}
