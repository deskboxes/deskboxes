//! How long everything that moves takes, and how it moves: these four lengths, Windows 11's own, and
//! `app::ease_out`. The same kind of change takes the same time everywhere. No length is chosen beside
//! a widget: there were more than forty of those, of twenty-five lengths, and nothing felt like one app.
//!
//! Apart from these: what goes by something else (the words of a song by the music, a photo giving way to the
//! next, the calendar going out to the year as Windows' does, a box blending into the wallpaper).

/// A shade: what is pointed at, pressed.
pub const QUICK: f32 = 0.083;
/// A change in its place: a list, a tab, a field, a number, scrolling. A tooltip. And whatever goes away.
pub const NORMAL: f32 = 0.167;
/// Something large comes: a panel, a widget, the sidebar.
pub const LARGE: f32 = 0.25;
/// Something goes across the screen.
pub const SCREEN: f32 = 0.333;

/// How stiff the spring is that pulls a box rolling up and all that moves on Glass: half of the way
/// after 0.06 seconds, all but a twentieth after 0.16.
const STIFF: f32 = 30.0;

/// Something on a spring that never swings past its end: off at once, at rest without a jerk, and turned
/// round on its way it goes on from where it is, as fast as it was.
#[derive(Clone, Copy, Debug)]
pub struct Spring {
    pub at: f32,
    speed: f32,
}

impl Spring {
    pub fn resting(at: f32) -> Spring {
        Spring { at, speed: 0.0 }
    }

    /// `dt` seconds on, towards `to`. False: it is there.
    pub fn step(&mut self, to: f32, dt: f32) -> bool {
        // (Exact for any `dt`, however late a frame is.)
        let (d, e) = (self.at - to, (-STIFF * dt).exp());
        let c = self.speed + STIFF * d;
        (self.at, self.speed) = (to + (d + c * dt) * e, (self.speed - STIFF * c * dt) * e);
        let moving = (self.at - to).abs() > 0.002 || self.speed.abs() > 0.05;
        if !moving {
            *self = Spring::resting(to);
        }
        moving
    }
}

/// How the lenses of Glass move (`lens.rs`), as UiUi's do (ktiays, MIT license, THIRD_PARTY_NOTICES.md): how long a swing
/// takes, and how much of it is damped away (1: it never goes past its end).
pub const LENS: (f32, f32) = (0.25, 1.0);
pub const LENS_DOWN: (f32, f32) = (0.4, 1.0);
pub const LENS_OVER: (f32, f32) = (0.4, 0.85);
pub const THUMB_UP: (f32, f32) = (0.27, 0.625);
pub const THUMB_DOWN: (f32, f32) = (0.5, 0.7);
/// Until a thumb is still.
pub const THUMB: f32 = 0.7;

/// Something that swings to its place, a little past it if it is damped less than wholly.
#[derive(Clone, Copy, Debug)]
pub struct Swing {
    pub at: f32,
    speed: f32,
}

impl Swing {
    pub fn resting(at: f32) -> Swing {
        Swing { at, speed: 0.0 }
    }

    /// `dt` seconds on, towards `to`. False: it is there (to a five-hundredth of `size`).
    pub fn step(&mut self, to: f32, (time, damped): (f32, f32), dt: f32, size: f32) -> bool {
        let w = std::f32::consts::TAU / time;
        let (d, v) = (self.at - to, self.speed);
        (self.at, self.speed) = if damped < 1.0 {
            let (e, wd) = ((-damped * w * dt).exp(), w * (1.0 - damped * damped).sqrt());
            let c = (v + damped * w * d) / wd;
            let (sin, cos) = (wd * dt).sin_cos();
            (to + e * (d * cos + c * sin), e * ((c * wd - damped * w * d) * cos - (d * wd + damped * w * c) * sin))
        } else {
            let (e, c) = ((-w * dt).exp(), v + w * d);
            (to + (d + c * dt) * e, (v - w * c * dt) * e)
        };
        let moving = (self.at - to).abs() > size / 500.0 || self.speed.abs() > size / 20.0;
        if !moving {
            *self = Swing::resting(to);
        }
        moving
    }
}

/// The same from 0 to 1 by the clock, `t` seconds in.
pub fn swing(t: f32, how: (f32, f32)) -> f32 {
    let mut s = Swing::resting(0.0);
    s.step(1.0, how, t.max(0.0), 1.0);
    s.at
}

/// The same from 0 to 1 by the clock, `t` of `LARGE` in.
pub fn spring(t: f32) -> f32 {
    let at = |t: f32| 1.0 - (1.0 + STIFF * LARGE * t) * (-STIFF * LARGE * t).exp();
    at(t.clamp(0.0, 1.0)) / at(1.0)
}

/// When `spring` is at `at`.
pub fn spring_when(at: f32) -> f32 {
    let (mut a, mut b) = (0.0, 1.0);
    for _ in 0..24 {
        let mid = (a + b) / 2.0;
        if spring(mid) < at { a = mid } else { b = mid }
    }
    (a + b) / 2.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_spring_is_quick_at_first_and_never_swings_past() {
        for hz in [30.0, 60.0, 144.0, 240.0] {
            let (mut s, mut t, mut was) = (Spring::resting(0.0), 0.0, 0.0);
            while s.step(1.0, 1.0 / hz) {
                t += 1.0 / hz;
                assert!(s.at >= was && s.at <= 1.0, "{hz}: {was} to {}", s.at);
                assert!((spring(t / LARGE) - s.at).abs() < 0.006, "the same by the clock: {} {}", spring(t / LARGE), s.at);
                was = s.at;
            }
            assert_eq!(s.at, 1.0);
            assert!((0.2..0.36).contains(&t), "{hz}: {t}");
        }
        assert!(spring(0.05 / LARGE) > 0.4 && spring(0.16 / LARGE) > 0.94);
        assert_eq!((spring(0.0), spring(1.0)), (0.0, 1.0));
        assert!([0.0, 0.1, 0.5, 0.9, 1.0].iter().all(|v| (spring(spring_when(*v)) - v).abs() < 1e-4));
    }

    #[test]
    fn a_swing_goes_a_little_past_its_end_whatever_the_refresh_rate() {
        for how in [LENS, LENS_DOWN, LENS_OVER, THUMB_UP, THUMB_DOWN] {
            let mut ends = vec![];
            for hz in [30.0, 60.0, 144.0, 240.0] {
                let (mut s, mut t, mut most) = (Swing::resting(0.0), 0.0f32, 0.0f32);
                while s.step(1.0, how, 1.0 / hz, 1.0) {
                    t += 1.0 / hz;
                    most = most.max(s.at);
                    assert!((swing(t, how) - s.at).abs() < 0.004, "{how:?} at {hz}: {} {}", swing(t, how), s.at);
                }
                assert!((if how.1 < 1.0 { 1.001..1.1 } else { 0.9..1.0001 }).contains(&most), "{how:?}: {most}");
                ends.push(t);
            }
            assert!(ends.iter().all(|t| (0.2..0.75).contains(t)), "{how:?}: {ends:?}");
        }
        assert_eq!(swing(0.0, LENS_OVER), 0.0);
    }

    #[test]
    fn turned_round_it_goes_on_without_a_jump() {
        let mut s = Spring::resting(0.0);
        (0..8).for_each(|_| assert!(s.step(1.0, 1.0 / 144.0)));
        let (at, step) = (s.at, { let mut n = s; n.step(1.0, 1.0 / 144.0); n.at - s.at });
        s.step(0.0, 1.0 / 144.0);
        assert!((s.at - at).abs() <= step + 0.001 && s.at > 0.3);
        while s.step(0.0, 1.0 / 144.0) {}
        assert_eq!(s.at, 0.0);
    }

    /// A new animation takes its length from here.
    #[test]
    fn no_length_is_chosen_beside_a_widget() {
        // (By the music, the next photo, Windows' calendar and the wallpaper; the others are waits, not motion.)
        const OWN: [&str; 14] = ["TURN_S", "FAR_S", "LIGHT_S", "LEAVE_S", "ZOOM_S", "SETTLED_S", "OUT_OF_WALL_S", "INTO_WALL_S", "BOUNCE_EXTRA_S", "EDGE_HOLD_S", "FLASH_S", "WHEEL_S", "TOAST_S", "STAY_S"];
        fn look(dir: &std::path::Path, found: &mut Vec<String>) {
            for f in std::fs::read_dir(dir).unwrap().flatten().map(|f| f.path()) {
                if f.is_dir() {
                    look(&f, found);
                } else if f.extension().is_some_and(|e| e == "rs") {
                    let text = std::fs::read_to_string(&f).unwrap();
                    for l in text.lines().filter(|l| l.contains("const ") && l.contains("_S: f32 = ")) {
                        let (name, value) = l.split_once("const ").unwrap().1.split_once(": f32 = ").unwrap();
                        if value.starts_with(|c: char| c.is_ascii_digit()) && !OWN.contains(&name) && !(name == "FADE_S" && f.ends_with("photos.rs")) && !(name == "IN_S" && f.ends_with("weather.rs")) {
                            found.push(format!("{}: {name} = {value}", f.display()));
                        }
                    }
                }
            }
        }
        let mut found = vec![];
        look(std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/src")), &mut found);
        assert!(found.is_empty(), "take one of the four in pace.rs: {found:#?}");
    }
}
