//! Small things the settings window needs from the OS, with harmless
//! stand-ins off Windows (only used for development previews there).

/// Start this program again with one argument, without waiting for it.
pub fn spawn_self(arg: &str) {
    if let Ok(exe) = std::env::current_exe() {
        let _ = std::process::Command::new(exe).arg(arg).spawn();
    }
}

#[cfg(windows)]
pub use crate::win::hello::available as hello_available;
#[cfg(windows)]
pub use crate::win::startup::{enabled as startup_enabled, set as set_startup};

#[cfg(not(windows))]
pub fn hello_available() -> bool {
    false
}

#[cfg(not(windows))]
pub fn startup_enabled() -> bool {
    false
}

#[cfg(not(windows))]
pub fn set_startup(_on: bool) -> Result<(), String> {
    Ok(())
}

/// What the walk-away lock's watcher last said, if it is running.
#[cfg(windows)]
pub fn away_status() -> Option<crate::away::Status> {
    crate::win::away::read_status()
}

#[cfg(not(windows))]
pub fn away_status() -> Option<crate::away::Status> {
    None
}

/// Tell the running tray app the settings changed, so a new shortcut or
/// walk-away setting applies at once.
#[cfg(windows)]
pub fn settings_saved() {
    use windows_sys::Win32::UI::WindowsAndMessaging::{FindWindowW, PostMessageW};
    let class = crate::win::wide(crate::win::tray::TRAY_CLASS);
    unsafe {
        let hwnd = FindWindowW(class.as_ptr(), std::ptr::null());
        if !hwnd.is_null() {
            PostMessageW(hwnd, crate::win::tray::WM_CONFIG_CHANGED, 0, 0);
        }
    }
}

#[cfg(not(windows))]
pub fn settings_saved() {}
