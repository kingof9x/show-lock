//! A test aid: while locked, write down every window on the main screen,
//! once a second, to `lock-windows-log.txt` next to the settings, so a window
//! hiding under the lock screen can be named after unlocking.
//!
//! It also saves a few pictures of what is under the lock screen (the lock
//! screen itself is left out of them) to `lock-shots\`, at the times in
//! [`SHOTS_AT`]. All of it stays on this PC and is started afresh at every
//! lock. Remove once the white blob is solved.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{CloseHandle, HWND, LPARAM, RECT};
use windows_sys::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
use windows_sys::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetClassNameW, GetWindowLongW, GetWindowRect, GetWindowTextW,
    GetWindowThreadProcessId, IsWindowVisible, GWL_EXSTYLE, WS_EX_LAYERED, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT,
};

/// How long to keep watching after locking.
const WATCH_FOR: Duration = Duration::from_secs(120);
/// Seconds after locking at which to save a picture of the screen.
const SHOTS_AT: [u64; 6] = [3, 10, 15, 20, 30, 60];

#[derive(Clone)]
struct Win {
    /// Place from the top (0 = frontmost).
    z: usize,
    rect: RECT,
    class: String,
    title: String,
    program: String,
    flags: String,
}

fn same_rect(a: &RECT, b: &RECT) -> bool {
    (a.left, a.top, a.right, a.bottom) == (b.left, b.top, b.right, b.bottom)
}

/// Start watching. `primary` is the main screen; `ours` is the lock screen.
pub fn start(primary: RECT, ours: isize) {
    let path = crate::config::Config::folder().join("lock-windows-log.txt");
    let shots = crate::config::Config::folder().join("lock-shots");
    let _ = std::fs::remove_dir_all(&shots);
    let _ = std::fs::create_dir_all(&shots);
    // Leave the lock screen out of screen pictures, so they show what's
    // underneath (the live background does this too).
    unsafe {
        windows_sys::Win32::UI::WindowsAndMessaging::SetWindowDisplayAffinity(ours as _, 0x11)
    };
    std::thread::spawn(move || {
        let mut next_shot = 0;
        let started = Instant::now();
        let mut log = String::new();
        let _ = writeln!(
            log,
            "Show Lock: windows on the main screen while locked.\nMain screen: {}\nLock screen window: {:#x}\n\"above\"/\"below\" = in front of or behind the lock screen.\n",
            fmt_rect(&primary),
            ours
        );
        let mut seen: HashMap<isize, Win> = HashMap::new();
        while started.elapsed() < WATCH_FOR {
            let t = started.elapsed().as_secs_f32();
            let now = windows_on(&primary);
            let our_z = now.iter().find(|(h, _)| *h == ours).map(|(_, w)| w.z);
            let side = |w: &Win| match our_z {
                Some(z) if w.z < z => "above",
                Some(z) if w.z > z => "below",
                Some(_) => "LOCK SCREEN",
                None => "?",
            };
            for (h, w) in &now {
                match seen.get(h) {
                    None => {
                        let _ = writeln!(log, "{t:6.1}s  NEW   {:#x} {} {}", h, side(w), describe(w));
                    }
                    Some(old) if !same_rect(&old.rect, &w.rect) || old.title != w.title => {
                        let _ = writeln!(log, "{t:6.1}s  MOVED {:#x} {} {}", h, side(w), describe(w));
                    }
                    _ => {}
                }
            }
            let current: HashMap<isize, Win> = now.into_iter().collect();
            for (h, w) in &seen {
                if !current.contains_key(h) {
                    let _ = writeln!(log, "{t:6.1}s  GONE  {:#x} {}", h, describe(w));
                }
            }
            seen = current;
            if next_shot < SHOTS_AT.len() && started.elapsed().as_secs() >= SHOTS_AT[next_shot] {
                let name = format!("after-{:02}s.jpg", SHOTS_AT[next_shot]);
                let saved = save_shot(&shots.join(&name));
                let _ = writeln!(
                    log,
                    "{t:6.1}s  PICTURE lock-shots\\{name}{}",
                    if saved { "" } else { " (failed)" }
                );
                next_shot += 1;
            }
            let _ = std::fs::write(&path, &log);
            std::thread::sleep(Duration::from_secs(1));
        }
        let _ = writeln!(log, "\n(stopped watching after {} s)", WATCH_FOR.as_secs());
        let _ = std::fs::write(&path, &log);
    });
}

fn fmt_rect(r: &RECT) -> String {
    format!(
        "x {}..{}, y {}..{} ({}x{})",
        r.left,
        r.right,
        r.top,
        r.bottom,
        r.right - r.left,
        r.bottom - r.top
    )
}

fn describe(w: &Win) -> String {
    format!(
        "[{}] {} class=\"{}\" title=\"{}\" {}",
        w.program,
        fmt_rect(&w.rect),
        w.class,
        w.title,
        w.flags
    )
}

/// Visible, uncloaked top-level windows that touch the main screen, front
/// to back.
fn windows_on(primary: &RECT) -> Vec<(isize, Win)> {
    unsafe extern "system" fn each(h: HWND, data: LPARAM) -> i32 {
        let list = unsafe { &mut *(data as *mut Vec<HWND>) };
        list.push(h);
        1
    }
    let mut all: Vec<HWND> = Vec::new();
    unsafe { EnumWindows(Some(each), &mut all as *mut _ as LPARAM) };
    let mut out = Vec::new();
    for (z, h) in all.into_iter().enumerate() {
        unsafe {
            if IsWindowVisible(h) == 0 {
                continue;
            }
            let mut cloaked = 0u32;
            if DwmGetWindowAttribute(h, DWMWA_CLOAKED as u32, (&mut cloaked as *mut u32).cast(), 4) == 0
                && cloaked != 0
            {
                continue;
            }
            let mut r: RECT = std::mem::zeroed();
            if GetWindowRect(h, &mut r) == 0 || r.right <= r.left || r.bottom <= r.top {
                continue;
            }
            let touches = r.left < primary.right
                && r.right > primary.left
                && r.top < primary.bottom
                && r.bottom > primary.top;
            if !touches {
                continue;
            }
            let ex = GetWindowLongW(h, GWL_EXSTYLE) as u32;
            let mut flags = Vec::new();
            for (bit, name) in [
                (WS_EX_TOPMOST, "topmost"),
                (WS_EX_TOOLWINDOW, "tool"),
                (WS_EX_LAYERED, "layered"),
                (WS_EX_TRANSPARENT, "click-through"),
                (WS_EX_NOACTIVATE, "no-activate"),
            ] {
                if ex & bit != 0 {
                    flags.push(name);
                }
            }
            out.push((
                h as isize,
                Win {
                    z,
                    rect: r,
                    class: text(|b| GetClassNameW(h, b.as_mut_ptr(), b.len() as i32)),
                    title: text(|b| GetWindowTextW(h, b.as_mut_ptr(), b.len() as i32)),
                    program: program(h),
                    flags: flags.join(","),
                },
            ));
        }
    }
    out
}

fn text(get: impl FnOnce(&mut [u16]) -> i32) -> String {
    let mut buf = [0u16; 256];
    let n = get(&mut buf).clamp(0, buf.len() as i32) as usize;
    String::from_utf16_lossy(&buf[..n])
}

fn program(h: HWND) -> String {
    unsafe {
        let mut pid = 0u32;
        GetWindowThreadProcessId(h, &mut pid);
        let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if p.is_null() {
            return format!("pid {pid}");
        }
        let mut buf = [0u16; 512];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(p, PROCESS_NAME_WIN32, buf.as_mut_ptr(), &mut len);
        CloseHandle(p);
        if ok == 0 {
            return format!("pid {pid}");
        }
        let full = String::from_utf16_lossy(&buf[..len as usize]);
        let name = full.rsplit('\\').next().unwrap_or(&full).to_string();
        format!("{name}, pid {pid}")
    }
}

/// A JPEG of the main screen (without the lock screen) at `path`.
fn save_shot(path: &std::path::Path) -> bool {
    let Some(shot) = super::capture::primary_small(1920) else {
        return false;
    };
    let rgb: Vec<u8> = shot
        .bgra
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|p| [p[2], p[1], p[0]])
        .collect();
    let Ok(file) = std::fs::File::create(path) else {
        return false;
    };
    image::codecs::jpeg::JpegEncoder::new_with_quality(std::io::BufWriter::new(file), 85)
        .encode(
            &rgb,
            shot.width as u32,
            shot.height as u32,
            image::ExtendedColorType::Rgb8,
        )
        .is_ok()
}
