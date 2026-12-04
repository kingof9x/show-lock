//! The live background: the main screen, blurred, about ten times a second,
//! behind the lock screen.
//!
//! The lock screen window is marked "leave me out of screen captures"
//! (`WDA_EXCLUDEFROMCAPTURE`, Windows 10 2004 and later), so capturing the
//! screen shows what is underneath it.

use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use eframe::egui;
use windows_sys::Win32::UI::WindowsAndMessaging::SetWindowDisplayAffinity;

use super::capture;
use crate::blur::{self, Image};

/// `WDA_EXCLUDEFROMCAPTURE`.
const EXCLUDE_FROM_CAPTURE: u32 = 0x11;
const FRAME: Duration = Duration::from_millis(100);
/// Captured at this size: the blur hides detail anyway, and it keeps the
/// cost low.
const SIZE: i32 = 960;
/// Not blurred: big enough to read.
const SHARP_SIZE: i32 = 1920;

/// Start sending frames (blurred unless `sharp`) of what's under `hwnd`. `None` if Windows
/// can't leave our window out of captures (the still picture stays).
pub fn start(hwnd: isize, ctx: egui::Context, sharp: bool) -> Option<Receiver<Image>> {
    if unsafe { SetWindowDisplayAffinity(hwnd as _, EXCLUDE_FROM_CAPTURE) } == 0 {
        return None;
    }
    let (tx, rx) = mpsc::sync_channel(1);
    std::thread::spawn(move || loop {
        let started = Instant::now();
        let shot = capture::primary_small(if sharp { SHARP_SIZE } else { SIZE });
        if let Some(shot) = shot {
            let image = if sharp {
                blur::sharp(&shot.bgra, shot.width, shot.height)
            } else {
                blur::blurred_background(&shot.bgra, shot.width, shot.height)
            };
            match tx.try_send(image) {
                Ok(()) => ctx.request_repaint(),
                // The lock screen hasn't shown the last one yet.
                Err(mpsc::TrySendError::Full(_)) => {}
                Err(mpsc::TrySendError::Disconnected(_)) => return,
            }
        }
        std::thread::sleep(FRAME.saturating_sub(started.elapsed()));
    });
    Some(rx)
}
