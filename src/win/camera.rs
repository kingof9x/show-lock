//! The walk-away lock's watcher: one low-resolution camera frame about once
//! a second, through the face detector, into the lock rule.
//!
//! Frames are checked and dropped straight away; nothing is saved or sent.
//! Any camera trouble counts as "can't tell", which never locks.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use nokhwa::pixel_format::RgbFormat;
use nokhwa::utils::{CameraFormat, CameraIndex, FrameFormat, RequestedFormat, RequestedFormatType};
use nokhwa::Camera;
use windows_sys::Win32::System::SystemInformation::GetTickCount;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};

use crate::detector::FaceDetector;
use crate::presence::{AwayRule, Sight, Status};

const TICK: Duration = Duration::from_secs(1);
const RETRY_CAMERA: Duration = Duration::from_secs(3);
/// Formats we can turn into RGB without a JPEG decoder.
const FORMATS: &[FrameFormat] = &[
    FrameFormat::YUYV,
    FrameFormat::NV12,
    FrameFormat::RAWRGB,
    FrameFormat::RAWBGR,
    FrameFormat::GRAY,
];

/// Shared switches for a running watcher.
#[derive(Debug)]
pub struct Control {
    paused: AtomicBool,
    stop: AtomicBool,
    away_secs: AtomicU32,
}

impl Control {
    /// Paused: camera closed (light off) and the count forgotten.
    pub fn set_paused(&self, paused: bool) {
        self.paused.store(paused, Ordering::SeqCst);
    }

    pub fn set_away_secs(&self, secs: u32) {
        self.away_secs.store(secs, Ordering::SeqCst);
    }

    /// Ends the watcher; it closes the camera within about a second.
    pub fn stop(&self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

/// Start watching on a new thread. `on_status` gets the status after every
/// check (and `None` while paused); `on_lock` is called when the laptop
/// should lock.
pub fn spawn(
    away_secs: u32,
    paused: bool,
    on_status: impl FnMut(Option<Status>) + Send + 'static,
    on_lock: impl FnMut() + Send + 'static,
) -> Arc<Control> {
    let control = Arc::new(Control {
        paused: AtomicBool::new(paused),
        stop: AtomicBool::new(false),
        away_secs: AtomicU32::new(away_secs),
    });
    let c = control.clone();
    std::thread::spawn(move || run(&c, on_status, on_lock));
    control
}

fn run(control: &Control, mut on_status: impl FnMut(Option<Status>), mut on_lock: impl FnMut()) {
    let detector = FaceDetector::new().ok();
    let mut camera: Option<Camera> = None;
    let mut next_open = Instant::now();
    let mut secs = control.away_secs.load(Ordering::SeqCst);
    let mut rule = AwayRule::new(Duration::from_secs(secs.into()));

    while !control.stop.load(Ordering::SeqCst) {
        let started = Instant::now();
        if control.paused.load(Ordering::SeqCst) {
            camera = None;
            rule.reset();
            on_status(None);
            std::thread::sleep(Duration::from_millis(300));
            continue;
        }
        let wanted = control.away_secs.load(Ordering::SeqCst);
        if wanted != secs {
            secs = wanted;
            rule = AwayRule::new(Duration::from_secs(secs.into()));
        }

        if camera.is_none() && started >= next_open {
            camera = open_camera();
            if camera.is_none() {
                next_open = started + RETRY_CAMERA;
            }
        }
        let sight = match (camera.as_mut(), detector.as_ref()) {
            (Some(cam), Some(det)) => match look(cam, det) {
                Some(sight) => sight,
                None => {
                    // Lost the camera (unplugged, taken by another app).
                    camera = None;
                    next_open = started + RETRY_CAMERA;
                    Sight::CantTell
                }
            },
            _ => Sight::CantTell,
        };

        let now = Instant::now();
        rule.observe(now, sight);
        on_status(Some(rule.status(now)));
        if rule.should_lock(now, input_idle()) {
            on_lock();
            rule.reset();
        }
        if let Some(rest) = TICK.checked_sub(started.elapsed()) {
            std::thread::sleep(rest);
        }
    }
}

/// One frame through the detector. `None` if the camera failed.
fn look(camera: &mut Camera, detector: &FaceDetector) -> Option<Sight> {
    let frame = camera.frame().ok()?;
    let rgb = frame.decode_image::<RgbFormat>().ok()?;
    let (w, h) = (rgb.width() as usize, rgb.height() as usize);
    let pixels = rgb.into_raw();
    Some(detector.check(&pixels, w, h))
    // The frame and its pixels are dropped here.
}

/// The first camera, at the smallest size of at least 320 pixels wide.
fn open_camera() -> Option<Camera> {
    let any = RequestedFormat::with_formats(RequestedFormatType::None, FORMATS);
    let mut camera = Camera::new(CameraIndex::Index(0), any).ok()?;
    if let Ok(formats) = camera.compatible_camera_formats() {
        if let Some(best) = pick_format(&formats) {
            let exact = RequestedFormat::with_formats(RequestedFormatType::Exact(best), FORMATS);
            let _ = camera.set_camera_requset(exact);
        }
    }
    camera.open_stream().ok()?;
    Some(camera)
}

fn pick_format(formats: &[CameraFormat]) -> Option<CameraFormat> {
    formats
        .iter()
        .filter(|f| FORMATS.contains(&f.format()) && f.width() >= 320)
        .min_by_key(|f| (f.width() * f.height(), f.frame_rate()))
        .copied()
}

/// How long since the last keyboard or mouse input.
fn input_idle() -> Duration {
    let mut info = LASTINPUTINFO {
        cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32,
        dwTime: 0,
    };
    if unsafe { GetLastInputInfo(&mut info) } == 0 {
        // Unknown: treat as "input just now", which never locks.
        return Duration::ZERO;
    }
    let now = unsafe { GetTickCount() };
    Duration::from_millis(now.wrapping_sub(info.dwTime).into())
}
