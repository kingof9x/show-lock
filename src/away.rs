//! "Lock when I walk away": the parts that don't need a camera or an NPU,
//! so they can be tested anywhere. The Windows side is `win::away`.
//!
//! Safety rules this module enforces:
//! - the camera can only ever cause a lock (nothing here unlocks);
//! - "can't tell" never locks, and resets the count, so only an unbroken run
//!   of confirmed "nobody there" can lock;
//! - the keyboard and mouse must also have been idle for the whole time.

// Only the settings window's status line uses this off Windows.
#![cfg_attr(not(windows), allow(dead_code))]

use std::time::Duration;

/// What one camera check found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Seen {
    Person,
    Nobody,
    /// Camera covered, too dark, missing, busy; NPU failing or still
    /// getting ready. Never locks.
    CantTell,
}

/// Decides when to lock. Feed it every check, with how long it has been
/// since the last keyboard or mouse input.
#[derive(Debug)]
pub struct Rule {
    away: Duration,
    /// How long nobody has been seen, without a break.
    nobody_for: Duration,
}

impl Rule {
    pub fn new(away: Duration) -> Self {
        Self {
            away,
            nobody_for: Duration::ZERO,
        }
    }

    /// One check. `since_last` is the time since the previous check;
    /// `idle` the time since the last keyboard or mouse input. True means
    /// lock now (the count then starts again).
    pub fn check(&mut self, seen: Seen, since_last: Duration, idle: Duration) -> bool {
        match seen {
            Seen::Nobody => self.nobody_for += since_last,
            Seen::Person | Seen::CantTell => self.nobody_for = Duration::ZERO,
        }
        let lock = seen == Seen::Nobody && self.nobody_for >= self.away && idle >= self.away;
        if lock {
            self.nobody_for = Duration::ZERO;
        }
        lock
    }

    /// Start counting again (after a lock, or when watching resumes).
    pub fn reset(&mut self) {
        self.nobody_for = Duration::ZERO;
    }
}

// ---- the model: AMD's 8-bit YOLOX-S ---------------------------------------

/// The model's picture is SIZE x SIZE.
pub const SIZE: usize = 640;
/// Each grid cell has 85 numbers: box (4), "something there" (1), then
/// one per class; class 0 is "person".
pub const CELL: usize = 85;
/// A person score at or above this counts as someone there (the proof of
/// concept's threshold).
pub const PERSON_MIN: f32 = 0.35;

fn sigmoid(x: f32) -> f32 {
    1.0 / (1.0 + (-x).exp())
}

/// The best person score in the model's output grids (each a flat list of
/// cells of 85 numbers). 0 if there are none.
pub fn person_score<'a>(grids: impl IntoIterator<Item = &'a [f32]>) -> f32 {
    let mut best = 0.0f32;
    for grid in grids {
        for cell in grid.as_chunks::<CELL>().0 {
            // Cheap early out: sigmoid is increasing, so a low "something
            // there" score can't make a high person score.
            if cell[4] < -4.0 {
                continue;
            }
            best = best.max(sigmoid(cell[4]) * sigmoid(cell[5]));
        }
    }
    best
}

/// An RGB camera picture as the model wants it: scaled to fit, placed
/// top-left, the rest grey (114); height-width-colour, colour order
/// blue-green-red, values 0 to 255.
pub fn model_input(rgb: &[u8], w: usize, h: usize) -> Vec<f32> {
    let mut out = vec![114.0f32; SIZE * SIZE * 3];
    if w == 0 || h == 0 || rgb.len() < w * h * 3 {
        return out;
    }
    let ratio = (SIZE as f32 / w as f32).min(SIZE as f32 / h as f32);
    let (rw, rh) = (
        ((w as f32 * ratio) as usize).clamp(1, SIZE),
        ((h as f32 * ratio) as usize).clamp(1, SIZE),
    );
    for y in 0..rh {
        // Nearest pixel is plenty for "is there a person".
        let sy = ((y as f32 + 0.5) / ratio) as usize;
        let sy = sy.min(h - 1);
        for x in 0..rw {
            let sx = (((x as f32 + 0.5) / ratio) as usize).min(w - 1);
            let s = (sy * w + sx) * 3;
            let d = (y * SIZE + x) * 3;
            out[d] = f32::from(rgb[s + 2]);
            out[d + 1] = f32::from(rgb[s + 1]);
            out[d + 2] = f32::from(rgb[s]);
        }
    }
    out
}

/// Why a picture can't be trusted to say "nobody", if it can't: a covered
/// lens or a dark room looks like an empty room to the model, and must
/// never lock the laptop mid-show.
pub fn unusable(rgb: &[u8]) -> Option<&'static str> {
    let n = rgb.len() / 3;
    if n == 0 {
        return Some("the camera gave an empty picture");
    }
    let (mut sum, mut sq) = (0f64, 0f64);
    // Every 7th pixel is plenty.
    let mut count = 0f64;
    for p in rgb.as_chunks::<3>().0.iter().step_by(7) {
        let l = 0.299 * f64::from(p[0]) + 0.587 * f64::from(p[1]) + 0.114 * f64::from(p[2]);
        sum += l;
        sq += l * l;
        count += 1.0;
    }
    let mean = sum / count;
    let spread = (sq / count - mean * mean).max(0.0).sqrt();
    if mean < 18.0 {
        Some("the camera picture is dark (covered, or the room is dark)")
    } else if spread < 6.0 {
        Some("the camera picture is flat (covered?)")
    } else {
        None
    }
}

// ---- status shared between the watcher, tray and settings ------------------

/// What the watcher is doing, for the tray tip and the settings window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    /// Starting the camera or the NPU (the first time compiles the model).
    Starting(String),
    SeeYou,
    /// Nobody seen, for this many seconds.
    CantSeeYou(u32),
    /// Can't tell right now, and why. Never locks.
    CantTell(String),
    /// The feature can't work on this PC, and why.
    Broken(String),
}

/// Size of the shared status block.
pub const STATUS_BYTES: usize = 512;

impl Status {
    /// One line for people.
    pub fn text(&self) -> String {
        match self {
            Status::Starting(why) => why.clone(),
            Status::SeeYou => "I can see you.".into(),
            Status::CantSeeYou(0) => "I can't see you.".into(),
            Status::CantSeeYou(s) => format!("I can't see you ({s} s)."),
            Status::CantTell(why) => format!("Can't tell: {why}. Won't lock."),
            Status::Broken(why) => format!("Can't work: {why}"),
        }
    }

    /// Fixed-size bytes: kind, seconds (u32 LE), text length (u16 LE), text.
    pub fn encode(&self) -> [u8; STATUS_BYTES] {
        let mut out = [0u8; STATUS_BYTES];
        let (kind, secs, text): (u8, u32, &str) = match self {
            Status::Starting(t) => (1, 0, t),
            Status::SeeYou => (2, 0, ""),
            Status::CantSeeYou(s) => (3, *s, ""),
            Status::CantTell(t) => (4, 0, t),
            Status::Broken(t) => (5, 0, t),
        };
        let max = STATUS_BYTES - 7;
        let mut len = text.len().min(max);
        while !text.is_char_boundary(len) {
            len -= 1;
        }
        out[0] = kind;
        out[1..5].copy_from_slice(&secs.to_le_bytes());
        out[5..7].copy_from_slice(&(len as u16).to_le_bytes());
        out[7..7 + len].copy_from_slice(&text.as_bytes()[..len]);
        out
    }

    pub fn decode(b: &[u8]) -> Option<Status> {
        let secs = u32::from_le_bytes(b.get(1..5)?.try_into().ok()?);
        let len = usize::from(u16::from_le_bytes(b.get(5..7)?.try_into().ok()?));
        let text = std::str::from_utf8(b.get(7..7 + len)?).ok()?.to_string();
        Some(match b.first()? {
            1 => Status::Starting(text),
            2 => Status::SeeYou,
            3 => Status::CantSeeYou(secs),
            4 => Status::CantTell(text),
            5 => Status::Broken(text),
            _ => return None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SEC: Duration = Duration::from_secs(1);

    /// Runs a timeline of one check a second; returns the seconds at which
    /// it locked. `idle_from` is when the last input happened.
    fn run(away: u64, timeline: &[Seen], idle_from: u64) -> Vec<u64> {
        let mut rule = Rule::new(Duration::from_secs(away));
        let mut locks = vec![];
        for (t, &seen) in timeline.iter().enumerate() {
            let t = t as u64 + 1;
            let idle = Duration::from_secs(t.saturating_sub(idle_from));
            if rule.check(seen, SEC, idle) {
                locks.push(t);
            }
        }
        locks
    }

    #[test]
    fn locks_after_the_set_time_of_nobody_and_no_input() {
        let mut timeline = vec![Seen::Person; 5];
        timeline.extend(vec![Seen::Nobody; 40]);
        // Nobody from second 6; 30 seconds of nobody at second 35.
        assert_eq!(run(30, &timeline, 0), vec![35]);
    }

    #[test]
    fn never_locks_on_cant_tell() {
        assert!(run(5, &[Seen::CantTell; 100], 0).is_empty());
        // A covered camera after you leave: no lock, however long.
        let mut timeline = vec![Seen::Nobody; 3];
        timeline.extend(vec![Seen::CantTell; 100]);
        assert!(run(5, &timeline, 0).is_empty());
    }

    #[test]
    fn cant_tell_starts_the_count_again() {
        let mut timeline = vec![Seen::Nobody; 4];
        timeline.push(Seen::CantTell);
        timeline.extend(vec![Seen::Nobody; 5]);
        // 4 nobody, a can't-tell, then the full 5 again: second 10.
        assert_eq!(run(5, &timeline, 0), vec![10]);
    }

    #[test]
    fn a_person_starts_the_count_again() {
        let mut timeline = vec![Seen::Nobody; 4];
        timeline.push(Seen::Person);
        timeline.extend(vec![Seen::Nobody; 4]);
        assert!(run(5, &timeline, 0).is_empty());
    }

    #[test]
    fn typing_out_of_view_keeps_it_unlocked() {
        // Nobody seen for a long time, but the keyboard was used at 50 s.
        let locks = run(30, &[Seen::Nobody; 70], 50);
        // Locks only once input has been idle for 30 s too: second 80 is
        // past the end, so no lock in 70 seconds.
        assert!(locks.is_empty());
        let locks = run(30, &[Seen::Nobody; 90], 50);
        assert_eq!(locks, vec![80]);
    }

    #[test]
    fn locks_once_then_counts_afresh() {
        assert_eq!(run(5, &[Seen::Nobody; 12], 0), vec![5, 10]);
        let mut rule = Rule::new(Duration::from_secs(5));
        for _ in 0..4 {
            assert!(!rule.check(Seen::Nobody, SEC, Duration::from_secs(99)));
        }
        rule.reset();
        for _ in 0..4 {
            assert!(!rule.check(Seen::Nobody, SEC, Duration::from_secs(99)));
        }
        assert!(rule.check(Seen::Nobody, SEC, Duration::from_secs(99)));
    }

    /// Three grids (80, 40, 20 across) of the model's output shape, all
    /// "nothing here", with one cell set.
    fn grids(set: Option<(usize, usize, f32, f32)>) -> Vec<Vec<f32>> {
        let mut g: Vec<Vec<f32>> = [80usize, 40, 20]
            .iter()
            .map(|n| {
                let mut v = vec![-8.0f32; n * n * CELL];
                // A busy class that isn't a person, to be ignored.
                for cell in v.as_chunks_mut::<CELL>().0 {
                    cell[5 + 56] = 6.0; // "chair"
                }
                v
            })
            .collect();
        if let Some((grid, cell, obj, person)) = set {
            g[grid][cell * CELL + 4] = obj;
            g[grid][cell * CELL + 5] = person;
        }
        g
    }

    #[test]
    fn person_score_from_model_output() {
        let empty = grids(None);
        let s = person_score(empty.iter().map(|g| g.as_slice()));
        assert!(s < 0.01, "{s}");
        // A confident person in the middle grid.
        let one = grids(Some((1, 700, 3.0, 3.0)));
        let s = person_score(one.iter().map(|g| g.as_slice()));
        assert!((s - sigmoid(3.0) * sigmoid(3.0)).abs() < 1e-6 && s > PERSON_MIN);
        // Something there, but not a person: low.
        let chair = grids(Some((2, 10, 3.0, -5.0)));
        assert!(person_score(chair.iter().map(|g| g.as_slice())) < PERSON_MIN);
        // A faint person: below the threshold.
        let faint = grids(Some((0, 5, -1.0, 0.0)));
        assert!(person_score(faint.iter().map(|g| g.as_slice())) < PERSON_MIN);
    }

    #[test]
    fn model_input_is_letterboxed_bgr() {
        // 4 x 2 picture: left half red, right half blue.
        let mut rgb = vec![];
        for _ in 0..2 {
            for x in 0..4 {
                rgb.extend_from_slice(if x < 2 { &[255, 0, 0] } else { &[0, 0, 255] });
            }
        }
        let inp = model_input(&rgb, 4, 2);
        assert_eq!(inp.len(), SIZE * SIZE * 3);
        // Top-left is red, in blue-green-red order.
        assert_eq!(&inp[0..3], &[0.0, 0.0, 255.0]);
        // Top-right of the scaled picture is blue.
        let d = (SIZE - 1) * 3;
        assert_eq!(&inp[d..d + 3], &[255.0, 0.0, 0.0]);
        // Below the picture (it is 320 high) is grey padding.
        let d = (400 * SIZE) * 3;
        assert_eq!(&inp[d..d + 3], &[114.0, 114.0, 114.0]);
    }

    #[test]
    fn covered_or_dark_pictures_are_unusable() {
        let black = vec![3u8; 64 * 48 * 3];
        assert!(unusable(&black).is_some());
        let grey = vec![128u8; 64 * 48 * 3];
        assert!(unusable(&grey).is_some());
        let room: Vec<u8> = (0..64 * 48 * 3)
            .map(|i| ((i * 37) % 200) as u8 + 20)
            .collect();
        assert!(unusable(&room).is_none());
    }

    #[test]
    fn status_round_trip() {
        for s in [
            Status::Starting("Getting the NPU ready".into()),
            Status::SeeYou,
            Status::CantSeeYou(12),
            Status::CantTell("camera covered".into()),
            Status::Broken("no NPU — é".into()),
        ] {
            assert_eq!(Status::decode(&s.encode()), Some(s));
        }
        assert_eq!(Status::decode(&[0u8; STATUS_BYTES]), None);
        // Overlong text is cut on a character boundary.
        let long = Status::CantTell("é".repeat(400));
        assert!(matches!(
            Status::decode(&long.encode()),
            Some(Status::CantTell(_))
        ));
    }
}
