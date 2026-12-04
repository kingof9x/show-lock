//! While locked, hide the Ctrl+Alt+Del screen's options that would end the
//! session (and the show): **Sign out**, **Task Manager**, **Change a
//! password** and the **power button** (Shut down / Restart).
//!
//! Windows doesn't let an app block Ctrl+Alt+Del itself, but it reads these
//! per-user policies every time it shows that screen, and a normal user may
//! set them (no admin needed). **Lock** and **Switch user** stay: they keep
//! the session (and everything playing) running, need the Windows password
//! to get back, and Lock is the way back in if the Show Lock password is
//! forgotten. (Switch user can only be hidden machine-wide, with admin.)
//!
//! What was there before is written to `ctrl-alt-del.txt` next to the
//! settings first, so it is put back after unlocking, and also the next
//! time Show Lock starts if it was stopped while locked (a power cut, say).

use std::path::PathBuf;

use windows_sys::Win32::System::Registry::{
    RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_DWORD,
    RRF_RT_REG_DWORD,
};

use super::wide;

const SYSTEM: &str = r"Software\Microsoft\Windows\CurrentVersion\Policies\System";
const EXPLORER: &str = r"Software\Microsoft\Windows\CurrentVersion\Policies\Explorer";

/// (key, value): each one set to 1 hides an option.
const HIDDEN: [(&str, &str); 4] = [
    (EXPLORER, "NoLogoff"),     // Sign out
    (SYSTEM, "DisableTaskMgr"), // Task Manager
    (SYSTEM, "DisableChangePassword"),
    (EXPLORER, "NoClose"), // the power button: Shut down, Restart, Sleep
];

fn saved_file() -> PathBuf {
    crate::config::Config::folder().join("ctrl-alt-del.txt")
}

fn get(key: &str, value: &str) -> Option<u32> {
    let (key, value) = (wide(key), wide(value));
    let mut data = 0u32;
    let mut size = 4u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            value.as_ptr(),
            RRF_RT_REG_DWORD,
            std::ptr::null_mut(),
            (&mut data as *mut u32).cast(),
            &mut size,
        )
    };
    (status == 0).then_some(data)
}

fn put(key: &str, value: &str, data: Option<u32>) {
    let (key, value) = (wide(key), wide(value));
    unsafe {
        match data {
            Some(d) => {
                RegSetKeyValueW(
                    HKEY_CURRENT_USER,
                    key.as_ptr(),
                    value.as_ptr(),
                    REG_DWORD,
                    (&d as *const u32).cast(),
                    4,
                );
            }
            None => {
                RegDeleteKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), value.as_ptr());
            }
        }
    }
}

/// Hide the options. Saves what was there first; does nothing if that
/// can't be saved (so they can always be put back).
pub fn hide() {
    let file = saved_file();
    if file.exists() {
        // Already hidden (and the originals already saved).
        return;
    }
    let before: Vec<String> = HIDDEN
        .iter()
        .map(|(key, value)| encode(get(key, value)))
        .collect();
    if let Some(dir) = file.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if std::fs::write(&file, before.join("\n")).is_err() {
        return;
    }
    for (key, value) in HIDDEN {
        put(key, value, Some(1));
    }
}

/// Put the options back the way they were, if we hid them.
pub fn restore() {
    let file = saved_file();
    let Ok(text) = std::fs::read_to_string(&file) else {
        return;
    };
    let mut lines = text.lines();
    for (key, value) in HIDDEN {
        put(key, value, lines.next().and_then(decode));
    }
    let _ = std::fs::remove_file(&file);
}

fn encode(v: Option<u32>) -> String {
    v.map_or_else(|| "-".into(), |d| d.to_string())
}

fn decode(line: &str) -> Option<u32> {
    line.trim().parse().ok()
}
