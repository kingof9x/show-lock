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

/// The settings window's live camera check for the walk-away lock. It only
/// shows what the camera sees; it never locks. Dropping it closes the camera.
pub struct PresenceTest {
    pub rx: std::sync::mpsc::Receiver<crate::presence::Status>,
    #[cfg(windows)]
    control: std::sync::Arc<crate::win::camera::Control>,
}

impl PresenceTest {
    /// `None` where there's no camera support (off Windows).
    #[cfg(windows)]
    pub fn start(away_secs: u32) -> Option<Self> {
        let (tx, rx) = std::sync::mpsc::channel();
        let control = crate::win::camera::spawn(
            away_secs,
            false,
            move |status| {
                if let Some(s) = status {
                    let _ = tx.send(s);
                }
            },
            || {},
        );
        Some(Self { rx, control })
    }

    #[cfg(not(windows))]
    pub fn start(_away_secs: u32) -> Option<Self> {
        None
    }

    pub fn set_away_secs(&self, _secs: u32) {
        #[cfg(windows)]
        self.control.set_away_secs(_secs);
    }
}

impl Drop for PresenceTest {
    fn drop(&mut self) {
        #[cfg(windows)]
        self.control.stop();
    }
}
