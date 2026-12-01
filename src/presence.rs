//! The walk-away lock's decision rule: when to lock, given what the camera
//! saw and how long the keyboard and mouse have been idle.
//!
//! Safety rules (these are what the tests check):
//! - The camera can only ever cause a lock. It never unlocks, and never
//!   delays or blocks a lock started any other way (this rule is only asked
//!   "lock now?", it is not asked before other locks).
//! - It locks only after `away` of continuous, confirmed "no face" readings
//!   AND no keyboard or mouse input for `away` too.
//! - "Can't tell" (camera missing, busy, covered, or an error) is never
//!   treated as "nobody there": it restarts the count, so a covered lens or
//!   a camera taken by another app can't lock the laptop mid-show.
//! - A gap in readings (the watcher stalled or the PC slept) also restarts
//!   the count, so stale readings never add up to a lock.
//!
//! Pure logic with no camera, so it is tested on any OS.

// Off Windows only the settings window uses it (for its status line).
#![cfg_attr(not(windows), allow(dead_code))]

use std::time::{Duration, Instant};

/// What one camera check found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sight {
    /// A face is in front of the laptop.
    Face,
    /// The camera worked and found no face.
    NoFace,
    /// Camera missing, busy, covered or failed: no information.
    CantTell,
}

/// What the settings window and tray show.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    /// No readings yet.
    Starting,
    /// "I can see you".
    Present,
    /// "I can't see you", for this long so far.
    Away(Duration),
    /// The camera isn't giving answers; the walk-away lock is doing nothing.
    CantTell,
}

#[derive(Debug, Clone)]
pub struct AwayRule {
    away: Duration,
    max_gap: Duration,
    /// Start of the current run of unbroken "no face" readings.
    empty_since: Option<Instant>,
    last_reading: Option<(Instant, Sight)>,
}

impl AwayRule {
    /// Readings further apart than this break the "no face" run.
    pub const DEFAULT_MAX_GAP: Duration = Duration::from_secs(5);

    pub fn new(away: Duration) -> Self {
        Self::with_max_gap(away, Self::DEFAULT_MAX_GAP)
    }

    pub fn with_max_gap(away: Duration, max_gap: Duration) -> Self {
        Self {
            away,
            max_gap,
            empty_since: None,
            last_reading: None,
        }
    }

    /// Forget everything (after a lock, or when the watcher pauses or resumes).
    pub fn reset(&mut self) {
        self.empty_since = None;
        self.last_reading = None;
    }

    /// Record one camera check.
    pub fn observe(&mut self, now: Instant, sight: Sight) {
        let gap = self.last_reading.is_some_and(|(t, _)| self.too_far(t, now));
        self.empty_since = match sight {
            Sight::Face | Sight::CantTell => None,
            Sight::NoFace => match self.empty_since {
                Some(since) if !gap => Some(since),
                _ => Some(now),
            },
        };
        self.last_reading = Some((now, sight));
    }

    /// True when the laptop should lock now. `input_idle` is how long since
    /// the last keyboard or mouse input.
    pub fn should_lock(&self, now: Instant, input_idle: Duration) -> bool {
        let Some(since) = self.empty_since else {
            return false;
        };
        let Some((last, Sight::NoFace)) = self.last_reading else {
            return false;
        };
        !self.too_far(last, now)
            && now.saturating_duration_since(since) >= self.away
            && input_idle >= self.away
    }

    pub fn status(&self, now: Instant) -> Status {
        match self.last_reading {
            None => Status::Starting,
            Some((t, _)) if self.too_far(t, now) => Status::CantTell,
            Some((_, Sight::Face)) => Status::Present,
            Some((_, Sight::CantTell)) => Status::CantTell,
            Some((_, Sight::NoFace)) => Status::Away(
                self.empty_since
                    .map_or(Duration::ZERO, |s| now.saturating_duration_since(s)),
            ),
        }
    }

    fn too_far(&self, earlier: Instant, now: Instant) -> bool {
        now.saturating_duration_since(earlier) > self.max_gap
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AWAY: Duration = Duration::from_secs(30);
    const IDLE: Duration = Duration::from_secs(3600);

    fn s(n: u64) -> Duration {
        Duration::from_secs(n)
    }

    /// Feed one reading per second for `secs` seconds starting at `from`.
    fn feed(rule: &mut AwayRule, t0: Instant, from: u64, secs: u64, sight: Sight) {
        for i in from..from + secs {
            rule.observe(t0 + s(i), sight);
        }
    }

    #[test]
    fn locks_after_away_time_with_no_face_and_no_input() {
        let t0 = Instant::now();
        let mut r = AwayRule::new(AWAY);
        feed(&mut r, t0, 0, 10, Sight::Face);
        // Walks away at 10 s; readings at 10..=39.
        feed(&mut r, t0, 10, 30, Sight::NoFace);
        assert!(!r.should_lock(t0 + s(39), IDLE), "29 s is not enough");
        r.observe(t0 + s(40), Sight::NoFace);
        assert!(r.should_lock(t0 + s(40), IDLE));
    }

    #[test]
    fn never_locks_while_input_is_recent() {
        let t0 = Instant::now();
        let mut r = AwayRule::new(AWAY);
        feed(&mut r, t0, 0, 120, Sight::NoFace);
        // Looking away at the stage but still typing.
        assert!(!r.should_lock(t0 + s(119), s(5)));
        assert!(!r.should_lock(t0 + s(119), s(29)));
        assert!(r.should_lock(t0 + s(119), s(30)));
    }

    #[test]
    fn a_face_restarts_the_count() {
        let t0 = Instant::now();
        let mut r = AwayRule::new(AWAY);
        feed(&mut r, t0, 0, 25, Sight::NoFace);
        r.observe(t0 + s(25), Sight::Face);
        feed(&mut r, t0, 26, 25, Sight::NoFace);
        assert!(!r.should_lock(t0 + s(50), IDLE));
        feed(&mut r, t0, 51, 5, Sight::NoFace);
        assert!(!r.should_lock(t0 + s(55), IDLE), "29 s since the face left");
        r.observe(t0 + s(56), Sight::NoFace);
        assert!(r.should_lock(t0 + s(56), IDLE));
    }

    #[test]
    fn camera_errors_never_lock() {
        let t0 = Instant::now();
        let mut r = AwayRule::new(AWAY);
        feed(&mut r, t0, 0, 600, Sight::CantTell);
        for i in 0..600 {
            assert!(!r.should_lock(t0 + s(i), IDLE));
        }
        assert_eq!(r.status(t0 + s(599)), Status::CantTell);
    }

    #[test]
    fn an_error_breaks_the_no_face_run() {
        let t0 = Instant::now();
        let mut r = AwayRule::new(AWAY);
        // Lens covered for a moment in the middle: the 30 s must start again.
        feed(&mut r, t0, 0, 20, Sight::NoFace);
        r.observe(t0 + s(20), Sight::CantTell);
        feed(&mut r, t0, 21, 29, Sight::NoFace);
        assert!(!r.should_lock(t0 + s(49), IDLE));
        // And an error as the latest reading blocks a lock outright.
        let mut r = AwayRule::new(AWAY);
        feed(&mut r, t0, 0, 60, Sight::NoFace);
        r.observe(t0 + s(60), Sight::CantTell);
        assert!(!r.should_lock(t0 + s(60), IDLE));
    }

    #[test]
    fn stale_readings_never_lock() {
        let t0 = Instant::now();
        let mut r = AwayRule::new(AWAY);
        feed(&mut r, t0, 0, 60, Sight::NoFace);
        assert!(r.should_lock(t0 + s(59), IDLE));
        // Watcher stalled: no new reading for longer than the allowed gap.
        assert!(!r.should_lock(t0 + s(59) + AwayRule::DEFAULT_MAX_GAP + s(1), IDLE));
        assert_eq!(r.status(t0 + s(70)), Status::CantTell);
    }

    #[test]
    fn a_gap_restarts_the_count() {
        let t0 = Instant::now();
        let mut r = AwayRule::new(AWAY);
        // 20 s of "no face", the PC sleeps for an hour, then 20 s more.
        feed(&mut r, t0, 0, 20, Sight::NoFace);
        feed(&mut r, t0, 3600, 20, Sight::NoFace);
        assert!(!r.should_lock(t0 + s(3619), IDLE));
        feed(&mut r, t0, 3620, 11, Sight::NoFace);
        assert!(r.should_lock(t0 + s(3630), IDLE));
    }

    #[test]
    fn nothing_before_the_first_reading() {
        let t0 = Instant::now();
        let r = AwayRule::new(AWAY);
        assert!(!r.should_lock(t0 + s(1000), IDLE));
        assert_eq!(r.status(t0), Status::Starting);
    }

    #[test]
    fn reset_forgets_the_run() {
        let t0 = Instant::now();
        let mut r = AwayRule::new(AWAY);
        feed(&mut r, t0, 0, 60, Sight::NoFace);
        r.reset();
        assert!(!r.should_lock(t0 + s(60), IDLE));
        feed(&mut r, t0, 60, 29, Sight::NoFace);
        assert!(!r.should_lock(t0 + s(88), IDLE));
    }

    #[test]
    fn status_lines() {
        let t0 = Instant::now();
        let mut r = AwayRule::new(AWAY);
        r.observe(t0, Sight::Face);
        assert_eq!(r.status(t0), Status::Present);
        feed(&mut r, t0, 1, 10, Sight::NoFace);
        assert_eq!(r.status(t0 + s(10)), Status::Away(s(9)));
    }
}
