//! Widgets: a clock, a calendar, the weather, a photo frame and stock prices, lying on the
//! wallpaper under the boxes (`MonitorLayout::widgets`). Each sits on the boxes' own glass, on
//! glass of its own, or on nothing (white text with a soft shadow, as on the lock screen).
//! Dragged anywhere, snapping to the screen's edges and to the other widgets and boxes; changed
//! from its menu (right-click, or its "…" button) and Settings › Widgets.
//!
//! The kinds draw themselves (`clock.rs` …) in the widget's own coordinates; `gfx.rs` has the
//! drawing, `data.rs` what comes from the web, the clock and the disk.

mod calendar;
mod clock;
pub mod data;
mod gfx;
mod photos;
mod stocks;
mod weather;

pub use data::Got;

use crate::app::{accent, ease_out, radius, App, Drag, Hit};
use deskboxes_core::pages as pg;
use deskboxes_core::*;
use deskboxes_i18n::Lang;
use deskboxes_render::{self as r, rgba, Color, Dc};
use gfx::{mix, rf};
use serde_json::{json, Value};
use std::cell::RefCell;
use std::collections::HashMap;
use std::time::{Duration, Instant};
use windows::Win32::Graphics::Direct2D::ID2D1CommandList;

pub const T_WIDGET: usize = 62;

pub const KINDS: [&str; 5] = ["clock", "calendar", "weather", "photos", "stocks"];

/// How long pointing at a widget takes to show its button.
const HOVER_S: f32 = 0.14;
const LIFT_S: f32 = 0.16;
/// The gap kept between widgets, and from the screen's edges, when one snaps to them.
const GAP: f32 = 16.0;
const SNAP: f32 = 10.0;

pub fn tr(l: Lang, en: &'static str, pl: &'static str) -> &'static str {
    if l == Lang::Pl {
        pl
    } else {
        en
    }
}

/// What a widget sits on.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Bg {
    /// The boxes' glass (Settings › New boxes' color, transparency and blur).
    Boxes,
    /// Glass of its own color, transparency and blur.
    Glass,
    /// Nothing: drawn on the wallpaper with a soft shadow.
    None,
}

/// A widget's colors on what it sits on.
#[derive(Clone, Debug)]
pub struct Look {
    pub bg: Bg,
    pub tint: Color,
    pub opacity: f32,
    pub blur: f32,
    /// Dark text (on light glass).
    pub light: bool,
    pub fg: Color,
    pub fg2: Color,
    pub fg3: Color,
    pub line: Color,
    /// The accent color, as readable here as text.
    pub accent: Color,
    /// Text on an accent fill.
    pub on_accent: Color,
    pub up: Color,
    pub down: Color,
    /// Sundays and days off in the calendar.
    pub red: Color,
}

/// A part of a widget the pointer can press.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Part {
    Prev,
    Next,
    Today,
    Day(i64),
    Row(usize),
    /// The empty widget's "choose a place / folder".
    Setup,
}

/// A press on a widget, a drag once it moves.
struct Press {
    id: u32,
    grab: Pt,
    start: Pt,
    rect: Rect,
    part: Option<Part>,
    moving: Option<Instant>,
}

#[derive(Default)]
pub struct Fetched<T> {
    pub got: Option<T>,
    pub err: Option<String>,
    pub asked: Option<Instant>,
    pub busy: bool,
}

/// A photo frame's pictures.
#[derive(Default)]
pub struct Photos {
    /// What was listed (folder and subfolders): another means listing again.
    pub key: String,
    pub gen: u64,
    pub files: Vec<std::path::PathBuf>,
    pub listed: bool,
    pub pos: usize,
    pub cur: Option<(std::path::PathBuf, r::Bitmap)>,
    pub prev: Option<r::Bitmap>,
    pub shown_at: Option<Instant>,
    pub loading: bool,
    /// When the next one is due.
    pub next_at: Option<Instant>,
    /// Decoded at about this many pixels, covering the frame (`fill`) or fitting in it.
    pub px: (u32, u32),
    pub fill: bool,
    /// Seconds each one is shown.
    pub every: u64,
    pub shuffle: bool,
    /// Which way the last step went (-1 back, else on): a slide comes from that side.
    pub dir: i32,
    /// Of the one before and the one shown: which way each drifts (Ken Burns).
    pub seeds: (u32, u32),
}

/// Short animations running: (widget, what) → (started, seconds).
type Anims = HashMap<(u32, &'static str), (Instant, f32)>;

#[derive(Default)]
pub struct WidState {
    text: RefCell<gfx::TextCache>,
    shadows: RefCell<HashMap<(usize, u32), (String, ID2D1CommandList)>>,
    shapes: RefCell<Option<gfx::Shapes>>,
    press: Option<Press>,
    rpress: Option<u32>,
    /// The widget pointed at (since), the one left (since), and the part pointed at.
    hover: Option<(u32, Instant)>,
    unhover: Option<(u32, Instant)>,
    hover_part: Option<Part>,
    /// Bumped by anything that changes what a widget shows besides the time.
    pub gen: u64,
    pub weather: HashMap<String, Fetched<data::Weather>>,
    pub quotes: HashMap<String, Fetched<Vec<data::Quote>>>,
    pub photos: HashMap<(usize, u32), Photos>,
    /// A calendar's month shown and day picked.
    pub cal: HashMap<u32, ((i32, u32), Option<i64>)>,
    /// The place search Settings asked for last (widget id, words) and what it found.
    places: (u32, String, Vec<data::Place>),
    /// The widget a folder is being chosen for.
    pub pick: Option<u32>,
    /// Settings opens on this widget (and its "add an event" on this day).
    focus: Option<u32>,
    event_date: Option<String>,
    photo_gen: u64,
    armed: Option<Instant>,
    /// Short animations: when each began and how long it lasts, by widget and what moves.
    anims: RefCell<Anims>,
    /// A price that just changed: when, and whether up (by symbol).
    pub flash: HashMap<String, (Instant, bool)>,
    /// What a digital clock showed and shows now, and since when (its digits roll).
    pub shown: RefCell<HashMap<u32, (String, String, Instant)>>,
}

/// How long a price flashes after it changes.
pub const FLASH_S: f32 = 1.4;

pub fn default_size(kind: &str) -> &'static str {
    match kind {
        "calendar" => "l",
        _ => "m",
    }
}

pub fn size_of(w: &Widget) -> &str {
    match w.size.as_str() {
        s @ ("s" | "m" | "l") => s,
        _ => default_size(&w.kind),
    }
}

pub fn analog(w: &Widget) -> bool {
    w.kind == "clock" && w.opt("face") == "analog"
}

/// Its size in DIPs for its kind and size: tiles of 164 with 16 between (a small one, two
/// across, two by two), a wide big clock, a round analog one, landscape photos.
pub fn dims(w: &Widget) -> (f32, f32) {
    let s = size_of(w);
    if analog(w) {
        let d = match s {
            "s" => 164.0,
            "l" => 304.0,
            _ => 224.0,
        };
        return (d, d);
    }
    match (w.kind.as_str(), s) {
        ("clock", "l") => (524.0, 224.0),
        ("photos", "s") => (164.0, 164.0),
        ("photos", "l") => (524.0, 344.0),
        ("photos", _) => (344.0, 224.0),
        (_, "s") => (164.0, 164.0),
        (_, "l") => (344.0, 344.0),
        _ => (344.0, 164.0),
    }
}

pub fn bg_of(w: &Widget) -> Bg {
    match w.opt("bg") {
        "boxes" => Bg::Boxes,
        "glass" => Bg::Glass,
        "none" => Bg::None,
        // (A clock floats on the wallpaper; the others sit on the boxes' glass.)
        _ if w.kind == "clock" => Bg::None,
        _ => Bg::Boxes,
    }
}

/// Its corners: its own, else the boxes'.
pub fn widget_radius(w: &Widget) -> f32 {
    w.opt("radius").parse::<f32>().map(|r| r.clamp(0.0, 40.0)).unwrap_or_else(|_| radius())
}

/// How long a new (or resized) widget takes to come in.
const APPEAR_S: f32 = 0.42;

/// Past its end and back (a spring settling): 0 → 1 with a slight overshoot.
pub fn ease_out_back(t: f32) -> f32 {
    let (c1, t) = (1.70158f32, t.clamp(0.0, 1.0) - 1.0);
    1.0 + (c1 + 1.0) * t * t * t + c1 * t * t
}

/// Slow, then fast, then slow.
pub fn ease_in_out(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    if t < 0.5 {
        4.0 * t * t * t
    } else {
        1.0 - (-2.0 * t + 2.0).powi(3) / 2.0
    }
}

/// How lifted a widget on glass looks resting (its shadow on).
const REST_SHADOW: f32 = 0.45;

/// Whether moving effects should wait: a window filling this screen in front, a full-screen
/// game or presentation, or Battery saver on.
pub fn effects_paused_for(hwnd: windows::Win32::Foundation::HWND) -> bool {
    use windows::Win32::Graphics::Gdi::{MonitorFromWindow, MONITOR_DEFAULTTONEAREST};
    use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
    use windows::Win32::UI::Shell::{SHQueryUserNotificationState, QUNS_BUSY, QUNS_PRESENTATION_MODE, QUNS_RUNNING_D3D_FULL_SCREEN};
    use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId, IsZoomed};
    unsafe {
        if let Ok(q) = SHQueryUserNotificationState() {
            if q == QUNS_BUSY || q == QUNS_RUNNING_D3D_FULL_SCREEN || q == QUNS_PRESENTATION_MODE {
                return true;
            }
        }
        let mut ps = SYSTEM_POWER_STATUS::default();
        if GetSystemPowerStatus(&mut ps).is_ok() && ps.SystemStatusFlag == 1 {
            return true;
        }
        let fg = GetForegroundWindow();
        let mut pid = 0u32;
        GetWindowThreadProcessId(fg, Some(&mut pid));
        !fg.is_invalid() && pid != std::process::id() && IsZoomed(fg).as_bool() && MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST) == MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST)
    }
}

/// A box style's tint as Settings' color boxes name it ("" for the theme's).
fn hex_of(st: &BoxStyle) -> String {
    st.color.map(|c| format!("#{:02X}{:02X}{:02X}", c.r, c.g, c.b)).unwrap_or_default()
}

fn on(w: &Widget, k: &str, default: bool) -> bool {
    match w.opt(k) {
        "1" | "true" => true,
        "0" | "false" => false,
        _ => default,
    }
}

impl App {
    fn shapes(&self) -> std::cell::Ref<'_, gfx::Shapes> {
        if self.wid.shapes.borrow().is_none() {
            *self.wid.shapes.borrow_mut() = gfx::Shapes::new(&self.gpu.factory).ok();
        }
        std::cell::Ref::map(self.wid.shapes.borrow(), |s| s.as_ref().expect("stroke style"))
    }

    pub fn widget_by_id(&self, id: u32) -> Option<&Widget> {
        self.layout.widgets.iter().find(|w| w.id == id)
    }

    /// Where widget `w` is drawn: where it is, or where it is being dragged.
    pub fn widget_rect(&self, w: &Widget) -> Rect {
        if let Some(p) = self.wid.press.as_ref().filter(|p| p.id == w.id && p.moving.is_some()) {
            return p.rect;
        }
        let (dw, dh) = dims(w);
        Rect::new(w.rect.x, w.rect.y, dw, dh)
    }

    pub fn look(&self, w: &Widget) -> Look {
        let bg = bg_of(w);
        let auto = if self.light { rgba(0xF3, 0xF3, 0xF3, 1.0) } else { rgba(0x20, 0x20, 0x20, 1.0) };
        let (tint, own, opacity, blur) = match bg {
            Bg::Boxes => {
                let st = &self.settings.default_style;
                (st.color.map(|c| rgba(c.r, c.g, c.b, 1.0)).unwrap_or(auto), st.color.is_some(), st.opacity, st.blur)
            }
            Bg::Glass => {
                let c = gfx::hex(w.opt("color"));
                (c.unwrap_or(auto), c.is_some(), w.opt("opacity").parse().unwrap_or(0.6f32).clamp(0.0, 1.0), w.opt("blur").parse().unwrap_or(60.0f32).clamp(0.0, 200.0))
            }
            Bg::None => (auto, false, 0.0, 0.0),
        };
        let sky = w.kind == "weather" && on(w, "sky", false) && bg != Bg::None;
        let light = !sky && bg != Bg::None && opacity >= 0.35 && if own { gfx::lum(tint) > 0.6 } else { self.light };
        let (ar, ag, ab) = accent();
        let acc = rgba(ar, ag, ab, 1.0);
        let white = rgba(255, 255, 255, 1.0);
        let black = rgba(0, 0, 0, 1.0);
        let mut lk = if light {
            Look {
                bg,
                tint,
                opacity,
                blur,
                light,
                fg: rgba(0, 0, 0, 0.9),
                fg2: rgba(0, 0, 0, 0.6),
                fg3: rgba(0, 0, 0, 0.38),
                line: rgba(0, 0, 0, 0.09),
                accent: mix(acc, black, 0.12),
                on_accent: if gfx::lum(acc) > 0.6 { black } else { white },
                up: rgba(0x0F, 0x7B, 0x0F, 1.0),
                down: rgba(0xC4, 0x2B, 0x1C, 1.0),
                red: rgba(0xC4, 0x2B, 0x1C, 1.0),
            }
        } else {
            let a = mix(acc, white, if bg == Bg::None { 0.5 } else { 0.38 });
            Look {
                bg,
                tint,
                opacity,
                blur,
                light,
                fg: white,
                fg2: rgba(255, 255, 255, 0.74),
                fg3: rgba(255, 255, 255, 0.5),
                line: rgba(255, 255, 255, 0.14),
                accent: a,
                on_accent: if gfx::lum(a) > 0.6 { black } else { white },
                up: rgba(0x6C, 0xCB, 0x5F, 1.0),
                down: rgba(0xFF, 0x99, 0xA4, 1.0),
                red: rgba(0xFF, 0x99, 0xA4, 1.0),
            }
        };
        // Its own text and accent colors, when chosen.
        if let Some(c) = gfx::hex(w.opt("text")) {
            (lk.fg, lk.fg2, lk.fg3, lk.line) = (c, gfx::alpha(c, 0.74), gfx::alpha(c, 0.5), gfx::alpha(c, 0.14));
        }
        if let Some(c) = gfx::hex(w.opt("accent")) {
            lk.accent = c;
            lk.on_accent = if gfx::lum(c) > 0.6 { black } else { white };
        }
        lk
    }

    /// Every page's widgets' own blurs (for `ensure_backdrops`).
    pub fn widget_blurs(&self) -> Vec<i32> {
        let all = self.layout.widgets.iter().chain(self.layout.parked.values().flat_map(|p| p.widgets.iter()));
        all.filter(|w| bg_of(w) == Bg::Glass).map(|w| w.opt("blur").parse::<f32>().unwrap_or(60.0).clamp(0.0, 200.0) as i32).collect()
    }

    pub(super) fn effects_paused(&self) -> bool {
        effects_paused_for(self.hwnd)
    }

    /// Whether widget `w` moves: its Animations on, and Windows' animation effects.
    pub(super) fn moves(&self, w: &Widget) -> bool {
        on(w, "anim", true) && crate::pages::windows_animates()
    }

    /// Starts (again) animation `what` of widget `id`, `dur` seconds long.
    pub(super) fn anim_start(&self, id: u32, what: &'static str, dur: f32) {
        self.wid.anims.borrow_mut().insert((id, what), (Instant::now(), dur));
        crate::anim::request_frame();
    }

    /// How far along (0…1) animation `what` of widget `id` is: 1 when it isn't running.
    pub(super) fn anim_t(&self, id: u32, what: &'static str) -> f32 {
        self.wid.anims.borrow().get(&(id, what)).map(|(t0, d)| (t0.elapsed().as_secs_f32() / d).min(1.0)).unwrap_or(1.0)
    }

    /// What `f` draws, coming in (`e` 0…1): fading in from (`dx`, `dy`) away, kept to `at`.
    pub(super) fn coming_in(&self, dc: &Dc, at: Rect, e: f32, dx: f32, dy: f32, f: impl FnOnce() -> r::R<()>) -> r::R<()> {
        if e >= 1.0 {
            return f();
        }
        if e <= 0.0 {
            return Ok(());
        }
        r::push_layer(dc, rf(at), e)?;
        let res = r::translated(dc, (1.0 - e) * dx, (1.0 - e) * dy, f);
        r::pop_layer(dc);
        res
    }

    /// Whether a digital clock's digits are rolling now.
    fn rolling(&self, id: u32) -> bool {
        self.wid.shown.borrow().iter().any(|(k, (_, _, t0))| (*k & !clock::TAIL) == id && t0.elapsed().as_secs_f32() < clock::ROLL_S)
    }

    fn anim_running(&self, id: u32) -> bool {
        self.wid.anims.borrow().iter().any(|((i, _), (t0, d))| *i == id && t0.elapsed().as_secs_f32() < *d)
    }

    fn hover_alpha(&self, id: u32) -> f32 {
        match (self.wid.hover, self.wid.unhover) {
            (Some((h, t0)), _) if h == id => ease_out(t0.elapsed().as_secs_f32() / HOVER_S),
            (_, Some((h, t0))) if h == id => 1.0 - ease_out(t0.elapsed().as_secs_f32() / HOVER_S),
            _ => 0.0,
        }
    }

    pub fn widgets_animating(&self) -> bool {
        let fading = |h: Option<(u32, Instant)>| h.map(|(_, t0)| t0.elapsed().as_secs_f32() < HOVER_S).unwrap_or(false);
        fading(self.wid.hover)
            || fading(self.wid.unhover)
            || self.wid.anims.borrow().values().any(|(t0, d)| t0.elapsed().as_secs_f32() < *d)
            || self.wid.flash.values().any(|(t0, _)| t0.elapsed().as_secs_f32() < FLASH_S)
            || self.wid.shown.borrow().values().any(|(_, _, t0)| t0.elapsed().as_secs_f32() < clock::ROLL_S)
            || self.layout.widgets.iter().any(|w| clock::springing(w) && self.moves(w))
            || self.wid.press.as_ref().and_then(|p| p.moving).map(|t0| t0.elapsed().as_secs_f32() < LIFT_S).unwrap_or(false)
            || self.wid.photos.values().any(|p| p.shown_at.map(|t| t.elapsed().as_secs_f32() < photos::FADE_S).unwrap_or(false) && p.prev.is_some())
    }

    // ---------------------------------------------------------------- painting

    /// The page's widgets (under its loose icons and boxes); the one being dragged on top.
    pub fn paint_widgets(&self, dc: &Dc) -> r::R<()> {
        let held = self.wid.press.as_ref().filter(|p| p.moving.is_some()).map(|p| p.id);
        for w in self.layout.widgets.iter().filter(|w| Some(w.id) != held) {
            self.paint_widget(dc, w, 0.0)?;
        }
        if let Some(w) = held.and_then(|id| self.widget_by_id(id)) {
            let k = self.wid.press.as_ref().and_then(|p| p.moving).map(|t0| ease_out(t0.elapsed().as_secs_f32() / LIFT_S)).unwrap_or(0.0);
            self.paint_widget(dc, w, k)?;
        }
        Ok(())
    }

    fn paint_widget(&self, dc: &Dc, w: &Widget, lift: f32) -> r::R<()> {
        let t = if self.moves(w) { self.anim_t(w.id, "appear") } else { 1.0 };
        if t >= 1.0 {
            return self.paint_widget_now(dc, w, lift);
        }
        // Coming in: from a little smaller, fading in, settling with a slight overshoot.
        let at = self.widget_rect(w);
        let k = 0.9 + 0.1 * ease_out_back(t);
        r::push_layer(dc, rf(at.inflate(40.0)), ease_out(t * 1.6).min(1.0))?;
        let res = gfx::scaled(dc, at.x + at.w / 2.0, at.y + at.h / 2.0, k, k, || self.paint_widget_now(dc, w, lift));
        r::pop_layer(dc);
        res
    }

    fn paint_widget_now(&self, dc: &Dc, w: &Widget, lift: f32) -> r::R<()> {
        let at = self.widget_rect(w);
        let look = self.look(w);
        let hov = if self.paint_inactive { 0.0 } else { self.hover_alpha(w.id) };
        self.set_font(w.opt("font"));
        let shadow = on(w, "shadow", true);
        if w.kind == "photos" {
            return self.paint_photos(dc, w, at, &look, hov, lift);
        }
        let round = analog(w);
        let rad = if round { at.w / 2.0 } else { widget_radius(w) };
        if look.bg == Bg::None {
            // Pointed at: a faint pane shows what can be picked up.
            let a = hov.max(lift);
            if a > 0.0 {
                r::fill_round(dc, rf(at), rad, rgba(255, 255, 255, 0.07 * a))?;
                r::stroke_round(dc, rf(at.inflate(-0.5)), rad - 0.5, rgba(255, 255, 255, 0.16 * a), 1.0)?;
            }
        } else {
            // (Resting, a soft shadow; lifted, a deeper one.)
            gfx::lift_shadow(dc, at, rad, if shadow { lift.max(REST_SHADOW) } else { lift })?;
            self.glass(dc, at, rad, &look)?;
            if w.kind == "weather" && !look.light && on(w, "sky", false) {
                self.paint_sky(dc, w, at, rad)?;
            }
            if self.weather_lives(w) && !self.effects_paused() {
                self.paint_weather_fx(dc, w, at, rad, &look)?;
            }
        }
        let local = Rect::new(0.0, 0.0, at.w, at.h);
        if look.bg == Bg::None && shadow {
            let sig = self.content_sig(w);
            self.shadowed(dc, (self.cur, w.id), (at.x, at.y), &sig, |dc| self.paint_kind(dc, w, local, &look))?;
        } else {
            r::translated(dc, at.x, at.y, || self.paint_kind(dc, w, local, &look))?;
        }
        Ok(())
    }

    fn paint_kind(&self, dc: &Dc, w: &Widget, rc: Rect, look: &Look) -> r::R<()> {
        match w.kind.as_str() {
            "clock" if analog(w) => self.paint_analog(dc, w, rc, look),
            "clock" => self.paint_digital(dc, w, rc, look),
            "calendar" => self.paint_calendar(dc, w, rc, look),
            "weather" => self.paint_weather(dc, w, rc, look),
            "stocks" => self.paint_stocks(dc, w, rc, look),
            _ => Ok(()),
        }
    }

    /// What a widget with no background shows (its shadow is made again when this changes).
    fn content_sig(&self, w: &Widget) -> String {
        let n = data::now_in(w.opt("tz"));
        let t = match w.kind.as_str() {
            "clock" if on(w, "seconds", analog(w)) => format!("{}:{}:{}", n.h, n.mi, n.s),
            "clock" => format!("{}:{}", n.h, n.mi),
            _ => format!("{}", n.day()),
        };
        let part = self.wid.hover.filter(|(h, _)| *h == w.id).and(self.wid.hover_part);
        // (Moving: drawn again each frame.)
        let t = if self.anim_running(w.id) || self.rolling(w.id) || clock::springing(w) { format!("{t}|{:?}", Instant::now()) } else { t };
        format!("{}|{t}|{}|{:?}|{:?}|{:?}|{:?}", self.wid.gen, size_of(w), dims(w), w.opts, self.lang, part)
    }

    // ---------------------------------------------------------------- finding them

    /// The widget under `p` (on top first), if widgets are shown.
    pub fn widget_at(&self, p: Pt) -> Option<u32> {
        if !self.settings.show_icons || self.is_above() || self.tuck_alpha(None) < 0.5 || self.layout.widgets.is_empty() {
            return None;
        }
        for w in self.layout.widgets.iter().rev() {
            let at = self.widget_rect(w);
            if analog(w) {
                let (dx, dy) = (p.x - (at.x + at.w / 2.0), p.y - (at.y + at.h / 2.0));
                if dx * dx + dy * dy <= at.w * at.w / 4.0 {
                    return Some(w.id);
                }
            } else if at.contains(p) {
                return Some(w.id);
            }
        }
        None
    }

    /// The part of widget `w` (at `at`) under `p`.
    fn part_at(&self, w: &Widget, at: Rect, p: Pt) -> Option<Part> {
        self.set_font(w.opt("font"));
        let local = Pt { x: p.x - at.x, y: p.y - at.y };
        let rc = Rect::new(0.0, 0.0, at.w, at.h);
        let parts = match w.kind.as_str() {
            "calendar" => self.calendar_parts(w, rc),
            "photos" => self.photos_parts(w, rc),
            "stocks" => self.stocks_parts(w, rc),
            "weather" => self.weather_parts(w, rc),
            _ => vec![],
        };
        parts.into_iter().find(|(r, _)| r.contains(local)).map(|(_, p)| p)
    }

    // ---------------------------------------------------------------- the pointer

    /// A press of the left button: on a widget, taken (a drag, or a click on a part of it).
    pub fn widget_down(&mut self, p: Pt, dbl: bool) -> bool {
        if !matches!(self.hit_test(p), Hit::Empty) {
            return false;
        }
        let Some(w) = self.widget_at(p).and_then(|id| self.widget_by_id(id)).cloned() else { return false };
        let at = self.widget_rect(&w);
        let part = self.part_at(&w, at, p);
        self.end_rename(true);
        self.sel.clear();
        unsafe {
            let _ = windows::Win32::UI::Input::KeyboardAndMouse::SetFocus(Some(self.hwnd));
            windows::Win32::UI::Input::KeyboardAndMouse::SetCapture(self.hwnd);
        }
        if dbl && !matches!(part, Some(Part::Prev | Part::Next)) {
            self.widget_double(&w, part);
            return true;
        }
        self.wid.press = Some(Press { id: w.id, grab: Pt { x: p.x - at.x, y: p.y - at.y }, start: p, rect: at, part, moving: None });
        self.invalidate_local();
        true
    }

    /// The pointer moved: a widget dragged (true), or which one it is over.
    pub fn widget_move(&mut self, p: Pt) -> bool {
        if let Some(pr) = self.wid.press.as_ref() {
            let id = pr.id;
            let locked = self.settings.lock_all || self.widget_by_id(id).map(|w| w.locked).unwrap_or(true);
            let far = (p.x - pr.start.x).abs().max((p.y - pr.start.y).abs()) > 4.0;
            if pr.moving.is_none() && far && !locked {
                self.wid.press.as_mut().unwrap().moving = Some(Instant::now());
                self.wid.hover_part = None;
            }
            if self.wid.press.as_ref().unwrap().moving.is_some() {
                let pr = self.wid.press.as_ref().unwrap();
                let r0 = Rect::new(p.x - pr.grab.x, p.y - pr.grab.y, pr.rect.w, pr.rect.h);
                let r = self.snap_widget(id, r0);
                self.wid.press.as_mut().unwrap().rect = r;
                self.invalidate_local();
            }
            return true;
        }
        let over = if matches!(self.drag, Drag::None) && self.menu.is_none() && matches!(self.hit_test(p), Hit::Empty) { self.widget_at(p) } else { None };
        let part = over.and_then(|id| self.widget_by_id(id).cloned()).and_then(|w| {
            let at = self.widget_rect(&w);
            self.part_at(&w, at, p)
        });
        let cur = self.wid.hover.map(|(h, _)| h);
        if over != cur {
            if let Some((h, _)) = self.wid.hover {
                self.wid.unhover = Some((h, Instant::now()));
            }
            self.wid.hover = over.map(|id| (id, Instant::now()));
            self.wid.hover_part = part;
            self.invalidate_local();
        } else if part != self.wid.hover_part {
            self.wid.hover_part = part;
            self.invalidate_local();
        }
        false
    }

    /// The pointer left the window.
    pub fn widget_leave(&mut self) {
        if self.wid.press.is_none() {
            if let Some((h, _)) = self.wid.hover.take() {
                self.wid.unhover = Some((h, Instant::now()));
                self.wid.hover_part = None;
                self.invalidate_local();
            }
        }
    }

    /// The left button let go: a widget dropped where it was dragged, or clicked.
    pub fn widget_up(&mut self, p: Pt) -> bool {
        let Some(pr) = self.wid.press.take() else { return false };
        unsafe {
            let _ = windows::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture();
        }
        if pr.moving.is_some() {
            let to = pr.rect;
            log::info!("widget {} moved to {:.0},{:.0}", pr.id, to.x, to.y);
            self.change_layout(|l, _| {
                if let Some(w) = l.widgets.iter_mut().find(|w| w.id == pr.id) {
                    w.rect = to;
                }
            });
            // (On top of the others now.)
            if let Some(i) = self.layout.widgets.iter().position(|w| w.id == pr.id) {
                let w = self.layout.widgets.remove(i);
                self.layout.widgets.push(w);
            }
            self.invalidate();
            return true;
        }
        let Some(w) = self.widget_by_id(pr.id).cloned() else { return true };
        let at = self.widget_rect(&w);
        if let Some(part) = pr.part.filter(|pt| self.part_at(&w, at, p) == Some(*pt)) {
            self.widget_click(&w, part);
        }
        self.invalidate_local();
        true
    }

    fn widget_click(&mut self, w: &Widget, part: Part) {
        match part {
            Part::Setup => match w.kind.as_str() {
                "photos" => self.widget_pick_folder(w.id),
                _ => self.widget_customize(w.id),
            },
            _ => match w.kind.as_str() {
                "calendar" => self.calendar_click(w, part),
                "photos" => self.photos_step(w.id, if part == Part::Prev { -1 } else { 1 }),
                "stocks" => {
                    if let Part::Row(i) = part {
                        self.widget_set_opt(w.id, "pick", &i.to_string());
                        self.anim_start(w.id, "chart", stocks::DRAW_S);
                        self.anim_start(w.id, "head", 0.35);
                    }
                }
                _ => {}
            },
        }
    }

    fn widget_double(&mut self, w: &Widget, part: Option<Part>) {
        match (w.kind.as_str(), part) {
            ("calendar", Some(Part::Day(z))) => {
                let (y, m, d) = cal::date(z);
                self.calendar_add_event(w.id, &cal::fmt_date(y, m, d));
            }
            ("photos", _) => {
                if let Some((p, _)) = self.wid.photos.get(&(self.cur, w.id)).and_then(|s| s.cur.as_ref()) {
                    data::open_file(p);
                }
            }
            ("calendar", _) => {}
            _ => self.widget_customize(w.id),
        }
    }

    /// A press of the right button on a widget: its menu when let go.
    pub fn widget_rdown(&mut self, p: Pt) -> bool {
        if !matches!(self.hit_test(p), Hit::Empty) {
            return false;
        }
        let Some(id) = self.widget_at(p) else { return false };
        self.wid.rpress = Some(id);
        true
    }

    pub fn widget_rup(&mut self, p: Pt) -> bool {
        let Some(id) = self.wid.rpress.take() else { return false };
        self.widget_menu(id, p);
        true
    }

    /// The wheel over a widget: a calendar's months, a photo frame's pictures.
    pub fn widget_wheel(&mut self, p: Pt, delta: i16) -> bool {
        if !matches!(self.hit_test(p), Hit::Empty) || delta == 0 {
            return false;
        }
        let Some(w) = self.widget_at(p).and_then(|id| self.widget_by_id(id)).cloned() else { return false };
        let by = if delta > 0 { -1 } else { 1 };
        match w.kind.as_str() {
            "calendar" if size_of(&w) == "l" => self.calendar_month(w.id, by),
            "photos" => self.photos_step(w.id, by),
            _ => return false,
        }
        true
    }

    /// Where a widget dragged to `r` goes: inside the work area, its edges caught by the
    /// screen's edges (a gap from them) and by the other widgets' and boxes' edges.
    fn snap_widget(&self, id: u32, r: Rect) -> Rect {
        let wa = self.work;
        let mut xs = vec![wa.x + GAP, wa.right() - GAP];
        let mut ys = vec![wa.y + GAP, wa.bottom() - GAP];
        let others = self.layout.widgets.iter().filter(|w| w.id != id).map(|w| self.widget_rect(w)).chain(self.layout.boxes.iter().map(|b| b.rect));
        for o in others {
            xs.extend([o.x, o.right(), o.x - GAP, o.right() + GAP]);
            ys.extend([o.y, o.bottom(), o.y - GAP, o.bottom() + GAP]);
        }
        let shift = unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetKeyState(0x10) } < 0;
        let best = |a: f32, b: f32, lines: &[f32]| -> f32 {
            // (The move that brings either edge onto a line, the smallest within reach.)
            let mut m: Option<f32> = None;
            for &l in lines {
                for e in [a, b] {
                    let d = l - e;
                    if d.abs() <= SNAP && m.map(|x| d.abs() < x.abs()).unwrap_or(true) {
                        m = Some(d);
                    }
                }
            }
            m.unwrap_or(0.0)
        };
        let mut out = r;
        if !shift {
            out.x += best(r.x, r.right(), &xs);
            out.y += best(r.y, r.bottom(), &ys);
        }
        out.clamp_into(&wa)
    }

    /// A spot near `r` where a new widget covers nothing (or `r` itself if none is near).
    fn free_spot(&self, r: Rect) -> Rect {
        let wa = self.work.inflate(-GAP);
        let taken: Vec<Rect> = self.layout.widgets.iter().map(|w| self.widget_rect(w)).chain(self.layout.boxes.iter().map(|b| b.rect)).collect();
        let free = |c: &Rect| !taken.iter().any(|t| t.inflate(GAP / 2.0).intersects(c));
        let r = r.clamp_into(&wa);
        if free(&r) {
            return r;
        }
        for ring in 1..40 {
            let d = ring as f32 * 24.0;
            for (dx, dy) in [(d, 0.0), (0.0, d), (-d, 0.0), (0.0, -d), (d, d), (-d, d), (d, -d), (-d, -d)] {
                let c = r.offset(dx, dy).clamp_into(&wa);
                if free(&c) {
                    return c;
                }
            }
        }
        r
    }

    // ---------------------------------------------------------------- adding and changing

    /// Add a widget of `kind` at `at` (its top-left; None: the work area's top right).
    pub fn add_widget(&mut self, kind: &str, at: Option<Pt>) {
        if !KINDS.contains(&kind) {
            return;
        }
        let mut w = Widget { kind: kind.into(), ..Default::default() };
        let (dw, dh) = dims(&w);
        let p = at.unwrap_or(Pt { x: self.work.right() - GAP - dw, y: self.work.y + GAP });
        w.rect = self.free_spot(Rect::new(p.x, p.y, dw, dh));
        let mut id = 0;
        self.change_layout(|l, _| {
            w.id = layout::alloc_id(l);
            id = w.id;
            l.widgets.push(w);
        });
        log::info!("widget {id} ({kind}) added");
        self.anim_start(id, "appear", APPEAR_S);
        self.widget_changed(id);
    }

    pub fn remove_widget(&mut self, id: u32) {
        self.change_layout(|l, _| l.widgets.retain(|w| w.id != id));
        self.wid.photos.remove(&(self.cur, id));
        self.wid.cal.remove(&id);
        self.wid.hover = None;
        self.wid.hover_part = None;
        self.widget_changed(id);
    }

    /// Size "s", "m" or "l" (its top-left corner stays; it stays on the screen).
    pub fn widget_resize(&mut self, id: u32, size: &str) {
        let wa = self.work;
        self.change_layout(|l, _| {
            if let Some(w) = l.widgets.iter_mut().find(|w| w.id == id) {
                w.size = size.into();
                let (dw, dh) = dims(w);
                w.rect = Rect::new(w.rect.x, w.rect.y, dw, dh).clamp_into(&wa);
            }
        });
        self.anim_start(id, "appear", APPEAR_S);
        self.widget_changed(id);
    }

    /// Option `k` of widget `id` set to `v` ("" = its default). A face or size that changes its
    /// shape moves the icons under it out of the way, and can be undone.
    pub fn widget_set_opt(&mut self, id: u32, k: &str, v: &str) {
        let Some(w) = self.widget_by_id(id) else { return };
        if w.opt(k) == v {
            return;
        }
        let shape = matches!(k, "face");
        let wa = self.work;
        let set = move |l: &mut MonitorLayout| {
            if let Some(w) = l.widgets.iter_mut().find(|w| w.id == id) {
                if v.is_empty() {
                    w.opts.remove(k);
                } else {
                    w.opts.insert(k.into(), v.into());
                }
                let (dw, dh) = dims(w);
                if (dw, dh) != (w.rect.w, w.rect.h) {
                    w.rect = Rect::new(w.rect.x, w.rect.y, dw, dh).clamp_into(&wa);
                }
            }
        };
        if shape {
            self.change_layout(|l, _| set(l));
        } else {
            set(&mut self.layout);
            self.save_soon();
        }
        if k == "blur" || k == "bg" {
            self.ensure_backdrops();
        }
        self.widget_changed(id);
    }

    /// Something about widget `id` changed: drawn again, its data asked for, Settings told.
    pub fn widget_changed(&mut self, _id: u32) {
        self.wid.gen += 1;
        self.widget_tick();
        if self.settings_open_request.is_some() && self.settings_sig() != self.settings_sent {
            self.send_settings(false, None);
        }
        self.invalidate();
    }

    pub fn widget_customize(&mut self, id: u32) {
        self.wid.focus = Some(id);
        self.settings_page = Some("widgets");
        self.send_settings(true, None);
    }

    pub fn widget_pick_folder(&mut self, id: u32) {
        self.wid.pick = Some(id);
        unsafe {
            let _ = windows::Win32::UI::WindowsAndMessaging::PostMessageW(Some(self.msg_hwnd), crate::events::WM_APP_PICKFOLDER, windows::Win32::Foundation::WPARAM(2), windows::Win32::Foundation::LPARAM(0));
        }
    }

    /// Where the folder picker starts for widget `id`.
    pub fn widget_pick_start(&self, id: u32) -> String {
        let f = self.widget_by_id(id).map(|w| w.opt("folder").to_string()).unwrap_or_default();
        if f.is_empty() {
            data::pictures_dir().display().to_string()
        } else {
            f
        }
    }

    pub fn widget_folder_picked(&mut self, id: u32, p: &str) {
        log::info!("widget {id}: pictures from {p}");
        self.widget_set_opt(id, "folder", p);
    }

    // ---------------------------------------------------------------- the menu

    pub fn widget_menu(&mut self, id: u32, at: Pt) {
        let Some(w) = self.widget_by_id(id).cloned() else { return };
        let l = self.lang;
        let c = |cmd: &str| format!("dbx.w.{cmd}:{id}");
        let mut v = vec![json!({ "id": c("customize"), "text": tr(l, "Customize widget", "Dostosuj widżet"), "glyph": "\u{E771}" })];
        let size = size_of(&w);
        let sizes: Vec<Value> = [("s", tr(l, "Small", "Mały")), ("m", tr(l, "Medium", "Średni")), ("l", tr(l, "Large", "Duży"))]
            .iter()
            .map(|(s, n)| json!({ "id": c(&format!("size.{s}")), "text": n, "radio": true, "checked": *s == size }))
            .collect();
        v.push(json!({ "id": c("sizemenu"), "text": tr(l, "Size", "Rozmiar"), "glyph": "\u{E740}", "children": sizes }));
        v.push(json!({ "separator": true }));
        match w.kind.as_str() {
            "clock" => {
                let a = analog(&w);
                v.push(json!({ "id": c("face"), "text": if a { tr(l, "Digital clock", "Zegar cyfrowy") } else { tr(l, "Analog clock", "Zegar analogowy") }, "glyph": "\u{E823}" }));
                v.push(json!({ "id": c("seconds"), "text": tr(l, "Seconds", "Sekundy"), "checkable": true, "checked": on(&w, "seconds", a) }));
            }
            "calendar" => {
                v.push(json!({ "id": c("addevent"), "text": tr(l, "Add an event…", "Dodaj wydarzenie…"), "glyph": "\u{E710}" }));
                v.push(json!({ "id": c("today"), "text": tr(l, "Go to today", "Przejdź do dzisiaj"), "glyph": "\u{E8D1}" }));
            }
            "weather" => {
                v.push(json!({ "id": c("place"), "text": tr(l, "Change location…", "Zmień lokalizację…"), "glyph": "\u{E707}" }));
                v.push(json!({ "id": c("refresh"), "text": tr(l, "Refresh", "Odśwież"), "glyph": "\u{E72C}" }));
            }
            "photos" => {
                v.push(json!({ "id": c("next"), "text": tr(l, "Next picture", "Następne zdjęcie"), "glyph": "\u{E893}" }));
                v.push(json!({ "id": c("open"), "text": tr(l, "Open this picture", "Otwórz to zdjęcie"), "glyph": "\u{E8A7}" }));
                v.push(json!({ "id": c("folder"), "text": tr(l, "Choose folder…", "Wybierz folder…"), "glyph": "\u{ED25}" }));
            }
            "stocks" => {
                v.push(json!({ "id": c("symbols"), "text": tr(l, "Edit symbols…", "Edytuj symbole…"), "glyph": "\u{E70F}" }));
                v.push(json!({ "id": c("refresh"), "text": tr(l, "Refresh", "Odśwież"), "glyph": "\u{E72C}" }));
            }
            _ => {}
        }
        v.push(json!({ "separator": true }));
        if self.pages_on() {
            let ch: Vec<Value> = pg::ids(&self.layout).into_iter().filter(|p| *p != self.layout.page).map(|p| json!({ "id": format!("dbx.w.topage.{p}:{id}"), "text": self.page_title(p) })).collect();
            if !ch.is_empty() {
                v.push(json!({ "id": c("pagemenu"), "text": deskboxes_i18n::t(l, deskboxes_i18n::S::MoveToPage), "glyph": crate::pages::PAGES_GLYPH, "children": ch }));
            }
        }
        v.push(json!({ "id": c("lock"), "text": tr(l, "Lock position", "Zablokuj położenie"), "glyph": "\u{E72E}", "checkable": true, "checked": w.locked, "enabled": !self.settings.lock_all }));
        v.push(json!({ "separator": true }));
        v.push(json!({ "id": c("remove"), "text": tr(l, "Remove widget", "Usuń widżet"), "glyph": "\u{E74D}" }));
        self.pages.menu_own = Some(v);
        self.show_menu(Hit::Empty, at, false, None);
    }

    /// The desktop menu's "Add widget" entries.
    pub fn add_widget_entry(&self) -> Value {
        let l = self.lang;
        let ch: Vec<Value> = [
            ("clock", tr(l, "Clock", "Zegar"), "\u{E823}"),
            ("calendar", tr(l, "Calendar", "Kalendarz"), "\u{E787}"),
            ("weather", tr(l, "Weather", "Pogoda"), "\u{E706}"),
            ("photos", tr(l, "Photos", "Zdjęcia"), "\u{EB9F}"),
            ("stocks", tr(l, "Stocks", "Notowania"), "\u{E9D2}"),
        ]
        .iter()
        .map(|(k, n, g)| json!({ "id": format!("dbx.w.add.{k}"), "text": n, "glyph": g }))
        .collect();
        json!({ "id": "dbx.w.addmenu", "text": tr(l, "Add widget", "Dodaj widżet"), "glyph": "\u{ECA5}", "children": ch })
    }

    /// A widget command from a menu ("dbx.w.<what>:<id>", or "dbx.w.add.<kind>" at `at`).
    pub fn widget_command(&mut self, cmd: &str, at: Pt) {
        let rest = &cmd["dbx.w.".len()..];
        if let Some(kind) = rest.strip_prefix("add.") {
            self.add_widget(kind, Some(at));
            return;
        }
        let Some((what, id)) = rest.rsplit_once(':') else { return };
        let Ok(id) = id.parse::<u32>() else { return };
        let Some(w) = self.widget_by_id(id).cloned() else { return };
        match what {
            "customize" | "symbols" | "place" => self.widget_customize(id),
            "remove" => self.remove_widget(id),
            "lock" => {
                let to = !w.locked;
                self.change_layout(|l, _| {
                    if let Some(w) = l.widgets.iter_mut().find(|w| w.id == id) {
                        w.locked = to;
                    }
                });
                self.widget_changed(id);
            }
            "face" => self.widget_set_opt(id, "face", if analog(&w) { "" } else { "analog" }),
            "seconds" => {
                let v = if on(&w, "seconds", analog(&w)) { "0" } else { "1" };
                self.widget_set_opt(id, "seconds", v);
            }
            "addevent" => {
                let n = data::now_in("");
                self.calendar_add_event(id, &cal::fmt_date(n.y, n.mo, n.d));
            }
            "today" => {
                self.wid.cal.remove(&id);
                self.widget_changed(id);
            }
            "refresh" => {
                for f in self.wid.weather.values_mut() {
                    f.asked = None;
                }
                for f in self.wid.quotes.values_mut() {
                    f.asked = None;
                }
                self.widget_changed(id);
            }
            "next" => self.photos_step(id, 1),
            "open" => {
                if let Some((p, _)) = self.wid.photos.get(&(self.cur, id)).and_then(|s| s.cur.as_ref()) {
                    data::open_file(p);
                }
            }
            "folder" => self.widget_pick_folder(id),
            s if s.starts_with("size.") => self.widget_resize(id, &s[5..]),
            s if s.starts_with("topage.") => {
                if let Ok(to) = s[7..].parse::<u32>() {
                    self.change_layout(|l, g| {
                        pg::move_widget_to_page(l, id, to, g);
                    });
                    self.widget_changed(id);
                }
            }
            _ => {}
        }
    }

    // ---------------------------------------------------------------- time and data

    /// Draw the clocks again, fetch what is due, show the next pictures; again when the next
    /// of those is due (the next second or minute at most).
    pub fn widget_tick(&mut self) {
        let (mut any, mut secs, mut fx, mut slow, mut pulse) = (false, false, false, false, false);
        let mut visit = |a: &mut App| {
            a.widget_due();
            any |= !a.layout.widgets.is_empty();
            secs |= a.layout.widgets.iter().any(|w| w.kind == "clock" && on(w, "seconds", analog(w)));
            // Moving pictures: the weather's effects, a slideshow's pan and zoom.
            let shown = a.settings.show_icons && !a.is_above();
            fx |= shown && a.layout.widgets.iter().any(|w| a.weather_lives(w));
            slow |= shown && a.layout.widgets.iter().any(|w| w.kind == "photos" && w.opt("transition") == "kenburns" && a.moves(w));
            pulse |= shown && a.layout.widgets.iter().any(|w| w.kind == "stocks" && a.moves(w) && a.stocks_live(w));
        };
        if self.multi_screen() {
            self.for_each_screen(&mut visit);
        } else {
            visit(self);
        }
        if !any {
            self.wid.armed = None;
            return;
        }
        // The next tick: the next second (a clock with seconds), else the next minute; a
        // picture due sooner sooner.
        let n = data::now_in("");
        let mut ms = if secs { 1000 - n.ms as u64 + 5 } else { (60 - n.s as u64) * 1000 - n.ms as u64 + 20 };
        let now = Instant::now();
        for p in self.wid.photos.values() {
            if let Some(t) = p.next_at {
                ms = ms.min(t.saturating_duration_since(now).as_millis() as u64 + 10);
            }
        }
        // (About 30 frames a second for raindrops, 15 for a slow zoom; a look each second
        // while something covers them.)
        if fx || slow || pulse {
            ms = ms.min(if effects_paused_for(self.hwnd) {
                1000
            } else if fx {
                33
            } else if pulse {
                50
            } else {
                66
            });
        }
        self.wid.anims.borrow_mut().retain(|_, (t0, d)| t0.elapsed().as_secs_f32() < *d);
        self.wid.flash.retain(|_, (t0, _)| t0.elapsed().as_secs_f32() < FLASH_S);
        self.wid.armed = Some(now + Duration::from_millis(ms));
        unsafe {
            windows::Win32::UI::WindowsAndMessaging::SetTimer(Some(self.msg_hwnd), T_WIDGET, ms.clamp(30, 60_000) as u32, None);
        }
        self.invalidate();
    }

    /// This screen's widgets: their sizes kept right, their data asked for when due.
    fn widget_due(&mut self) {
        // (A widget kept from an older build, or a kind's size changed: its size now.)
        let mut fix = false;
        for w in self.layout.widgets.iter_mut() {
            let (dw, dh) = dims(w);
            if (w.rect.w, w.rect.h) != (dw, dh) {
                w.rect.w = dw;
                w.rect.h = dh;
                fix = true;
            }
        }
        if fix {
            layout::settle(&mut self.layout, &self.grid);
            self.save_soon();
        }
        let widgets = self.layout.widgets.clone();
        let now = Instant::now();
        for w in &widgets {
            match w.kind.as_str() {
                "weather" => {
                    let Some((key, lat, lon, f)) = weather::key_of(w) else { continue };
                    let e = self.wid.weather.entry(key.clone()).or_default();
                    // Every 20 minutes (5 after a failure).
                    let every = if e.got.is_some() && e.err.is_none() { 20 * 60 } else { 5 * 60 };
                    if !e.busy && e.asked.map(|t| now.duration_since(t).as_secs() >= every).unwrap_or(true) {
                        e.busy = true;
                        e.asked = Some(now);
                        data::fetch_weather(key, lat, lon, f);
                    }
                }
                "stocks" => {
                    let syms = stocks::symbols(w);
                    if syms.is_empty() {
                        continue;
                    }
                    let key = syms.join(",");
                    let e = self.wid.quotes.entry(key.clone()).or_default();
                    if !e.busy && e.asked.map(|t| now.duration_since(t).as_secs() >= 5 * 60).unwrap_or(true) {
                        e.busy = true;
                        e.asked = Some(now);
                        data::fetch_quotes(key, syms);
                    }
                }
                "photos" => self.photos_due(w),
                _ => {}
            }
        }
    }

    pub fn widget_got(&mut self, g: Got) {
        match g {
            Got::Places { query, list } => {
                // (An answer to words typed before the last ones: the list picked from is the newest.)
                if query != self.wid.places.1 {
                    return;
                }
                let id = self.wid.places.0;
                let shown: Vec<Value> = list.iter().map(|p| json!({ "name": p.name, "area": p.area })).collect();
                self.wid.places.2 = list;
                if let Some(h) = self.host.clone() {
                    let _ = h.send("places", json!({ "box": id, "query": query, "list": shown }));
                }
                return;
            }
            Got::Weather { key, res } => {
                let e = self.wid.weather.entry(key.clone()).or_default();
                e.busy = false;
                match res {
                    Ok(w) => {
                        e.got = Some(w);
                        e.err = None;
                        // (New weather: the forecast comes in again.)
                        let ids: Vec<u32> = self.layout.widgets.iter().filter(|w| w.kind == "weather" && weather::key_of(w).map(|k| k.0).as_deref() == Some(key.as_str())).map(|w| w.id).collect();
                        for id in ids {
                            self.anim_start(id, "forecast", weather::IN_S);
                        }
                    }
                    Err(x) => e.err = Some(x),
                }
            }
            Got::Quotes { key, res } => {
                let e = self.wid.quotes.entry(key.clone()).or_default();
                e.busy = false;
                let first = e.got.is_none();
                match res {
                    Ok(q) => {
                        let now = Instant::now();
                        for n in &q {
                            if let Some(o) = e.got.as_ref().and_then(|v| v.iter().find(|o| o.symbol == n.symbol)).filter(|o| (o.price - n.price).abs() > 1e-9) {
                                self.wid.flash.insert(n.symbol.clone(), (now, n.price > o.price));
                            }
                        }
                        e.got = Some(q);
                        e.err = None;
                        if first {
                            let ids: Vec<u32> = self.layout.widgets.iter().filter(|w| w.kind == "stocks" && stocks::symbols(w).join(",") == key).map(|w| w.id).collect();
                            for id in ids {
                                self.anim_start(id, "chart", stocks::DRAW_S);
                            }
                        }
                    }
                    Err(x) => e.err = Some(x),
                }
            }
            Got::PhotoList { id, gen, files } => self.photos_listed(id, gen, files),
            Got::Photo { id, gen, path, img } => self.photo_decoded(id, gen, path, img),
        }
        self.wid.gen += 1;
        self.invalidate();
    }

    // ---------------------------------------------------------------- Settings

    pub fn widgets_sig(&self) -> String {
        serde_json::to_string(&(&self.layout.widgets, &self.settings.calendar)).unwrap_or_default()
    }

    /// The widgets page's data: the page's widgets with what they show now.
    pub fn widgets_json(&mut self) -> Value {
        let list: Vec<Value> = self
            .layout
            .widgets
            .iter()
            .map(|w| {
                // (Until changed here, its glass is the boxes' default: shown as its own.)
                let style = match bg_of(w) {
                    Bg::Glass => json!({ "color": w.opt("color"), "opacity": w.opt("opacity").parse::<f32>().unwrap_or(0.6), "blur": w.opt("blur").parse::<f32>().unwrap_or(60.0) }),
                    _ => {
                        let st = &self.settings.default_style;
                        json!({ "color": hex_of(st), "opacity": st.opacity, "blur": st.blur })
                    }
                };
                let folder = if w.opt("folder").is_empty() { data::pictures_dir().display().to_string() } else { w.opt("folder").to_string() };
                json!({
                    "id": w.id, "kind": w.kind, "size": size_of(w), "locked": w.locked, "background": bg_of(w) != Bg::None,
                    "opts": w.opts,
                    "face": if analog(w) { "analog" } else { "digital" },
                    "seconds": on(w, "seconds", analog(w)),
                    "date": on(w, "date", true),
                    "numbers": on(w, "numbers", false),
                    "sky": on(w, "sky", false),
                    "shuffle": on(w, "shuffle", true),
                    "sub": on(w, "sub", true),
                    "caption": on(w, "caption", false),
                    "shadow": on(w, "shadow", true),
                    "anim": on(w, "anim", true),
                    "effects": on(w, "effects", true),
                    "weeks": on(w, "weeks", false),
                    "redDays": on(w, "red", true),
                    "units": weather::units(w),
                    "folder": folder,
                    "symbols": stocks::symbols(w).join(", "),
                    "style": style,
                })
            })
            .collect();
        let events: Vec<Value> = self.settings.calendar.events.iter().map(|e| json!({ "date": e.date, "time": e.time, "title": e.title, "yearly": e.yearly })).collect();
        json!({
            "list": list,
            "focus": self.wid.focus.take(),
            "eventDate": self.wid.event_date.take(),
            "calendar": { "holidays": self.settings.calendar.holidays, "region": data::country(), "events": events },
        })
    }

    /// A change made on Settings' widgets page (`id`: the widget's).
    pub fn apply_widget_setting(&mut self, key: &str, id: u32, val: &Value) {
        let s = match val {
            Value::String(s) => s.trim().to_string(),
            Value::Bool(b) => (if *b { "1" } else { "0" }).to_string(),
            Value::Number(n) => n.to_string(),
            _ => String::new(),
        };
        match key {
            "add" => self.add_widget(&s, None),
            "remove" => self.remove_widget(id),
            "size" => self.widget_resize(id, &s),
            "locked" => {
                let to = s == "1";
                self.change_layout(|l, _| {
                    if let Some(w) = l.widgets.iter_mut().find(|w| w.id == id) {
                        w.locked = to;
                    }
                });
                self.widget_changed(id);
            }
            "placeQuery" => {
                self.wid.places.0 = id;
                self.wid.places.1 = s.clone();
                if s.chars().count() >= 2 {
                    data::search_places(s, if self.lang == Lang::Pl { "pl" } else { "en" });
                }
            }
            "place" => {
                let i = val.as_u64().unwrap_or(u64::MAX) as usize;
                let Some(p) = self.wid.places.2.get(i).cloned() else { return };
                log::info!("widget {id}: place {}", p.name);
                for (k, v) in [("place", p.name.clone()), ("lat", format!("{:.4}", p.lat)), ("lon", format!("{:.4}", p.lon)), ("tz", p.tz.clone())] {
                    self.widget_set_opt(id, k, &v);
                }
            }
            "clearPlace" => {
                for k in ["place", "lat", "lon", "tz"] {
                    self.widget_set_opt(id, k, "");
                }
            }
            "folder" => self.widget_pick_folder(id),
            "symbols" => {
                let v: Vec<String> = s.split([',', ' ', ';']).map(|x| x.trim().to_uppercase()).filter(|x| !x.is_empty()).take(8).collect();
                self.widget_set_opt(id, "symbols", &v.join(","));
            }
            // On: its own glass again if it had one, else the boxes'.
            "background" => {
                let own = self.widget_by_id(id).map(|w| ["color", "opacity", "blur"].iter().any(|k| !w.opt(k).is_empty())).unwrap_or(false);
                self.widget_set_opt(id, "bg", if s != "1" { "none" } else if own { "glass" } else { "boxes" });
            }
            // A change to the boxes' glass it had makes it its own (starting from theirs).
            "color" | "opacity" | "blur" => {
                if self.widget_by_id(id).map(bg_of) != Some(Bg::Glass) {
                    let st = self.settings.default_style.clone();
                    for (k, v) in [("color", hex_of(&st)), ("opacity", st.opacity.to_string()), ("blur", st.blur.to_string()), ("bg", "glass".into())] {
                        self.widget_set_opt(id, k, &v);
                    }
                }
                self.widget_set_opt(id, key, &s);
            }
            k if k.starts_with("opt.") => self.widget_set_opt(id, &k[4..], &s),
            _ => {}
        }
    }

    pub fn apply_calendar_setting(&mut self, key: &str, val: &Value) {
        let c = &mut self.settings.calendar;
        match key {
            "holidays" => c.holidays = val.as_str().unwrap_or("").to_string(),
            "addEvent" => {
                let title = val["title"].as_str().unwrap_or("").trim().to_string();
                let Some((y, m, d)) = cal::parse_date(val["date"].as_str().unwrap_or("")) else { return };
                if title.is_empty() {
                    return;
                }
                let time = val["time"].as_str().unwrap_or("").trim().to_string();
                c.events.push(CalEvent { date: cal::fmt_date(y, m, d), time, title, yearly: val["yearly"].as_bool().unwrap_or(false) });
                c.events.sort_by(|a, b| (&a.date, &a.time).cmp(&(&b.date, &b.time)));
            }
            "removeEvent" => {
                let i = val.as_u64().unwrap_or(u64::MAX) as usize;
                if i < c.events.len() {
                    c.events.remove(i);
                }
            }
            _ => return,
        }
        self.save_settings_soon();
        self.widget_changed(0);
    }

    /// Settings › Widgets with its "add an event" on day `date`.
    fn calendar_add_event(&mut self, id: u32, date: &str) {
        self.wid.event_date = Some(date.to_string());
        self.widget_customize(id);
    }
}
