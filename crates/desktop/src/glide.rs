//! Everything that scrolls glides. A list keeps one `Glide` of how far it is scrolled: it is drawn,
//! and what is under the pointer found, by `shown`; the wheel and the keys count on from `to`.
//! (Never by a row's number: such a list can only jump.)

use crate::beat::Gone;
use crate::app::ease_out;
use std::time::Instant;

#[derive(Clone, Copy, Debug, Default)]
pub struct Glide {
    to: f32,
    /// Where it set out from, when, and how long it takes (s).
    from: Option<(f32, Instant, f32)>,
}

impl Glide {
    /// At `to`, and still.
    pub fn at(to: f32) -> Glide {
        Glide { to, from: None }
    }

    /// Where it goes, or is.
    pub fn to(&self) -> f32 {
        self.to
    }

    /// Where it is now.
    pub fn shown(&self) -> f32 {
        self.shown_at(crate::beat::now())
    }

    fn shown_at(&self, now: Instant) -> f32 {
        match self.from {
            Some((from, t0, s)) if now.saturating_duration_since(t0).as_secs_f32() < s => from + (self.to - from) * ease_out(now.saturating_duration_since(t0).as_secs_f32() / s),
            _ => self.to,
        }
    }

    /// On to `to` from where it is now, in `seconds` (0: at once).
    pub fn go(&mut self, to: f32, seconds: f32) {
        self.go_at(to, seconds, crate::beat::now());
    }

    fn go_at(&mut self, to: f32, seconds: f32, now: Instant) {
        let from = self.shown_at(now);
        if to != self.to || seconds <= 0.0 {
            *self = Glide { to, from: (seconds > 0.0 && from != to).then_some((from, now, seconds)) };
        }
    }

    pub fn moving(&self) -> bool {
        self.from.is_some_and(|(_, t0, s)| t0.gone() < s)
    }
}

/// (Tests: where something is drawn in each frame, while frames are recorded.)
pub fn drawn(what: &str, at: f32) {
    if cfg!(debug_assertions) && std::env::var_os("DBX_FRAMES").is_some() {
        log::info!("FRAME {what} {at:.2}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::SCROLL_S;
    use std::time::Duration;

    /// Where it is in each frame of a screen at `hz`, from `t0` until it stands still.
    fn frames(g: &Glide, t0: Instant, hz: f32) -> Vec<f32> {
        (0..=(SCROLL_S * hz) as u32 + 1).map(|i| g.shown_at(t0 + Duration::from_secs_f32(i as f32 / hz))).collect()
    }

    #[test]
    fn a_notch_glides_a_row_and_stops_right_there() {
        for hz in [60.0, 144.0, 240.0] {
            let t0 = Instant::now();
            let mut g = Glide::default();
            g.go_at(34.0, SCROLL_S, t0);
            let f = frames(&g, t0, hz);
            assert_eq!((f[0], *f.last().unwrap()), (0.0, 34.0));
            assert!(f.windows(2).all(|p| p[1] >= p[0]), "{f:?}");
            // Never half the way in one frame.
            assert!(f.windows(2).all(|p| p[1] - p[0] < 17.0), "{hz}: {f:?}");
        }
    }

    #[test]
    fn another_notch_goes_on_from_where_it_is() {
        let t0 = Instant::now();
        let mid = t0 + Duration::from_millis(50);
        let mut g = Glide::default();
        g.go_at(34.0, SCROLL_S, t0);
        let was = g.shown_at(mid);
        g.go_at(68.0, SCROLL_S, mid);
        assert_eq!(g.shown_at(mid), was);
        // The other way, too.
        g.go_at(0.0, SCROLL_S, mid);
        assert_eq!((g.shown_at(mid), g.to()), (was, 0.0));
        // Asked for where it goes already: it is not begun again.
        let later = mid + Duration::from_millis(100);
        let there = g.shown_at(later);
        g.go_at(0.0, SCROLL_S, later);
        assert_eq!(g.shown_at(later + Duration::from_millis(70)), 0.0);
        assert!(there > 0.0);
    }

    #[test]
    fn turned_off_it_is_there_at_once() {
        let mut g = Glide::at(10.0);
        g.go(50.0, 0.0);
        assert_eq!((g.shown(), g.moving()), (50.0, false));
        // Turned off on the way.
        g.go(90.0, SCROLL_S);
        g.go(90.0, 0.0);
        assert_eq!((g.shown(), g.moving()), (90.0, false));
    }
}
