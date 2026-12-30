//! The undo bar: a big change was made, and for a few seconds a card at the bottom of the screen
//! says which and offers to undo it. It slides in and out, a line along its bottom shows the time
//! left, and the pointer on it holds that. It is a part of the frame of its own (`PART`): while it
//! moves only it is made again.

use crate::app::{ease_out, undo_names, App};
use crate::flex::Pressed;
use crate::widgets::{gfx, win, Look};
use deskboxes_core::{Pt, Rect};
use deskboxes_i18n::{t, S};
use deskboxes_render::{self as r, Color, Dc};
use std::time::Instant;
use windows::Win32::Graphics::DirectWrite::IDWriteTextFormat;
use windows::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture};
use windows::Win32::UI::WindowsAndMessaging::{KillTimer, SetTimer};

pub const T_UNDOBAR: usize = 67;
/// Its part of the frame (the widgets' are their ids).
pub const PART: u64 = 1 << 32;
/// How long it stays, s.
const STAY_S: f32 = 8.0;
/// Coming, going, the line filling up again for another change, the button's colors, s.
const IN_S: f32 = crate::pace::LARGE;
const OUT_S: f32 = crate::pace::NORMAL;
const REFILL_S: f32 = crate::pace::NORMAL;
const HOT_S: f32 = crate::pace::QUICK;
const H: f32 = 48.0;
const RADIUS: f32 = 8.0;
const LINE: f32 = 3.0;
/// How clear its Acrylic is (0 to 1).
const CLEAR: f32 = 0.5;

/// What it is made of.
pub fn made(light: bool) -> r::Material {
    r::Material::new(r::Kind::Acrylic, light, None).cleared(Some(CLEAR))
}

/// The bar's state, by the clock it is told.
pub struct UndoBar {
    what: &'static str,
    came: Instant,
    /// Counting since; None: the pointer on it holds it.
    runs: Option<Instant>,
    /// What was left of its time when that began, s.
    left: f32,
    going: Option<Instant>,
    /// The line's length (0..1) when another change took the bar over, and when.
    refill: Option<(f32, Instant)>,
    /// The pointer is on the button; since when (or since when not).
    hot: bool,
    hot_at: Option<Instant>,
    down: bool,
}

impl UndoBar {
    fn new(what: &'static str, now: Instant) -> Self {
        UndoBar { what, came: now, runs: Some(now), left: STAY_S, going: None, refill: None, hot: false, hot_at: None, down: false }
    }

    fn since(t0: Instant, now: Instant) -> f32 {
        now.saturating_duration_since(t0).as_secs_f32()
    }

    /// The time it still has, s.
    fn left(&self, now: Instant) -> f32 {
        (self.left - self.runs.map_or(0.0, |t0| Self::since(t0, now))).max(0.0)
    }

    /// The line's length, 0..1.
    fn line(&self, now: Instant) -> f32 {
        let at = self.left(now) / STAY_S;
        match self.refill {
            Some((from, t0)) => from + (at - from) * ease_out(Self::since(t0, now) / REFILL_S),
            None => at,
        }
    }

    /// The pointer came on it (`on`) or left it: its time stands still meanwhile.
    fn hold(&mut self, on: bool, now: Instant) {
        if on == self.runs.is_none() || self.going.is_some() {
            return;
        }
        self.left = self.left(now);
        self.runs = (!on).then_some(now);
    }

    /// Another change: the bar there already says that one now, its time anew.
    fn takes(&mut self, what: &'static str, now: Instant) {
        self.refill = Some((self.line(now), now));
        self.what = what;
        self.left = STAY_S;
        if self.runs.is_some() {
            self.runs = Some(now);
        }
    }

    /// How much of it is there (0..1) and how far below its place (DIPs).
    fn slide(&self, now: Instant) -> (f32, f32) {
        // (Going before it was all there: on from where it was.)
        let e = ease_out(Self::since(self.came, self.going.unwrap_or(now)) / IN_S);
        match self.going {
            Some(t0) => {
                let g = (Self::since(t0, now) / OUT_S).min(1.0);
                (e * (1.0 - g), (1.0 - e) * 28.0 + g * g * 14.0)
            }
            None => (e, (1.0 - e) * 28.0),
        }
    }

    fn sliding(&self, now: Instant) -> bool {
        Self::since(self.came, now) < IN_S || self.going.is_some_and(|t0| Self::since(t0, now) < OUT_S)
    }

    fn moving(&self, now: Instant) -> bool {
        self.sliding(now)
            || (self.going.is_none() && self.runs.is_some() && self.left(now) > 0.0)
            || self.refill.is_some_and(|(_, t0)| Self::since(t0, now) < REFILL_S)
            || self.hot_at.is_some_and(|t0| Self::since(t0, now) < HOT_S)
    }

    /// How lit the button is, 0..1.
    fn lit(&self, now: Instant) -> f32 {
        let e = self.hot_at.map_or(1.0, |t0| (Self::since(t0, now) / HOT_S).min(1.0));
        if self.hot { e } else if self.hot_at.is_some() { 1.0 - e } else { 0.0 }
    }
}

/// Its fonts, made when it first shows.
pub struct Fonts {
    text: IDWriteTextFormat,
    button: IDWriteTextFormat,
    icon: IDWriteTextFormat,
}

/// The bar laid out: the card and the button in it.
struct Spot {
    card: Rect,
    button: Rect,
}

impl App {
    fn make_undo_fonts(&mut self) -> bool {
        if self.undo_fonts.is_none() {
            let f = |face: &str, size: f32| self.gpu.text_format_weight(face, size, 400);
            if let (Ok(text), Ok(button), Ok(icon)) = (f("Segoe UI Variable Text", 14.0), f("Segoe UI Variable Text", 14.0), f("Segoe Fluent Icons", 16.0)) {
                self.undo_fonts = Some(Fonts { text, button, icon });
            }
        }
        self.undo_fonts.is_some()
    }

    /// A big change (named `what`, as `History::label_last`) was made: offer to undo it.
    pub fn offer_undo(&mut self, what: &'static str) {
        if undo_names(what).is_none() || self.hist.next_label(true) != Some(what) {
            return;
        }
        if !self.make_undo_fonts() {
            return;
        }
        let now = crate::beat::now();
        match self.undo_bar.as_mut().filter(|b| b.going.is_none()) {
            Some(b) => b.takes(what, now),
            None => self.undo_bar = Some(UndoBar::new(what, now)),
        }
        self.undo_bar_clock();
        self.invalidate();
    }

    /// (Pictures of it: tools/art.)
    #[cfg(feature = "settings-art")]
    pub fn art_undo(&mut self, what: &'static str, hot: bool) {
        self.make_undo_fonts();
        let then = Instant::now() - std::time::Duration::from_secs(3);
        self.undo_bar = Some(UndoBar { hot, hot_at: Some(then), ..UndoBar::new(what, then) });
    }

    /// Its timer: when its time is up, or it is all gone.
    fn undo_bar_clock(&self) {
        let now = crate::beat::now();
        let after = self.undo_bar.as_ref().and_then(|b| match b.going {
            Some(t0) => Some(OUT_S - UndoBar::since(t0, now)),
            None => b.runs.map(|_| b.left(now)),
        });
        unsafe {
            match after {
                Some(s) => {
                    SetTimer(Some(self.msg_hwnd), T_UNDOBAR, (s.max(0.0) * 1000.0).ceil() as u32 + 1, None);
                }
                None => {
                    let _ = KillTimer(Some(self.msg_hwnd), T_UNDOBAR);
                }
            }
        }
    }

    pub fn undo_bar_due(&mut self) {
        match self.undo_bar.as_ref().map(|b| b.going.is_some()) {
            Some(true) => self.undo_bar = None,
            Some(false) => self.undo_bar_go(),
            None => return,
        }
        self.invalidate_local();
    }

    /// It goes (its time is up, Undo was clicked, or something else would be undone now).
    pub fn undo_bar_go(&mut self) {
        let animates = crate::pages::windows_animates();
        let Some(b) = self.undo_bar.as_mut().filter(|b| b.going.is_none()) else { return };
        b.down = false;
        if animates {
            b.going = Some(crate::beat::now());
        } else {
            self.undo_bar = None;
        }
        self.undo_bar_clock();
        self.invalidate_local();
    }

    /// Before a frame: what it offers is no longer the next undo, so it goes.
    pub fn undo_bar_step(&mut self) {
        if self.undo_bar.as_ref().is_some_and(|b| b.going.is_none() && self.hist.next_label(true) != Some(b.what)) {
            self.undo_bar_go();
        }
    }

    pub fn undo_bar_moving(&self) -> bool {
        self.settings.show_icons && crate::pages::windows_animates() && self.undo_bar.as_ref().is_some_and(|b| b.moving(crate::beat::now()))
    }

    /// Coming or going (more than its line moves).
    pub fn undo_bar_sliding(&self) -> bool {
        self.undo_bar.as_ref().is_some_and(|b| b.sliding(crate::beat::now()))
    }

    fn undo_bar_texts(&self, what: &str) -> Option<(r::TextLayout, r::TextLayout)> {
        let f = self.undo_fonts.as_ref()?;
        let text = self.gpu.label(&f.text, t(self.lang, undo_names(what)?.0), 420.0, 20.0, 1, false).ok()?;
        let button = self.gpu.label(&f.button, t(self.lang, S::UndoBarButton), 160.0, 20.0, 1, false).ok()?;
        Some((text, button))
    }

    /// Its place: the bottom middle of the screen in use, above the search field if that is there.
    fn undo_bar_spot(&self, text: &r::TextLayout, button: &r::TextLayout) -> Spot {
        let bw = (r::text_width(button).ceil() + 24.0).max(64.0);
        let w = (44.0 + r::text_width(text).ceil() + 24.0 + bw + 8.0).max(260.0);
        let mut card = Rect::new((self.work.x + (self.work.w - w) / 2.0).round(), (self.work.bottom() - H - 24.0).round(), w, H);
        if self.pill_shown() {
            for avoid in [Some(self.pill_rect()), self.panel_layout().map(|p| p.frame)].into_iter().flatten() {
                if card.inflate(8.0).intersects(&avoid) {
                    card.y = (avoid.y - H - 12.0).round();
                }
            }
        }
        let card = card.clamp_into(&self.work);
        Spot { card, button: Rect::new(card.right() - 8.0 - bw, card.y + 8.0, bw, H - 16.0) }
    }

    /// Where it is, while it can be clicked.
    fn undo_bar_live(&self) -> Option<Spot> {
        let b = self.undo_bar.as_ref().filter(|b| b.going.is_none() && self.settings.show_icons)?;
        let (text, button) = self.undo_bar_texts(b.what)?;
        Some(self.undo_bar_spot(&text, &button))
    }

    /// The pointer moved to `p` (None: away, or something is dragged). Whether it is on the bar,
    /// so on nothing below it.
    pub fn undo_bar_pointer(&mut self, p: Option<Pt>) -> bool {
        if self.undo_bar.is_none() {
            return false;
        }
        let spot = p.and_then(|_| self.undo_bar_live());
        let on = |x: fn(&Spot) -> &Rect| p.zip(spot.as_ref()).is_some_and(|(p, s)| x(s).contains(p));
        let (over, hot) = (on(|s| &s.card), on(|s| &s.button));
        let now = crate::beat::now();
        let Some(b) = self.undo_bar.as_mut() else { return false };
        let held = b.runs.is_none();
        b.hold(over || b.down, now);
        let turned = held != b.runs.is_none();
        let lit = b.hot != hot;
        if lit {
            (b.hot, b.hot_at) = (hot, Some(now));
        }
        if turned {
            self.undo_bar_clock();
        }
        if turned || lit {
            self.invalidate_local();
        }
        over
    }

    /// The left button went down at `p`: taken by the bar if it is there.
    pub fn undo_bar_down(&mut self, p: Pt) -> bool {
        let Some(s) = self.undo_bar_live().filter(|s| s.card.contains(p)) else { return false };
        self.undo_bar_pointer(Some(p));
        if s.button.contains(p) {
            if let Some(b) = self.undo_bar.as_mut() {
                b.down = true;
            }
            unsafe {
                SetCapture(self.hwnd);
            }
            if self.undo_bar_glass() {
                self.glass_press(0, Pressed::Undo, s.button, s.button, false, p);
            }
            self.invalidate_local();
        }
        true
    }

    /// The left button came up at `p`. True: it had gone down on Undo.
    pub fn undo_bar_up(&mut self, p: Pt) -> bool {
        let Some(b) = self.undo_bar.as_mut().filter(|b| b.down) else { return false };
        b.down = false;
        unsafe {
            let _ = ReleaseCapture();
        }
        if self.undo_bar_live().is_some_and(|s| s.button.contains(p)) {
            self.undo_bar_go();
            self.undo();
        } else {
            self.undo_bar_pointer(Some(p));
        }
        self.invalidate();
        true
    }

    /// The bar as a part of the frame.
    pub fn paint_undo_bar(&self, dc: &Dc) -> r::R<()> {
        if self.undo_bar.is_none() {
            return Ok(());
        }
        dc.part(PART, || self.paint_undo_bar_now(dc))
    }

    pub fn paint_undo_bar_now(&self, dc: &Dc) -> r::R<()> {
        let (Some(b), Some(fonts)) = (self.undo_bar.as_ref(), self.undo_fonts.as_ref()) else { return Ok(()) };
        let Some((text, button)) = self.undo_bar_texts(b.what) else { return Ok(()) };
        let now = crate::beat::now();
        let animates = crate::pages::windows_animates();
        let (a, dy) = if animates { b.slide(now) } else { (1.0, 0.0) };
        if a <= 0.002 {
            return Ok(());
        }
        let Spot { card, button: at } = self.undo_bar_spot(&text, &button);
        let layer = a < 0.998;
        if layer {
            r::push_layer(dc, gfx::rf(card.offset(0.0, dy).inflate(24.0)), a)?;
        }
        // (Its surface where it is now, not moved there: it shows what is behind that place. In the
        // layer with its shadow, which it cuts out: so the Acrylic fades with all of it.)
        let at_now = card.offset(0.0, dy);
        let rad = self.undo_bar_radius();
        let res = gfx::soft_shadow(dc, at_now, rad, 14, 1.0)
            .and_then(|_| self.material(dc, at_now, rad, self.undo_bar_made()))
            .and_then(|_| r::translated(dc, 0.0, dy, || self.paint_undo_card(dc, b, fonts, (&text, &button), card, at, now, animates)));
        if layer {
            r::pop_layer(dc);
        }
        res
    }

    /// In the desktop style "Glass" it is a capsule of that, as the boxes are.
    fn undo_bar_glass(&self) -> bool {
        self.settings.is_glass(deskboxes_core::deskstyle::Part::Boxes)
    }

    pub fn undo_bar_made(&self) -> r::Material {
        if self.undo_bar_glass() { r::Material::new(r::Kind::Liquid, self.light, None) } else { made(self.light) }
    }

    fn undo_bar_radius(&self) -> f32 {
        if self.undo_bar_glass() { H / 2.0 } else { RADIUS }
    }

    #[allow(clippy::too_many_arguments)]
    fn paint_undo_card(&self, dc: &Dc, b: &UndoBar, fonts: &Fonts, (text, button): (&r::TextLayout, &r::TextLayout), card: Rect, at: Rect, now: Instant, animates: bool) -> r::R<()> {
        let light = self.light;
        let rad = self.undo_bar_radius();
        let ink = self.material_color(self.undo_bar_made(), Pt { x: card.x + card.w / 2.0, y: card.y + card.h / 2.0 });
        let look = if self.undo_bar_glass() {
            // (Its light is its edge.)
            let accent = { let (r, g, b) = crate::app::accent_on(light); r::rgba(r, g, b, 1.0) };
            Look { glass: true, ..crate::widgets::controls_look(light, ink, ink, accent, crate::appearance::ink(accent), false) }
        } else {
            win::flyout_look(dc, card, rad, light, ink)?
        };
        // The time left, along the bottom inside the card's corners.
        if animates {
            let y = card.bottom() - LINE;
            gfx::round_clipped(dc, &self.gpu.factory, card, rad, || {
                r::fill_rect(dc, gfx::rf(Rect::new(card.x, y, card.w, LINE)), Color { a: 0.08, ..look.fg })?;
                r::fill_rect(dc, gfx::rf(Rect::new(card.x, y, card.w * b.line(now), LINE)), look.accent)
            })?;
        }
        let mid = card.y + card.h / 2.0;
        // What happened: something went (a bin), or was put in place (a check mark).
        let glyph = if matches!(b.what, "box" | "widget" | "tab" | "rule") { "\u{E74D}" } else { "\u{E73E}" };
        let icon = self.gpu.label(&fonts.icon, glyph, 40.0, 16.0, 1, false)?;
        // (By what it draws, not by its line's box: that sits off the middle.)
        let ink = r::text_ink(&icon);
        r::draw_text(dc, &icon, card.x + 24.0 - (ink.left + ink.right) / 2.0, mid - (ink.top + ink.bottom) / 2.0, look.fg2)?;
        r::draw_text(dc, text, card.x + 44.0, (mid - r::text_height(text) / 2.0).round(), look.fg)?;
        let lit = b.lit(now);
        // (Pressed: its words a shade fainter, as WinUI's.)
        let words = if b.down && b.hot { Look { fg: look.fg2, ..look.clone() } } else { look.clone() };
        let words_at = |c: Color| r::draw_text(dc, button, at.x + (at.w - r::text_width(button)) / 2.0, (at.y + (at.h - r::text_height(button)) / 2.0).round(), c);
        if look.glass {
            return self.flexed(dc, (0, Pressed::Undo), at, look.button_rad(at), || {
                win::glass_plate(dc, at, look.button_rad(at), lit, look.light)?;
                words_at(gfx::alpha(look.fg, look.fg.a * self.sign_alpha(0, Pressed::Undo)))
            });
        }
        self.win_text_button(dc, "", at, (lit, 0, Pressed::Undo), &words)?;
        words_at(words.fg)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn at(t0: Instant, s: f32) -> Instant {
        t0 + Duration::from_secs_f32(s)
    }

    #[test]
    fn the_pointer_on_it_holds_its_time() {
        let t0 = Instant::now();
        let mut b = UndoBar::new("widget", t0);
        assert!((b.left(at(t0, 3.0)) - 5.0).abs() < 0.01);
        b.hold(true, at(t0, 3.0));
        assert!((b.left(at(t0, 60.0)) - 5.0).abs() < 0.01, "held");
        assert!(!b.moving(at(t0, 60.0)), "nothing to draw while it is held");
        b.hold(false, at(t0, 60.0));
        assert!((b.left(at(t0, 62.0)) - 3.0).abs() < 0.01, "goes on from where it stood");
        assert_eq!(b.left(at(t0, 90.0)), 0.0);
        assert!(!b.moving(at(t0, 90.0)));
    }

    #[test]
    fn another_change_fills_the_line_again_without_a_jump() {
        let t0 = Instant::now();
        let mut b = UndoBar::new("widget", t0);
        let before = b.line(at(t0, 6.0));
        b.takes("box", at(t0, 6.0));
        assert!((b.line(at(t0, 6.0)) - before).abs() < 0.001);
        assert!(b.line(at(t0, 6.3)) > 0.9);
        assert!((b.left(at(t0, 7.0)) - 7.0).abs() < 0.01);
        assert!(!b.sliding(at(t0, 6.1)), "it is there already: it does not come in again");
    }

    #[test]
    fn it_comes_and_goes_smoothly() {
        let t0 = Instant::now();
        let mut b = UndoBar::new("tab", t0);
        assert_eq!(b.slide(t0).0, 0.0);
        assert_eq!(b.slide(at(t0, 1.0)), (1.0, 0.0));
        // Gone before it was all there: on from where it was, never back up.
        b.going = Some(at(t0, 0.1));
        let mut last = b.slide(at(t0, 0.1)).0;
        for i in 1..=20 {
            let a = b.slide(at(t0, 0.1 + i as f32 * 0.01)).0;
            assert!(a <= last, "{a} after {last}");
            last = a;
        }
        assert_eq!(b.slide(at(t0, 0.3)).0, 0.0);
    }
}
