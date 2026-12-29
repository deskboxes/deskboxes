//! The time everything that moves is drawn for: that of the screen's refresh a frame belongs to, the same for all of
//! the frame. By the moment each thing happened to be drawn, up to 3 ms apart from frame to frame, the steps of a
//! motion were of 16 pixels and then of 6 where they should have been of 11: all of 144 frames a second were there
//! and it looked like fewer.

use std::cell::Cell;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// The screen's refreshes as the frame clock hears of them, evenly spaced.
#[derive(Clone, Copy, Debug, Default)]
struct Ticks {
    last: Option<Instant>,
}

impl Ticks {
    /// The wait for a refresh ended at `at`, one every `period`. (The thread that waits wakes up a little late, and
    /// sometimes more: it is taken to be when the last ones say, going over to what is heard slowly.)
    fn tick(&mut self, at: Instant, period: Duration) -> Instant {
        let p = period.as_secs_f64();
        let even = self.last.filter(|l| at.saturating_duration_since(*l) < Duration::from_millis(200)).and_then(|l| {
            let gone = at.saturating_duration_since(l).as_secs_f64();
            let n = (gone / p).round().max(1.0);
            let off = gone - n * p;
            (off.abs() < 0.45 * p).then(|| l + Duration::from_secs_f64((n * p + off * 0.1).max(0.0)))
        });
        let t = even.unwrap_or(at);
        self.last = Some(t);
        t
    }
}

static TICKS: Mutex<Ticks> = Mutex::new(Ticks { last: None });

/// (The frame clock's thread.)
pub fn tick(hz: u32) {
    TICKS.lock().unwrap_or_else(|e| e.into_inner()).tick(Instant::now(), Duration::from_secs_f64(1.0 / f64::from(hz.clamp(20, 1000))));
}

thread_local! {
    static FRAME: Cell<Option<Instant>> = const { Cell::new(None) };
    static LAST: Cell<Option<Instant>> = const { Cell::new(None) };
}

/// While it is there, `now` is the time of the frame that is being drawn.
pub struct Frame(Option<Instant>);

/// A frame begins.
pub fn frame() -> Frame {
    let now = Instant::now();
    let tick = TICKS.lock().unwrap_or_else(|e| e.into_inner()).last;
    // (Nothing has moved for a while: the clock stands still, and this is the first frame.)
    let at = tick.filter(|t| now.saturating_duration_since(*t) < Duration::from_millis(40)).unwrap_or(now);
    let at = LAST.get().map_or(at, |l| at.max(l));
    LAST.set(Some(at));
    Frame(FRAME.replace(Some(at)))
}

impl Drop for Frame {
    fn drop(&mut self) {
        FRAME.set(self.0);
    }
}

/// Now; within a frame, the time of the frame.
pub fn now() -> Instant {
    FRAME.get().unwrap_or_else(Instant::now)
}

/// How long ago something was, by `now`.
pub trait Gone {
    /// In seconds.
    fn gone(&self) -> f32;
}

impl Gone for Instant {
    fn gone(&self) -> f32 {
        now().saturating_duration_since(*self).as_secs_f32()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_are_evenly_spaced_however_late_the_clock_hears() {
        let (p, start) = (Duration::from_secs_f64(1.0 / 144.0), Instant::now());
        let mut t = Ticks::default();
        // Up to 2 ms late, and one refresh of twenty not heard at all.
        let late = |i: u32| Duration::from_micros(u64::from(i * 7919 % 2000));
        let (mut was, mut steps) = (t.tick(start, p), vec![]);
        for i in (1..600u32).filter(|i| i % 20 != 0) {
            let now = t.tick(start + p * i + late(i), p);
            let n = ((now - was).as_secs_f64() / p.as_secs_f64()).round();
            steps.push((now - was).as_secs_f64() * 1000.0 / n - p.as_secs_f64() * 1000.0);
            // Never far from the real refresh.
            assert!((now - start).as_secs_f64() - (p * i).as_secs_f64() < 0.0025);
            was = now;
        }
        assert!(steps[20..].iter().all(|s| s.abs() < 0.25), "{steps:?}");
        // After a rest it begins anew.
        let later = was + Duration::from_secs(3);
        assert_eq!(t.tick(later, p), later);
    }

    #[test]
    fn a_frame_has_one_time() {
        let before = Instant::now();
        let f = frame();
        let a = now();
        std::thread::sleep(Duration::from_millis(3));
        assert_eq!(a, now());
        assert!(a >= before - Duration::from_millis(40));
        // What happened after its beginning has not begun yet in it.
        assert_eq!(Instant::now().gone(), 0.0);
        drop(f);
        assert!(now() > a && before.gone() > 0.002);
        // The next is no earlier.
        let _f = frame();
        assert!(now() >= a);
    }
}
