//! `show-lock --away <tray pid> <tray window>`: the walk-away lock's
//! watcher. Started by the tray app while the screen is unlocked and the
//! feature is on; ended by it when the screen locks.
//!
//! It runs as its own process so that a crash in the camera or AMD's NPU
//! code can never take the tray app or the lock screen down with it.
//!
//! About once a second it takes the newest camera picture, asks the NPU
//! whether there is a person in it, and drops the picture. Nothing is saved
//! or sent. When the rule in `crate::away` says so, it asks the tray app to
//! lock (exactly as the shortcut does). It can only ever ask for a lock.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use ort::environment::Environment;
use ort::ep::{vitis, ArbitrarilyConfigurableExecutionProvider};
use ort::session::Session;
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, HWND, INVALID_HANDLE_VALUE};
use windows_sys::Win32::System::Memory::{
    CreateFileMappingW, MapViewOfFile, OpenFileMappingW, UnmapViewOfFile, FILE_MAP_ALL_ACCESS,
    FILE_MAP_READ, MEMORY_MAPPED_VIEW_ADDRESS, PAGE_READWRITE,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

use super::wide;
use crate::away::{self, Rule, Seen, Status, PERSON_MIN, STATUS_BYTES};
use crate::config::Config;

/// Posted to the tray window: "nobody's there, lock".
pub const WM_AWAY_LOCK: u32 = WM_APP + 10;

const STATUS_NAME: &str = "Local\\ShowLock.AwayStatus";
const TOOLKIT: &str = r"C:\Program Files\RyzenAI\1.9.0";
/// The longest gap between checks counted as "nobody there the whole
/// time" (after sleep, for example, the count must not jump).
const MAX_STEP: Duration = Duration::from_secs(2);

pub fn run() {
    let mut args = std::env::args().skip(2);
    let tray_pid = args.next().and_then(|a| a.parse::<u32>().ok());
    let tray_hwnd = args
        .next()
        .and_then(|a| a.parse::<isize>().ok())
        .unwrap_or(0);
    if let Some(pid) = tray_pid {
        exit_with(pid);
    }
    let Some(status) = SharedStatus::create() else {
        return;
    };
    let config = Config::load();

    status.set(&Status::Starting(
        "Getting the NPU ready (the first time takes about 20 seconds)…".into(),
    ));
    let mut session = match npu_session(&config.away_model_path()) {
        Ok(s) => s,
        Err(e) => {
            // Stay up showing why; the tray app ends us when it's not wanted.
            status.set(&Status::Broken(e));
            loop {
                std::thread::sleep(Duration::from_secs(3600));
            }
        }
    };

    let mut rule = Rule::new(Duration::from_secs(u64::from(config.away_lock_secs.max(5))));
    let mut nobody_since: Option<Instant> = None;
    loop {
        status.set(&Status::Starting("Starting the camera…".into()));
        let mut camera = match Camera::open() {
            Ok(c) => c,
            Err(e) => {
                status.set(&Status::CantTell(e));
                rule.reset();
                std::thread::sleep(Duration::from_secs(5));
                continue;
            }
        };
        let mut last_check = Instant::now();
        loop {
            // Read every picture so the one checked is the newest, but only
            // turn one into colours and check it about once a second.
            let due = last_check.elapsed() >= Duration::from_secs(1);
            let picture = match camera.next(due) {
                Ok(None) => continue,
                Ok(Some(p)) => Ok(p),
                Err(e) => Err(e),
            };
            let step = last_check.elapsed().min(MAX_STEP);
            last_check = Instant::now();
            let (seen, shown) = match picture {
                Err(e) => (Seen::CantTell, Status::CantTell(e)),
                Ok((w, h, rgb)) => look(&mut session, &rgb, w, h),
            };
            // The picture is gone by here.
            let idle = input_idle();
            if rule.check(seen, step, idle) {
                unsafe { PostMessageW(tray_hwnd as HWND, WM_AWAY_LOCK, 0, 0) };
            }
            nobody_since = match seen {
                Seen::Nobody => nobody_since.or(Some(Instant::now())),
                _ => None,
            };
            let shown = match (&shown, nobody_since) {
                (Status::CantSeeYou(_), Some(t)) => {
                    Status::CantSeeYou(t.elapsed().as_secs() as u32)
                }
                _ => shown,
            };
            status.set(&shown);
            if camera.broken {
                // Reopen it (another app may have let go of it).
                std::thread::sleep(Duration::from_secs(2));
                break;
            }
        }
    }
}

/// One check of one picture.
fn look(session: &mut Session, rgb: &[u8], w: usize, h: usize) -> (Seen, Status) {
    if let Some(why) = away::unusable(rgb) {
        return (Seen::CantTell, Status::CantTell(why.into()));
    }
    match person_score(session, rgb, w, h) {
        Ok(score) if score >= PERSON_MIN => (Seen::Person, Status::SeeYou),
        Ok(_) => (Seen::Nobody, Status::CantSeeYou(0)),
        Err(e) => (
            Seen::CantTell,
            Status::CantTell(format!("the NPU didn't answer ({e})")),
        ),
    }
}

fn person_score(session: &mut Session, rgb: &[u8], w: usize, h: usize) -> Result<f32, String> {
    let input = away::model_input(rgb, w, h);
    let tensor = ort::value::Tensor::from_array(([1usize, away::SIZE, away::SIZE, 3], input))
        .map_err(|e| e.to_string())?;
    let out = session
        .run(ort::inputs![tensor])
        .map_err(|e| e.to_string())?;
    let mut grids = Vec::with_capacity(out.len());
    for i in 0..out.len() {
        let (_, data) = out[i]
            .try_extract_tensor::<f32>()
            .map_err(|e| e.to_string())?;
        grids.push(data);
    }
    Ok(away::person_score(grids))
}

/// Time since the last keyboard or mouse input, in this session.
fn input_idle() -> Duration {
    use windows_sys::Win32::System::SystemInformation::GetTickCount;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
    let mut info = LASTINPUTINFO {
        cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32,
        dwTime: 0,
    };
    if unsafe { GetLastInputInfo(&mut info) } == 0 {
        // Can't tell: treat as "just used", which never locks.
        return Duration::ZERO;
    }
    Duration::from_millis(u64::from(
        unsafe { GetTickCount() }.wrapping_sub(info.dwTime),
    ))
}

/// End this process when the tray app ends.
fn exit_with(pid: u32) {
    use windows_sys::Win32::System::Threading::{
        OpenProcess, WaitForSingleObject, INFINITE, PROCESS_SYNCHRONIZE,
    };
    let handle = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, pid) };
    if handle.is_null() {
        std::process::exit(0);
    }
    let handle = handle as isize;
    std::thread::spawn(move || unsafe {
        WaitForSingleObject(handle as HANDLE, INFINITE);
        std::process::exit(0);
    });
}

// ---- the NPU, through AMD's Ryzen AI Software ------------------------------
//
// The same set-up as Toast's, which runs on this laptop: AMD's own build of
// ONNX Runtime with the Vitis AI provider, loaded from where the toolkit is
// installed (nothing of AMD's is shipped with Show Lock).

/// The folder holding AMD's `onnxruntime.dll` (`SHOW_LOCK_RYZEN_AI` moves it).
fn deployment() -> PathBuf {
    std::env::var_os("SHOW_LOCK_RYZEN_AI")
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(TOOLKIT).join("deployment"))
}

/// The Phoenix NPU's overlay. Ryzen AI 1.9 doesn't install this file, but
/// its path must still be given: without it the model is compiled for the
/// newer Strix NPU and every run times out.
fn xclbin() -> PathBuf {
    let rel = Path::new("voe-4.0-win_amd64")
        .join("xclbins")
        .join("phoenix")
        .join("4x4.xclbin");
    let candidates = [
        Path::new(r"C:\Program Files\RyzenAI\ryzen-ai-1.9.0").join(&rel),
        Path::new(TOOLKIT).join(&rel),
    ];
    candidates
        .iter()
        .find(|p| p.exists())
        .cloned()
        .unwrap_or_else(|| candidates[1].clone())
}

fn environment() -> Result<Environment, String> {
    let dir = deployment();
    let lib = dir.join("onnxruntime.dll");
    if !lib.exists() {
        return Err(format!(
            "AMD's Ryzen AI Software isn't installed (no {}).",
            lib.display()
        ));
    }
    // The Vitis AI provider loads the rest of AMD's DLLs by name, from there.
    let path = std::env::var_os("PATH").unwrap_or_default();
    let mut all = vec![dir];
    all.extend(std::env::split_paths(&path));
    if let Ok(p) = std::env::join_paths(all) {
        // SAFETY: done before any other thread of ours reads the environment.
        unsafe { std::env::set_var("PATH", p) };
    }
    ort::init_from(&lib)
        .map_err(|e| format!("couldn't load AMD's ONNX Runtime ({e})"))?
        .with_name("show-lock")
        .build()
        .map_err(|e| e.to_string())
}

fn npu_session(model_path: &Path) -> Result<Session, String> {
    let model = std::fs::read(model_path).map_err(|_| {
        format!(
            "the model file is missing. Copy yolox-s-int8.onnx to {}",
            model_path.display()
        )
    })?;
    let env = environment()?;
    let cache = Config::folder().join("npu-cache");
    let _ = std::fs::create_dir_all(&cache);
    let key = cache_key(&model);
    let ep = vitis::Vitis::default()
        .with_target(vitis::Target::X1)
        .with_xclbin(xclbin().display())
        .with_cache_dir(cache.display())
        .with_cache_key(&key)
        .with_cache_in_memory(false)
        .with_arbitrary_config("xlnx_enable_py3_round", "0")
        .build()
        .error_on_failure();
    let session = Session::builder(&env)
        .and_then(|b| b.with_execution_providers([ep]).map_err(Into::into))
        .and_then(|mut b| b.commit_from_memory(&model))
        .map_err(|e| format!("the NPU wouldn't take the model ({e})"))?;
    check_overlay(&cache.join(&key))?;
    // The environment must outlive the session.
    std::mem::forget(env);
    Ok(session)
}

/// The cache name: the model and the toolkit it was compiled by, so a new
/// model or toolkit compiles afresh.
fn cache_key(model: &[u8]) -> String {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    model.hash(&mut h);
    for f in ["onnxruntime.dll", "onnxruntime_vitisai_ep.dll"] {
        if let Ok(m) = std::fs::metadata(deployment().join(f)) {
            m.len().hash(&mut h);
            m.modified().ok().hash(&mut h);
        }
    }
    format!("yolox-{:016x}", h.finish())
}

/// A model compiled for the Strix NPU (AIE2P) times out on every run on
/// Phoenix; its compiled file's name says which it was made for.
fn check_overlay(dir: &Path) -> Result<(), String> {
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else if let Some(n) = p.file_name().and_then(|n| n.to_str()) {
                if n.starts_with("compiled.") && n.contains("AIE2P") {
                    return Err(format!(
                        "the model was compiled for the wrong NPU ({n}). Delete {} and try again.",
                        dir.display()
                    ));
                }
            }
        }
    }
    Ok(())
}

// ---- the camera --------------------------------------------------------------

struct Camera {
    cam: nokhwa::Camera,
    /// Set when reading failed; the caller reopens it.
    broken: bool,
}

impl Camera {
    fn open() -> Result<Camera, String> {
        use nokhwa::pixel_format::RgbFormat;
        use nokhwa::utils::{
            CameraFormat, CameraIndex, FrameFormat, RequestedFormat, RequestedFormatType,
            Resolution,
        };
        // Small pictures are plenty. Ask several ways and keep the first
        // the camera accepts (as Toast does: nokhwa's "closest" match only
        // works for sizes the camera has exactly).
        let close =
            |w, h, f| RequestedFormatType::Closest(CameraFormat::new(Resolution::new(w, h), f, 30));
        let asks = [
            close(640, 480, FrameFormat::YUYV),
            close(640, 480, FrameFormat::NV12),
            close(640, 480, FrameFormat::MJPEG),
            close(1280, 720, FrameFormat::YUYV),
            close(1280, 720, FrameFormat::NV12),
            close(1280, 720, FrameFormat::MJPEG),
            RequestedFormatType::None,
        ];
        let mut last = String::new();
        for ask in asks {
            match nokhwa::Camera::new(
                CameraIndex::Index(0),
                RequestedFormat::new::<RgbFormat>(ask),
            ) {
                Ok(mut cam) => match cam.open_stream() {
                    Ok(()) => return Ok(Camera { cam, broken: false }),
                    Err(e) => last = e.to_string(),
                },
                Err(e) => last = e.to_string(),
            }
        }
        Err(trouble(&last))
    }

    /// Waits for the next picture; with `convert`, returns it as (width,
    /// height, RGB).
    #[allow(clippy::type_complexity)]
    fn next(&mut self, convert: bool) -> Result<Option<(usize, usize, Vec<u8>)>, String> {
        use nokhwa::utils::FrameFormat;
        let f = self.cam.frame().map_err(|e| {
            self.broken = true;
            trouble(&e.to_string())
        })?;
        if !convert {
            return Ok(None);
        }
        let r = f.resolution();
        let (w, h) = (r.width() as usize, r.height() as usize);
        let b = f.buffer();
        let n = w * h;
        if f.source_frame_format() == FrameFormat::MJPEG {
            return from_mjpeg(b)
                .map(Some)
                .ok_or_else(|| "a camera picture couldn't be read".to_string());
        }
        let rgb = match f.source_frame_format() {
            FrameFormat::YUYV => from_yuyv(b, n),
            FrameFormat::NV12 => from_nv12(b, w, h),
            FrameFormat::MJPEG => None,
            FrameFormat::RAWRGB => b.get(..n * 3).map(<[u8]>::to_vec),
            FrameFormat::RAWBGR => b.get(..n * 3).map(|b| {
                b.as_chunks::<3>()
                    .0
                    .iter()
                    .flat_map(|p| [p[2], p[1], p[0]])
                    .collect()
            }),
            FrameFormat::GRAY => b
                .get(..n)
                .map(|b| b.iter().flat_map(|&g| [g, g, g]).collect()),
        };
        rgb.map(|rgb| Some((w, h, rgb))).ok_or_else(|| {
            format!(
                "the camera's pictures ({:?}, {w} x {h}) can't be read",
                f.source_frame_format()
            )
        })
    }
}

impl Drop for Camera {
    fn drop(&mut self) {
        let _ = self.cam.stop_stream();
    }
}

/// What went wrong with the camera, in words.
fn trouble(e: &str) -> String {
    let l = e.to_lowercase();
    if l.contains("not found") || l.contains("no camera") || l.contains("index") {
        "no camera found".into()
    } else if l.contains("denied") || l.contains("permission") || l.contains("access") {
        "the camera is blocked (Windows Settings > Privacy > Camera: let desktop apps use it)"
            .into()
    } else if l.contains("busy") || l.contains("in use") || l.contains("resource") {
        "the camera is in use by another app".into()
    } else {
        format!("the camera isn't working ({e})")
    }
}

fn yuv(y: i32, u: i32, v: i32) -> [u8; 3] {
    // BT.601, the cameras' usual.
    let c = y - 16;
    let (d, e) = (u - 128, v - 128);
    let cl = |x: i32| (x >> 8).clamp(0, 255) as u8;
    [
        cl(298 * c + 409 * e + 128),
        cl(298 * c - 100 * d - 208 * e + 128),
        cl(298 * c + 516 * d + 128),
    ]
}

fn from_yuyv(b: &[u8], n: usize) -> Option<Vec<u8>> {
    let b = b.get(..n * 2)?;
    let mut out = Vec::with_capacity(n * 3);
    for q in b.as_chunks::<4>().0 {
        let (y0, u, y1, v) = (q[0].into(), q[1].into(), q[2].into(), q[3].into());
        out.extend_from_slice(&yuv(y0, u, v));
        out.extend_from_slice(&yuv(y1, u, v));
    }
    Some(out)
}

fn from_nv12(b: &[u8], w: usize, h: usize) -> Option<Vec<u8>> {
    let b = b.get(..w * h * 3 / 2)?;
    let (ys, uv) = b.split_at(w * h);
    let mut out = Vec::with_capacity(w * h * 3);
    for y in 0..h {
        for x in 0..w {
            let k = (y / 2) * w + (x & !1);
            out.extend_from_slice(&yuv(ys[y * w + x].into(), uv[k].into(), uv[k + 1].into()));
        }
    }
    Some(out)
}

/// MJPEG (a JPEG each picture); the size comes from the JPEG itself.
fn from_mjpeg(b: &[u8]) -> Option<(usize, usize, Vec<u8>)> {
    let img = image::load_from_memory_with_format(b, image::ImageFormat::Jpeg)
        .ok()?
        .into_rgb8();
    Some((img.width() as usize, img.height() as usize, img.into_raw()))
}

// ---- status shared with the tray app and the settings window ------------------

struct SharedStatus {
    view: *mut u8,
}

impl SharedStatus {
    fn create() -> Option<SharedStatus> {
        let name = wide(STATUS_NAME);
        unsafe {
            let h = CreateFileMappingW(
                INVALID_HANDLE_VALUE,
                std::ptr::null(),
                PAGE_READWRITE,
                0,
                STATUS_BYTES as u32,
                name.as_ptr(),
            );
            if h.is_null() {
                return None;
            }
            // The handle stays open for the life of this process.
            let view = MapViewOfFile(h, FILE_MAP_ALL_ACCESS, 0, 0, STATUS_BYTES);
            (!view.Value.is_null()).then(|| SharedStatus {
                view: view.Value.cast(),
            })
        }
    }

    fn set(&self, status: &Status) {
        let bytes = status.encode();
        unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), self.view, STATUS_BYTES) };
    }
}

/// What the watcher last said, if one is running.
pub fn read_status() -> Option<Status> {
    let name = wide(STATUS_NAME);
    unsafe {
        let h = OpenFileMappingW(FILE_MAP_READ, 0, name.as_ptr());
        if h.is_null() {
            return None;
        }
        let view = MapViewOfFile(h, FILE_MAP_READ, 0, 0, STATUS_BYTES);
        let mut out = None;
        if !view.Value.is_null() {
            let src = view.Value.cast::<u8>();
            // Read twice and keep it only if both agree (it may be mid-write).
            for _ in 0..3 {
                let mut a = [0u8; STATUS_BYTES];
                let mut b = [0u8; STATUS_BYTES];
                std::ptr::copy_nonoverlapping(src, a.as_mut_ptr(), STATUS_BYTES);
                std::ptr::copy_nonoverlapping(src, b.as_mut_ptr(), STATUS_BYTES);
                if a == b {
                    out = Status::decode(&a);
                    break;
                }
            }
            UnmapViewOfFile(MEMORY_MAPPED_VIEW_ADDRESS { Value: view.Value });
        }
        CloseHandle(h);
        out
    }
}
