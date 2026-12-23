//! Finding icons. A search field floats at the bottom (or top) of the desktop: always there and
//! quiet (a little see-through) until the pointer comes near or someone types; a click or any
//! typing on the desktop opens it (Ctrl+F too). A box can also be searched on its own from the
//! magnifier in its title. While searching, matches stay bright and everything else fades (or,
//! with "Hide the others", goes, and the matches in each box close up); rolled-up boxes with
//! matches open; the best match is selected, ↑/↓ (or Tab) step through the matches, Enter opens
//! the current one, Esc ends the search.
//!
//! The pill's menu can move it anywhere or lock its position. Drag its ends to resize it;
//! narrow enough, it becomes a round magnifier at rest.
//!
//! The field opens into a panel (Settings › Search): how many were found and "Hide the others",
//! type filters (chips), the matches best first (a click shows one, a double-click opens it), and
//! "Make a box of these" / "Move to a box…".

mod motion;

use crate::app::{ease_out, header_h, App, Drag, Hit, PAD};
use crate::textedit::TextEdit;
use crate::appearance::{glass_alpha, ink, mix, readable};
use deskboxes_core::find::{Folded, Query, Scratch};
use deskboxes_core::*;
use deskboxes_i18n::{t, S};
use deskboxes_render::{self as r, rgba, Color, Dc, RectF};
use serde_json::json;
use std::collections::HashSet;
use std::time::{Duration, Instant};
use windows::core::PCWSTR;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

pub use deskboxes_core::find::fold;

/// Width change of the pill when it opens or closes, s.
const PILL_ANIM_S: f32 = 0.16;
/// The pill's fade between quiet and full, s.
const PILL_FADE_S: f32 = 0.12;
/// Non-matching icons fading out, s.
const DIM_S: f32 = 0.15;
/// Its height at the usual size (Settings › Search › Size: 30, 34, 42).
const PILL_H: f32 = 34.0;
const PILL_IDLE_W: f32 = 210.0;
/// Narrowest the pill can be dragged; dragged narrower than `PILL_COLLAPSE_W`, it becomes a
/// round magnifier (and wider again, a field).
const PILL_MIN_W: f32 = 120.0;
const PILL_COLLAPSE_W: f32 = 80.0;
/// How far in from its ends the pill can be held to change its width, DIPs.
const PILL_EDGE: f32 = 5.0;
/// `Drag::Pill`'s `end` for a press on the idle field: a move once it is dragged, a click (the
/// field opens) if it is let go where it was.
const PILL_PRESS: i8 = 2;
/// How strongly non-matches show while searching.
const DIM_ALPHA: f32 = 0.22;
/// The quiet pill's opacity.
const IDLE_ALPHA: f32 = 0.62;
/// The panel sliding out of the field (and back), s; "Hide the others" fading, s.
const PANEL_S: f32 = 0.16;
const HIDE_S: f32 = 0.16;
const PANEL_GAP: f32 = 8.0;
const PANEL_PAD: f32 = 8.0;
const PANEL_R: f32 = 12.0;
const HEAD_H: f32 = 32.0;
const CHIPS_H: f32 = 34.0;
const ROW_H: f32 = 40.0;
const FOOT_H: f32 = 42.0;
const MAX_ROWS: usize = 7;

/// The type filters: the sorting rules' category and its name.
const CHIPS: [(&str, S); 9] = [
    ("folders", S::ChipFolders),
    ("documents", S::ChipDocuments),
    ("images", S::ChipPictures),
    ("games", S::ChipGames),
    ("programs", S::ChipApps),
    ("videos", S::ChipVideos),
    ("music", S::ChipMusic),
    ("archives", S::ChipArchives),
    ("weblinks", S::ChipWeb),
];

/// Keep the same category rules as sorting, including Games taking precedence over Apps.
fn chip_mask(it: &Item) -> u16 {
    let mut mask = 0;
    let matches = rules::category_matcher(it);
    for (i, (cat, _)) in CHIPS.iter().enumerate() {
        if matches(cat) && (*cat != "programs" || !matches("games")) {
            mask |= 1 << i;
        }
    }
    mask
}

fn count_chips(
    items: &deskboxes_core::fast::FastMap<ItemKey, Item>,
    cache: &mut deskboxes_core::fast::FastMap<ItemKey, u16>,
    found: &mut Vec<(ItemKey, u32)>,
    filter: Option<&str>,
) -> [usize; CHIPS.len()] {
    let mut counts = [0; CHIPS.len()];
    if cache.is_empty() { cache.reserve(found.len()); }
    let selected = CHIPS.iter().position(|(cat, _)| Some(*cat) == filter);
    found.retain(|(k, _)| {
        let mask = match cache.get(k) {
            Some(m) => *m,
            None => {
                let Some(it) = items.get(k) else { return false };
                let m = chip_mask(it);
                cache.insert(k.clone(), m);
                m
            }
        };
        let mut bits = mask;
        while bits != 0 {
            counts[bits.trailing_zeros() as usize] += 1;
            bits &= bits - 1;
        }
        selected.is_none_or(|i| mask & (1 << i) != 0)
    });
    counts
}

/// Something in the panel the pointer can be on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PanelCtl {
    Toggle,
    /// A chip: its category (None: All).
    Chip(Option<&'static str>),
    /// A row of the list: a match (or, choosing where to move them, a box), by index.
    Row(usize),
    Make,
    Move,
    Cancel,
}

/// Where the panel's parts are (at rest; drawing slides and fades it).
pub struct Panel {
    pub frame: Rect,
    pub toggle: Option<Rect>,
    pub chips: Vec<(Option<&'static str>, String, Rect)>,
    /// The rows' area, how many rows fit and how many there are.
    pub list: Option<Rect>,
    pub rows: usize,
    pub count: usize,
    pub make: Option<Rect>,
    pub mv: Option<Rect>,
    pub cancel: Option<Rect>,
}

pub struct Search {
    pub ed: TextEdit,
    /// The field being moved easing into a snap, as a box does.
    pub snap: crate::app::SnapEase,
    /// Keys go to the search field.
    pub focused: bool,
    /// None: the whole desktop; Some(box): that box only (its field is in its title).
    pub scope: Option<u32>,
    /// The pointer is on the pill / on its clear button.
    pub hover: bool,
    pub hover_x: bool,
    pub hover_t: Instant,
    /// The pill is open (wide); since when.
    pub open: bool,
    pub open_t: Instant,
    /// Keep a width chosen while open until the next search opens.
    pub open_width: Option<f32>,
    /// Since when non-matches are fading (a query was typed).
    pub dim_t: Option<Instant>,
    pub caret_on: bool,
    pub hi: Option<u16>,
    /// Matches in the order they are stepped through (best first), and the same as a set.
    pub matches: Vec<ItemKey>,
    pub set: HashSet<ItemKey>,
    pub cur: usize,
    /// The searched box's icons, cached per box and generation.
    pub scope_items: std::cell::RefCell<Option<(u32, u64, u64, HashSet<ItemKey>)>>,
    /// The type filter chosen (a chip), and the categories the query's matches fall in, with
    /// how many (before the filter).
    pub filter: Option<&'static str>,
    pub chips: Vec<(&'static str, usize)>,
    /// Counts changes of the matches (boxes closing up their matches redo their order).
    pub gen: u64,
    /// The panel is out; since when (sliding).
    pub panel: bool,
    pub panel_t: Instant,
    /// The list scrolled down by, DIPs (where it is going: see `search_scroll_shown`).
    pub scroll: f32,
    /// Where the list was when it last started gliding, and when (smooth scrolling).
    pub scroll_from: Option<(f32, Instant)>,
    pub hover_ctl: Option<PanelCtl>,
    /// Choosing the box to move the matches to (the list shows boxes).
    pub picking: bool,
    /// The box chosen with the keyboard while picking (Up, Down, Enter).
    pub pick_cur: usize,
    /// "Hide the others" turned on or off; since when (fading).
    pub hide_t: Instant,
    /// Filtering applied to the current match set, before the next edit.
    hiding: bool,
    motion: Option<motion::Motion>,
    query: Query,
    highlights: std::cell::RefCell<std::collections::HashMap<ItemKey, Vec<std::ops::Range<u32>>>>,
    /// The lines the pill snapped to while it is dragged.
    pub guides: Vec<layout::Guide>,
    /// Names folded for matching, kept between keystrokes: per icon, the display name and file
    /// name they were made from, the display name's and the file name's (None: it folds the same).
    pub folded: std::collections::HashMap<ItemKey, FoldedName>,
    // A scan replaces item metadata. A thumbnail alone cannot change categories.
    pub(crate) categories: deskboxes_core::fast::FastMap<ItemKey, u16>,
}

/// An icon's names, folded for matching.
pub struct FoldedName {
    display: String,
    parsing: String,
    name: Folded,
    file: Option<Folded>,
}

#[cfg(all(debug_assertions, feature = "settings-check"))]
impl Search {
    /// What it moves is where it goes (for the settings check).
    pub fn settle(&mut self) {
        self.motion = None;
        self.snap.reset();
    }
}

impl Default for Search {
    fn default() -> Self {
        let past = Instant::now() - Duration::from_secs(5);
        Search {
            ed: TextEdit::new(""),
            snap: Default::default(),
            focused: false,
            scope: None,
            scope_items: Default::default(),
            hover: false,
            hover_x: false,
            hover_t: past,
            open: false,
            open_t: past,
            open_width: None,
            dim_t: None,
            caret_on: true,
            hi: None,
            matches: vec![],
            set: HashSet::new(),
            cur: 0,
            filter: None,
            chips: vec![],
            gen: 0,
            panel: false,
            panel_t: past,
            scroll: 0.0,
            scroll_from: None,
            hover_ctl: None,
            picking: false,
            pick_cur: 0,
            hide_t: past,
            hiding: false,
            motion: None,
            query: Query::default(),
            highlights: Default::default(),
            guides: vec![],
            folded: Default::default(),
            categories: Default::default(),
        }
    }
}

/// How the field and its list look, resolved (`App::pill_look`). Colors are opaque; what is
/// drawn takes their alpha from `opacity` and the fades.
#[derive(Clone, Copy)]
pub(crate) struct PillLook {
    pub light: bool,
    pub scheme: bool,
    pub bg: Color,
    pub fg: Color,
    pub accent: Color,
    pub on_accent: Color,
    /// The scheme's own outline color, if it has one.
    pub border: Option<Color>,
    pub opacity: f32,
    /// How much it shows at rest.
    pub rest: f32,
    /// Its corners: 0 square, 1 round ends.
    pub round: f32,
    pub blur: bool,
    pub shadow: bool,
    pub outline: Option<(Color, f32)>,
}

impl PillLook {
    /// Windows' colors, as it always looked.
    fn windows(light: bool) -> PillLook {
        let (ar, ag, ab) = crate::app::accent();
        PillLook {
            light,
            scheme: false,
            bg: if light { rgba(0xF9, 0xF9, 0xF9, 1.0) } else { rgba(0x2B, 0x2B, 0x2B, 1.0) },
            fg: if light { rgba(0, 0, 0, 0.9) } else { rgba(255, 255, 255, 1.0) },
            accent: rgba(ar, ag, ab, 1.0),
            on_accent: if light { rgba(255, 255, 255, 1.0) } else { rgba(0, 0, 0, 1.0) },
            border: None,
            opacity: if light { 0.92 } else { 0.88 },
            rest: IDLE_ALPHA,
            round: 1.0,
            blur: true,
            shadow: true,
            outline: None,
        }
    }

    /// Account for the wallpaper at low opacity, including a nearly transparent
    /// field over wallpaper of the opposite tone.
    fn on_glass(mut self, app: &App, rect: Rect, opacity: f32) -> Self {
        let surface = crate::appearance::surface(
            |wall| mix(wall, self.bg, opacity),
            || app.wall_color_at(Pt { x: rect.x + rect.w * 0.5, y: rect.y + rect.h * 0.5 }),
        );
        self.bg = surface;
        self.fg = readable(self.fg, surface, 4.5);
        self
    }

    /// Its text color at alpha `a`.
    fn text(&self, a: f32) -> Color {
        Color { a: self.fg.a * a, ..self.fg }
    }

    /// A faint fill of the text's color (hover, chips, secondary buttons).
    fn soft(&self, a: f32) -> Color {
        Color { a: a * if self.light { 1.0 } else { 1.1 }, ..self.fg }
    }
}

/// "#RRGGBB" as an opaque color.
fn hex(s: &str) -> Option<Color> {
    let ok = s.len() == 7 && s.starts_with('#') && s[1..].chars().all(|c| c.is_ascii_hexdigit());
    let ch = |i: usize| u8::from_str_radix(&s[i..i + 2], 16).unwrap_or(0);
    ok.then(|| rgba(ch(1), ch(3), ch(5), 1.0))
}

fn rf(x: Rect) -> RectF {
    RectF {
        left: x.x,
        top: x.y,
        right: x.right(),
        bottom: x.bottom(),
    }
}

/// From `from` to 1 over `s` seconds since `t0` (`on`), or back to 0.
fn eased(on: bool, t0: Instant, s: f32) -> f32 {
    let e = ease_out(t0.elapsed().as_secs_f32() / s);
    if on {
        e
    } else {
        1.0 - e
    }
}

/// Restart a reversible animation from where it is now.
fn flip(t0: &mut Instant, s: f32) {
    let done = (t0.elapsed().as_secs_f32() / s).min(1.0);
    *t0 = Instant::now() - Duration::from_secs_f32((1.0 - done) * s);
    crate::anim::set(true);
}

impl App {
    pub fn search_query(&self) -> String {
        self.search.ed.string()
    }

    /// Something is being looked for: words, a `pdf:`, or a type filter.
    fn searching(&self) -> bool {
        !self.search.ed.text.iter().all(|c| c.is_whitespace()) || self.search.filter.is_some()
    }

    /// The field is in the top half of the screen (Settings › Search, or dragged there): its
    /// panel opens downwards.
    pub fn search_on_top(&self) -> bool {
        if let Drag::Pill { preview: Some(r), .. } = self.drag {
            return r.y + r.h / 2.0 < self.work.y + self.work.h / 2.0;
        }
        match self.settings.search.at {
            Some([_, fy]) => fy < 0.5,
            None => self.settings.search.position == "top",
        }
    }

    /// The pill's width at rest: as dragged, or a round magnifier.
    fn pill_idle_w(&self) -> f32 {
        let s = &self.settings.search;
        if s.collapsed {
            self.pill_h()
        } else if s.width > 0.0 {
            s.width.clamp(PILL_MIN_W, self.pill_max_w())
        } else {
            PILL_IDLE_W
        }
    }

    /// For Settings › Search: its width at rest, the widest it can be, and the usual width.
    pub(crate) fn pill_rest_w(&self) -> f32 {
        if self.settings.search.collapsed { PILL_IDLE_W } else { self.pill_idle_w() }
    }
    pub(crate) fn pill_max_w_now(&self) -> f32 {
        self.pill_max_w()
    }
    pub(crate) fn pill_usual_w(&self) -> f32 {
        PILL_IDLE_W
    }

    /// The scheme chosen for it has colors (the window's or the menus' may be Windows' own).
    pub(crate) fn pill_scheme_ok(&self) -> bool {
        self.search_scheme().is_some()
    }

    /// Its background's opacity when none was chosen.
    pub(crate) fn pill_opacity_default(&self) -> f32 {
        match self.search_scheme() {
            Some(_) => 0.92,
            None => PillLook::windows(self.light).opacity,
        }
    }

    /// Its height (Settings › Search › Size).
    pub(crate) fn pill_h(&self) -> f32 {
        match self.settings.search.look("size") {
            "s" => 30.0,
            "l" => 42.0,
            _ => PILL_H,
        }
    }

    /// The text format of its words, for its size.
    fn pill_tf(&self) -> &windows::Win32::Graphics::DirectWrite::IDWriteTextFormat {
        match self.settings.search.look("size") {
            "s" => &self.search_tf_small,
            "l" => &self.search_tf_large,
            _ => &self.search_tf,
        }
    }

    /// Where its words start: past the magnifier.
    fn pill_text_x(&self) -> f32 {
        self.pill_h() + 4.0
    }

    fn pill_max_w(&self) -> f32 {
        (self.work.w - 16.0).clamp(PILL_MIN_W, 1200.0)
    }

    fn pill_wide_w(&self) -> f32 {
        (self.work.w * 0.5).clamp(PILL_IDLE_W, 440.0).max(self.pill_idle_w())
    }

    /// The pill's middle: where it was dragged, or the middle of the bottom (top) of the screen.
    fn pill_center(&self) -> Pt {
        let w = self.work;
        match self.settings.search.at {
            Some([fx, fy]) => Pt { x: w.x + fx * w.w, y: w.y + fy * w.h },
            None if self.settings.search.position == "top" => Pt { x: w.x + w.w / 2.0, y: w.y + 14.0 + self.pill_h() / 2.0 },
            None => Pt { x: w.x + w.w / 2.0, y: w.bottom() - 16.0 - self.pill_h() / 2.0 },
        }
    }

    /// A pill `w` wide around `c`, kept on the screen.
    fn pill_rect_at(&self, c: Pt, w: f32) -> Rect {
        let k = self.work;
        let h = self.pill_h();
        let x = (c.x - w / 2.0).clamp(k.x + 4.0, (k.right() - 4.0 - w).max(k.x + 4.0));
        let y = (c.y - h / 2.0).clamp(k.y + 4.0, (k.bottom() - 4.0 - h).max(k.y + 4.0));
        Rect::new(x.round(), y.round(), w.round(), h)
    }

    /// The pill, where it is drawn now (its width eases between quiet and open).
    pub fn pill_rect(&self) -> Rect {
        // (Moved onto a snap, or let go mid-glide: easing the last few DIPs in.)
        let o = self.search.snap.offset();
        if let Drag::Pill { preview: Some(r), .. } = self.drag {
            return r.offset(o.x, o.y);
        }
        let idle = self.pill_idle_w();
        // (On a smaller screen now: no wider than it.)
        let wide = self.search.open_width.unwrap_or_else(|| self.pill_wide_w()).min(self.pill_max_w().max(PILL_IDLE_W));
        let t = ease_out(self.search.open_t.elapsed().as_secs_f32() / PILL_ANIM_S);
        let (a, b) = if self.search.open { (idle, wide) } else { (wide, idle) };
        self.pill_rect_at(self.pill_center(), a + (b - a) * t).offset(o.x, o.y)
    }

    pub fn pill_locked(&self) -> bool {
        self.settings.search.position_locked(self.settings.lock_all)
    }

    /// The resize edge under the pointer (-1 left, 1 right).
    fn pill_edge(&self, p: Pt) -> Option<i8> {
        if self.pill_locked() || !self.on_field(p) {
            return None;
        }
        let r = self.pill_rect();
        if p.x < r.x + PILL_EDGE {
            Some(-1)
        } else if p.x > r.right() - PILL_EDGE {
            Some(1)
        } else {
            None
        }
    }

    pub fn pill_cursor(&self, p: Pt) -> Option<PCWSTR> {
        if !self.pill_locked() {
            if let Drag::Pill { end, preview, .. } = self.drag {
                return Some(match end {
                    0 => IDC_SIZEALL,
                    PILL_PRESS if preview.is_some() => IDC_SIZEALL,
                    PILL_PRESS => IDC_IBEAM,
                    _ => IDC_SIZEWE,
                });
            }
        }
        self.on_field(p).then(|| if self.pill_edge(p).is_some() { IDC_SIZEWE } else { IDC_IBEAM })
    }

    /// One click in the field focuses it, or clears it at the clear button.
    fn pill_focus_at(&mut self, p: Pt) {
        if self.searching() && self.search.scope.is_none() && self.pill_clear_rect().contains(p) {
            self.close_search();
            self.open_search(None);
        } else {
            self.open_search(None);
            self.search_caret_to(p);
        }
    }

    pub fn pill_down(&mut self, p: Pt, dbl: bool) -> bool {
        if !self.on_field(p) {
            return false;
        }
        if let Some(end) = self.pill_edge(p).filter(|_| !dbl) {
            self.end_rename(true);
            self.drag = Drag::Pill { start: p, orig: self.pill_rect(), end, preview: None };
            unsafe {
                let _ = SetFocus(Some(self.hwnd));
                SetCapture(self.hwnd);
            }
        } else if !dbl && !self.pill_locked() && !self.searching() {
            // The idle field: dragged, it moves (no need for its menu's Move); let go where it
            // was, it opens.
            self.end_rename(true);
            self.drag = Drag::Pill { start: p, orig: self.pill_rect(), end: PILL_PRESS, preview: None };
            unsafe {
                let _ = SetFocus(Some(self.hwnd));
                SetCapture(self.hwnd);
            }
        } else {
            self.pill_focus_at(p);
        }
        true
    }

    pub fn pill_menu(&mut self, p: Pt) {
        let l = self.lang;
        self.pages.menu_own = Some(vec![
            json!({ "id": "dbx.search.lock", "text": t(l, S::LockInPlace), "glyph": "\u{E72E}", "checkable": true, "checked": self.settings.search.locked, "enabled": !self.settings.lock_all }),
            json!({ "separator": true }),
            json!({ "id": "dbx.search.settings", "text": t(l, S::SearchSettings), "glyph": Self::SETTINGS_GLYPH }),
        ]);
        self.show_menu(Hit::Empty, p, false, None);
    }

    pub fn pill_command(&mut self, cmd: &str) {
        match cmd {
            "dbx.search.lock" if !self.settings.lock_all => {
                self.settings.search.locked = !self.settings.search.locked;
                self.cancel_pill_drag();
                self.save_settings_soon();
                self.invalidate();
            }
            "dbx.search.settings" => {
                self.settings_page = Some("search".into());
                self.send_settings(true, None);
            }
            _ => {}
        }
    }

    /// Move or resize a preview. The saved position changes only when it is put down.
    pub fn pill_drag_move(&mut self, p: Pt) -> bool {
        let Drag::Pill { start, orig, end, preview } = self.drag else { return false };
        if self.pill_locked() {
            self.cancel_pill_drag();
            return true;
        }
        let dx = p.x - start.x;
        let went = if end == PILL_PRESS { dx.abs().max((p.y - start.y).abs()) } else { dx.abs() };
        if end != 0 && preview.is_none() && went < 4.0 {
            return true;
        }
        let k = self.work;
        // Hold Alt to bypass snapping.
        let snap = self.settings.search.look("snap") != "off" && unsafe { GetKeyState(VK_MENU.0 as i32) } >= 0;
        let was_guides = std::mem::take(&mut self.search.guides);
        if preview.is_none() {
            self.search.snap.reset();
        }
        let mut raw_at = None;
        let (c, w) = if end == 0 || end == PILL_PRESS {
            let at = orig.offset(dx, p.y - start.y);
            raw_at = Some(at);
            let r = if snap {
                let others: Vec<Rect> = self.layout.boxes.iter().map(|b| b.rect).collect();
                let (r, mut g) = layout::snap_guided(at, &others, &k, 16.0, 8.0);
                // (Kept on the line it was on until taken clearly away: its guide with it.)
                let (r, kept) = self.search.snap.hold(at, r, 8.0 * crate::app::SNAP_RELEASE);
                for (axis, keep) in kept.iter().enumerate() {
                    if *keep {
                        g.retain(|x| matches!(x, layout::Guide::V(_)) != (axis == 0));
                        g.extend(was_guides.iter().filter(|x| matches!(x, layout::Guide::V(_)) == (axis == 0)));
                    }
                }
                self.search.guides = g;
                r
            } else {
                at
            };
            (Pt { x: r.x + r.w / 2.0, y: r.y + r.h / 2.0 }, r.w)
        } else {
            let raw = if end > 0 { orig.w + dx } else { orig.w - dx };
            let collapse = raw < PILL_COLLAPSE_W;
            // Snap to steps of 20 and to the usual width.
            let raw = if snap && !collapse {
                let step = (raw / 20.0).round() * 20.0;
                if (raw - PILL_IDLE_W).abs() <= 6.0 { PILL_IDLE_W } else if (raw - step).abs() <= 4.0 { step } else { raw }
            } else {
                raw
            };
            let w = if collapse { self.pill_h() } else { raw.clamp(PILL_MIN_W, self.pill_max_w()) };
            (Pt { x: if end > 0 { orig.x + w / 2.0 } else { orig.right() - w / 2.0 }, y: orig.y + orig.h / 2.0 }, w)
        };
        let r = self.pill_rect_at(c, w);
        if let Some(at) = raw_at {
            self.search.snap.follow(at, r);
        }
        self.drag = Drag::Pill { start, orig, end, preview: Some(r) };
        self.invalidate();
        true
    }

    pub fn pill_moving(&self) -> bool {
        matches!(self.drag, Drag::Pill { end: 0, .. })
    }

    /// Finish on a click for a move, or on release for a resize.
    pub fn pill_finish(&mut self, p: Pt, moving: bool) -> bool {
        if !matches!(self.drag, Drag::Pill { end, .. } if (end == 0) == moving) {
            return false;
        }
        if self.pill_locked() {
            return self.cancel_pill_drag();
        }
        self.pill_drag_move(p);
        let Drag::Pill { start, preview, end, .. } = self.drag else { return false };
        let moved = matches!(end, 0 | PILL_PRESS);
        self.cancel_pill_drag();
        if let Some(r) = preview {
            let k = self.work;
            let s = &mut self.settings.search;
            s.at = Some([((r.x + r.w / 2.0 - k.x) / k.w.max(1.0)).clamp(0.0, 1.0), ((r.y + r.h / 2.0 - k.y) / k.h.max(1.0)).clamp(0.0, 1.0)]);
            if !moved {
                s.collapsed = r.w <= r.h + 0.5;
                if !s.collapsed {
                    s.width = r.w;
                }
                self.search.open_width = (self.search.open && !s.collapsed).then_some(r.w);
            }
            self.save_settings_soon();
            if self.settings_open_request.is_some() && self.settings_sig() != self.settings_sent {
                self.send_settings(false, None);
            }
        } else if !moving {
            self.pill_focus_at(start);
        }
        true
    }

    pub fn cancel_pill_drag(&mut self) -> bool {
        if !matches!(self.drag, Drag::Pill { .. }) {
            return false;
        }
        self.drag = Drag::None;
        self.search.guides.clear();
        unsafe {
            if GetCapture() == self.hwnd {
                let _ = ReleaseCapture();
            }
        }
        self.invalidate();
        true
    }

    /// The field back where Settings › Search puts it, as wide as usual.
    pub fn reset_pill(&mut self) {
        let s = &mut self.settings.search;
        s.at = None;
        s.width = 0.0;
        s.collapsed = false;
        self.invalidate();
    }

    /// How far the pages pill moves down to stay clear of a search field at the top.
    pub fn search_top_room(&self) -> f32 {
        if self.search_on_top() && self.pill_shown() && self.pill_rect().y < self.work.y + 40.0 {
            self.pill_h() + 8.0
        } else {
            0.0
        }
    }

    pub(crate) fn pill_clear_rect(&self) -> Rect {
        let p = self.pill_rect();
        let h = (p.h - 10.0).max(20.0);
        Rect::new(p.right() - 6.0 - h.max(26.0), p.y + (p.h - h) / 2.0, h.max(26.0), h)
    }

    /// The magnifier in a box's title (left of the other buttons); while the pointer is on it, it opens into a
    /// small field that says "Search" (growing to the left).
    pub fn header_search_rect(&self, b: &BoxModel) -> Rect {
        let base = self.title_search_rect(b);
        let e = self.search_expand(b.id);
        if e <= 0.001 {
            return base;
        }
        let full = self.search_btn_text_w().ceil() + 34.0;
        let lead = if b.is_folder() { 28.0 } else { 0.0 };
        let keep = (b.tabs.len() as f32 * 32.0).max(48.0);
        if base.right() - full < self.title_area(b).x + lead + keep {
            return base;
        }
        let w = base.w + (full - base.w) * e;
        Rect::new(base.right() - w, base.y, w, base.h)
    }

    pub fn search_btn_text_w(&self) -> f32 {
        self.gpu
            .label(&self.title_tf, deskboxes_i18n::t(self.lang, deskboxes_i18n::S::Search), 400.0, self.title_line_h, 1, false)
            .map(|l| deskboxes_render::text_width(&l))
            .unwrap_or(44.0)
    }

    /// The pill or its panel takes the pointer here (nothing under it does).
    pub fn on_pill(&self, p: Pt) -> bool {
        self.on_field(p) || self.panel_at(p)
    }

    /// On the pill itself (the field).
    pub fn on_field(&self, p: Pt) -> bool {
        self.pill_shown() && self.pill_rect().inflate(2.0).contains(p)
    }

    /// The pill is on the desktop: always, or (Settings › Search › field off) only while the
    /// desktop is being searched.
    pub(crate) fn pill_shown(&self) -> bool {
        self.settings.show_icons && !self.tucked.0 && (self.settings.search.field || (self.search.scope.is_none() && (self.search.open || self.search.focused)))
    }

    /// The field of a box being searched: its title area.
    pub fn box_search_field(&self) -> Option<(u32, Rect)> {
        let id = self.search.scope?;
        if !(self.search.focused || self.searching()) {
            return None;
        }
        let b = self.box_by_id(id)?;
        Some((id, self.title_area(b)))
    }

    fn set_open(&mut self, open: bool) {
        if self.search.open != open {
            if open {
                self.search.open_width = None;
            }
            // Reverse from where the width is now.
            let done = (self.search.open_t.elapsed().as_secs_f32() / PILL_ANIM_S).min(1.0);
            self.search.open = open;
            self.search.open_t = Instant::now() - Duration::from_secs_f32((1.0 - done) * PILL_ANIM_S);
            crate::anim::set(true);
        }
    }

    /// Start searching (the whole desktop, or one box), with the keyboard in the field.
    pub fn open_search(&mut self, scope: Option<u32>) {
        // (Its results are real names: not in privacy mode.)
        if self.names_private() {
            return;
        }
        self.set_tucked(false);
        self.end_rename(true);
        if self.search.scope != scope {
            self.search.ed = TextEdit::new("");
            self.search.scope = scope;
            self.update_search();
        }
        self.search.focused = true;
        self.set_open(scope.is_none());
        unsafe {
            let root = windows::Win32::UI::WindowsAndMessaging::GetAncestor(self.hwnd, GA_ROOT);
            let _ = SetForegroundWindow(root);
            let _ = SetFocus(Some(self.hwnd));
        }
        self.restart_search_caret();
        self.invalidate();
    }

    /// End the search: the query goes, everything shows again.
    pub fn close_search(&mut self) {
        let had = self.searching() || self.search.focused;
        self.search.focused = false;
        self.search.ed = TextEdit::new("");
        self.search.scope = None;
        self.search.filter = None;
        self.search.picking = false;
        self.update_search();
        self.set_open(false);
        if had {
            self.invalidate();
        }
    }

    /// The field lost the keyboard (another window, a click elsewhere): a typed query stays.
    pub fn blur_search(&mut self) {
        if self.search.focused {
            self.search.focused = false;
            if !self.searching() {
                self.close_search();
            }
            self.invalidate();
        }
    }

    fn restart_search_caret(&mut self) {
        self.search.caret_on = true;
        unsafe {
            SetTimer(Some(self.msg_hwnd), crate::app::T_CARET, GetCaretBlinkTime().clamp(250, 1200), None);
        }
    }

    /// The query or the icons changed: find the matches again (best first) and select the first.
    pub fn update_search(&mut self) {
        let q = Query::parse(&self.search_query());
        let filter = self.search.filter;
        let hiding = self.hide_requested();
        let motion = self.begin_search_change(hiding);
        self.search.highlights.get_mut().clear();
        let was = !self.search.set.is_empty() || self.search.dim_t.is_some();
        self.search.matches.clear();
        self.search.set.clear();
        self.search.chips.clear();
        self.search.gen = self.search.gen.wrapping_add(1);
        self.search.scroll = 0.0;
        self.search.scroll_from = None;
        if q.is_empty() && filter.is_none() {
            self.search.query = q;
            self.finish_search_change(false, motion);
            self.search.dim_t = None;
            self.search.picking = false;
            self.sync_panel();
            if was {
                self.invalidate();
            }
            return;
        }
        if self.search.dim_t.is_none() {
            self.search.dim_t = Some(Instant::now());
            crate::anim::set(true);
        }
        // Names are folded once per icon (again when its name changes), and a file name that
        // folds the same as the display name is not scored twice.
        let mut folded = std::mem::take(&mut self.search.folded);
        folded.retain(|k, _| self.items.contains_key(k));
        let mut scratch = Scratch::default();
        let mut score = |k: &ItemKey| -> Option<u32> {
            let it = self.items.get(k)?;
            if !q.ext_ok(&it.ext) {
                return None;
            }
            if q.words.is_empty() {
                return Some(0);
            }
            let f = folded.entry(k.clone()).or_insert_with(|| FoldedName { display: String::new(), parsing: String::new(), name: Folded::default(), file: None });
            if f.display != it.display_name || f.parsing != it.parsing_name {
                let file = std::path::Path::new(&it.parsing_name).file_name().and_then(|f| f.to_str()).unwrap_or("");
                let name = Folded::new(&it.display_name);
                let file = Some(Folded::new(file)).filter(|f| !f.same(&name));
                *f = FoldedName { display: it.display_name.clone(), parsing: it.parsing_name.clone(), name, file };
            }
            let a = q.score_folded(&f.name, &mut scratch);
            match &f.file {
                Some(file) => a.max(q.score_folded(file, &mut scratch)),
                None => a,
            }
        };
        // In reading order: this page's loose icons, its boxes (open tab first), then the
        // other pages'.
        let mut seen: Vec<ItemKey> = vec![];
        if self.search.scope.is_none() {
            let mut loose: Vec<(&ItemKey, &Cell)> = self.layout.loose.iter().filter(|(k, _)| self.items.contains_key(*k)).collect();
            loose.sort_by_key(|(_, c)| self.grid.index_of(**c));
            seen.extend(loose.into_iter().map(|(k, _)| k.clone()));
        }
        for b in &self.layout.boxes {
            if self.search.scope.is_some_and(|s| s != b.id) {
                continue;
            }
            if self.search.scope.is_some() {
                if let Some(tab) = b.active() {
                    seen.extend(tab.items.iter().filter(|k| self.items.contains_key(*k)).cloned());
                }
                continue;
            }
            let mut tabs: Vec<usize> = (0..b.tabs.len()).collect();
            tabs.sort_by_key(|i| *i != b.active_tab);
            for ti in tabs {
                seen.extend(b.tabs[ti].items.iter().filter(|k| self.items.contains_key(*k)).cloned());
            }
        }
        if self.search.scope.is_none() {
            use deskboxes_core::screens as scr;
            let current_screen = scr::current(&self.layout);
            for page in self.layout.pages.iter().filter(|p| p.id != self.layout.page) {
                if !self.pages_on() && (page.screen == current_screen || scr::shown_on(&self.layout, &page.screen) != Some(page.id)) {
                    continue;
                }
                let Some(c) = self.layout.parked.get(&page.id) else { continue };
                let mut loose: Vec<(&ItemKey, &Cell)> = c.loose.iter().filter(|(k, _)| self.items.contains_key(*k)).collect();
                loose.sort_by_key(|(_, c)| (c.col, c.row));
                seen.extend(loose.into_iter().map(|(k, _)| k.clone()));
                for b in c.boxes.iter() {
                    for tab in &b.tabs {
                        seen.extend(tab.items.iter().filter(|k| self.items.contains_key(*k)).cloned());
                    }
                }
            }
        }
        let mut unique = HashSet::new();
        seen.retain(|k| unique.insert(k.clone()));
        let mut found: Vec<(ItemKey, u32)> = seen.into_iter().filter_map(|k| score(&k).map(|s| (k, s))).collect();
        self.search.folded = folded;
        // The type filters that would find something, with how many. Games are not Apps too.
        let counts = count_chips(&self.items, &mut self.search.categories, &mut found, filter);
        for ((cat, _), n) in CHIPS.into_iter().zip(counts) {
            if n > 0 || filter == Some(cat) {
                self.search.chips.push((cat, n));
            }
        }
        // Best first; equals keep their reading order.
        found.sort_by(|a, b| b.1.cmp(&a.1));
        self.search.matches = found.into_iter().map(|(k, _)| k).collect();
        self.search.set = self.search.matches.iter().cloned().collect();
        self.search.query = q;
        self.finish_search_change(hiding, motion);
        self.search.cur = 0;
        self.show_current_match();
        self.sync_panel();
        self.invalidate();
    }

    /// Select the current match and bring it into view (its tab opened, its box scrolled).
    fn show_current_match(&mut self) {
        let Some(k) = self.search.matches.get(self.search.cur).cloned() else {
            self.sel.clear();
            return;
        };
        // On another desktop page: that page first.
        if let Some(p) = deskboxes_core::pages::page_of_item(&self.layout, &k).filter(|p| *p != self.layout.page) {
            let screen = deskboxes_core::screens::screen_of(&self.layout, p);
            if let Some(i) = self.screens.iter().position(|s| s.mon.id == screen) {
                self.use_screen(i);
            }
            self.go_page(p);
        }
        self.sel.select_only(&k);
        let found = self.layout.boxes.iter().find_map(|b| b.tabs.iter().position(|t| t.items.contains(&k)).map(|ti| (b.id, ti)));
        if let Some((id, ti)) = found {
            if self.box_by_id(id).map(|b| b.active_tab != ti).unwrap_or(false) {
                self.set_active_tab(id, ti);
            }
            if let Some(b) = self.box_by_id(id) {
                let c = Self::content_rect(b);
                if let Some((_, cell)) = self.box_item_cells(b).into_iter().find(|(x, _)| *x == k) {
                    let s = self.scroll.get(&id).copied().unwrap_or(0.0);
                    let max = self.max_scroll(b);
                    let ns = if cell.y < c.y {
                        s - (c.y - cell.y) - 4.0
                    } else if cell.bottom() > c.bottom() {
                        s + (cell.bottom() - c.bottom()) + 4.0
                    } else {
                        s
                    };
                    self.scroll_to(id, ns.clamp(0.0, max));
                }
            }
        }
    }

    fn step_match(&mut self, back: bool) {
        let n = self.search.matches.len();
        if n == 0 || self.search.picking {
            return;
        }
        self.search.cur = if back { (self.search.cur + n - 1) % n } else { (self.search.cur + 1) % n };
        self.show_current_match();
        self.ensure_row_visible();
        self.invalidate();
    }

    /// While a query is typed, a box with matches stays open (rolled-up ones too).
    pub fn search_holds_open(&self, b: &BoxModel) -> bool {
        if !self.searching() {
            return false;
        }
        match self.search.scope {
            Some(id) => id == b.id,
            None => self.box_matches(b),
        }
    }

    fn box_matches(&self, b: &BoxModel) -> bool {
        b.tabs.iter().any(|t| t.items.iter().any(|k| self.search.set.contains(k)))
    }

    /// How strongly an icon shows: non-matches fade while searching.
    pub fn search_alpha(&self, k: &ItemKey) -> f32 {
        let Some(t0) = self.search.dim_t else { return 1.0 };
        if self.search.set.contains(k) {
            return 1.0;
        }
        if self.search.hiding {
            return 0.0;
        }
        if let Some(id) = self.search.scope {
            // Searching one box: the rest of the desktop is left alone.
            let inside = match self.box_by_id(id) {
                Some(b) => {
                    let (ig, lg) = (self.items_gen, self.layout_gen);
                    let mut c = self.search.scope_items.borrow_mut();
                    if !matches!(&*c, Some((cid, cig, clg, _)) if *cid == id && *cig == ig && *clg == lg) {
                        *c = Some((id, ig, lg, b.active().into_iter().flat_map(|t| t.items.iter().cloned()).collect()));
                    }
                    c.as_ref().map(|(_, _, _, set)| set.contains(k)).unwrap_or(false)
                }
                None => false,
            };
            if !inside {
                return 1.0;
            }
        }
        let t = ease_out(t0.elapsed().as_secs_f32() / DIM_S);
        1.0 + (DIM_ALPHA - 1.0) * t
    }

    /// How far searching has gone in (0..1, with the others' fading): icons and boxes stop
    /// blending into the wallpaper meanwhile, so the matches stand out.
    pub fn search_unblend(&self) -> f32 {
        match self.search.dim_t {
            Some(t0) => ease_out(t0.elapsed().as_secs_f32() / DIM_S),
            None => 0.0,
        }
    }

    fn hide_requested(&self) -> bool {
        self.settings.search.hide_toggle && self.settings.search.hide && self.search.scope.is_none() && self.searching()
    }

    pub fn search_hiding(&self) -> bool {
        self.search.hiding
    }

    pub fn sync_search_hide(&mut self) {
        let hiding = self.hide_requested();
        if self.search.hiding != hiding {
            let motion = self.begin_search_change(hiding);
            self.finish_search_change(hiding, motion);
            self.search.gen = self.search.gen.wrapping_add(1);
            self.invalidate();
        }
    }

    /// The matches a box shows while "Hide the others" closes them up (None: all its icons).
    pub fn search_shown_filter(&self, b: &BoxModel) -> Option<(u64, &HashSet<ItemKey>)> {
        let _ = b;
        self.search_hiding().then_some((self.search.gen, &self.search.set))
    }

    /// A loose icon hidden by "Hide the others" (not there for the pointer either).
    pub fn search_hides(&self, k: &ItemKey) -> bool {
        self.search_hiding() && !self.search.set.contains(k)
    }

    /// A tab (not open) holding matches gets a dot.
    pub fn tab_has_matches(&self, tab: &Tab) -> bool {
        self.searching() && tab.items.iter().any(|k| self.search.set.contains(k))
    }

    pub fn search_animating(&self) -> bool {
        self.search.motion.is_some()
            || self.search.panel_t.elapsed().as_secs_f32() < PANEL_S
            || self.search.hide_t.elapsed().as_secs_f32() < HIDE_S
            || self.search.open_t.elapsed().as_secs_f32() < PILL_ANIM_S
            || self.search.hover_t.elapsed().as_secs_f32() < PILL_FADE_S
            || self.search.dim_t.map(|t| t.elapsed().as_secs_f32() < DIM_S).unwrap_or(false)
            || self.search.scroll_from.is_some_and(|(_, t0)| t0.elapsed().as_secs_f32() < crate::app::SCROLL_S)
            || self.search.snap.animating()
    }

    /// Where the results list is scrolled to as drawn: gliding to `scroll`, as a box's list does.
    pub fn search_scroll_shown(&self) -> f32 {
        let to = self.search.scroll;
        match self.search.scroll_from {
            Some((from, t0)) if self.settings.extras.smooth_scroll => from + (to - from) * crate::app::ease_out(t0.elapsed().as_secs_f32() / crate::app::SCROLL_S),
            _ => to,
        }
    }

    /// The results list scrolled to `s` (gliding there from where it is drawn).
    fn set_search_scroll(&mut self, s: f32) {
        let from = self.search_scroll_shown();
        self.search.scroll = s;
        if self.settings.extras.smooth_scroll && (from - s).abs() > 0.5 {
            self.search.scroll_from = Some((from, Instant::now()));
            crate::anim::set(true);
        } else {
            self.search.scroll_from = None;
        }
    }

    /// Pointer moved: the pill wakes up under it (and its clear button).
    pub fn search_hover(&mut self, p: Pt) {
        let ctl = self.panel_ctl_at(p);
        if ctl != self.search.hover_ctl {
            self.search.hover_ctl = ctl;
            self.invalidate();
        }
        let on = self.on_field(p);
        let on_x = on && self.searching() && self.search.scope.is_none() && self.pill_clear_rect().contains(p);
        if on != self.search.hover {
            let done = (self.search.hover_t.elapsed().as_secs_f32() / PILL_FADE_S).min(1.0);
            self.search.hover = on;
            self.search.hover_t = Instant::now() - Duration::from_secs_f32((1.0 - done) * PILL_FADE_S);
            crate::anim::set(true);
            self.invalidate();
        }
        if on_x != self.search.hover_x {
            self.search.hover_x = on_x;
            self.invalidate();
        }
    }

    /// A click on a box's search field or magnifier, or elsewhere (the field lets go of the
    /// keyboard; a click on empty desktop ends the search). True if it was ours.
    pub fn search_click(&mut self, p: Pt, hit: &Hit) -> bool {
        if let Some((id, f)) = self.box_search_field() {
            if f.contains(p) && matches!(hit, crate::app::Hit::Header { id: h, .. } if *h == id) {
                // The × at the field's right end closes it; elsewhere the field takes the keyboard.
                if p.x > f.right() - 26.0 {
                    self.close_search();
                } else {
                    self.open_search(Some(id));
                }
                return true;
            }
        }
        if let crate::app::Hit::Header { id, .. } = hit {
            if let Some(b) = self.box_by_id(*id) {
                if self.header_search_rect(b).inflate(1.0).contains(p) && (self.hover_hdr.map(|h| h.0 == *id).unwrap_or(false) || self.hdr_kept(b) > 0.5) {
                    let id = *id;
                    self.open_search(Some(id));
                    return true;
                }
            }
        }
        if self.search.focused || self.searching() {
            match hit {
                crate::app::Hit::Empty => self.close_search(),
                crate::app::Hit::BoxBody { id } if self.search.scope.is_none() || self.search.scope == Some(*id) => self.close_search(),
                _ => self.blur_search(),
            }
        }
        false
    }

    fn search_caret_to(&mut self, p: Pt) {
        if let Some((l, x)) = self.pill_text_layout() {
            let u = r::caret_at(&l, p.x - x);
            let i = self.search.ed.char_pos(u);
            self.search.ed.move_to(i, false);
        }
    }

    /// A key while the field has the keyboard.
    pub fn search_key(&mut self, vk: VIRTUAL_KEY) {
        let (ctrl, shift) = (crate::app::ctrl_down(), crate::app::key_down(VK_SHIFT));
        let owner = self.hwnd.0 as isize;
        let ed = &mut self.search.ed;
        let before = ed.string();
        match vk {
            VK_ESCAPE if self.search.picking => {
                self.search.picking = false;
                self.search.scroll = 0.0;
                self.search.scroll_from = None;
                self.ensure_row_visible();
                return self.invalidate();
            }
            VK_ESCAPE => return self.close_search(),
            VK_RETURN if self.search.picking => {
                if let Some(id) = self.move_targets().get(self.search.pick_cur).copied() {
                    self.move_matches_to(id);
                }
                return self.invalidate();
            }
            VK_DOWN | VK_UP | VK_TAB if self.search.picking => {
                let n = self.move_targets().len();
                if n > 0 {
                    let back = vk == VK_UP || (vk == VK_TAB && shift);
                    self.search.pick_cur = if back { (self.search.pick_cur + n - 1) % n } else { (self.search.pick_cur + 1) % n };
                    let (top, rows) = (self.search.pick_cur as f32 * ROW_H, self.panel_layout().map(|p| p.rows).unwrap_or(1) as f32);
                    if top < self.search.scroll {
                        self.search.scroll = top;
                    } else if top + ROW_H > self.search.scroll + rows * ROW_H {
                        self.search.scroll = top + ROW_H - rows * ROW_H;
                    }
                    self.search.scroll_from = None;
                }
                return self.invalidate();
            }
            VK_RETURN => {
                if let Some(k) = self.search.matches.get(self.search.cur) {
                    if let Some(p) = self.items.get(k).map(|i| i.parsing_name.clone()) {
                        deskboxes_shell::open_default(vec![p], self.hwnd.0 as isize);
                        self.close_search();
                    }
                }
                return;
            }
            VK_DOWN => return self.step_match(false),
            VK_UP => return self.step_match(true),
            VK_TAB => return self.step_match(shift),
            VK_BACK => ed.backspace(ctrl),
            VK_DELETE => ed.delete(ctrl),
            VK_LEFT => ed.left(ctrl, shift),
            VK_RIGHT => ed.right(ctrl, shift),
            VK_HOME => ed.move_to(0, shift),
            VK_END => {
                let n = ed.text.len();
                ed.move_to(n, shift)
            }
            _ if ctrl => match vk.0 as u8 {
                b'A' => ed.select_all(),
                b'C' | b'X' => {
                    let s = ed.selected();
                    if !s.is_empty() {
                        let _ = deskboxes_shell::view::set_clipboard_text(owner, &s);
                        if vk.0 as u8 == b'X' {
                            ed.backspace(false);
                        }
                    }
                }
                b'V' => {
                    if let Some(s) = deskboxes_shell::view::clipboard_text(owner) {
                        ed.insert(s.lines().next().unwrap_or(""));
                    }
                }
                b'F' => {}
                _ => return,
            },
            _ => return, // characters arrive as WM_CHAR
        }
        if self.search.ed.string() != before {
            self.update_search();
        }
        self.restart_search_caret();
        self.invalidate();
    }

    /// A typed character for the field.
    pub fn search_char(&mut self, c: u32) {
        if (0xD800..0xDC00).contains(&c) {
            self.search.hi = Some(c as u16);
            return;
        }
        let s = if (0xDC00..0xE000).contains(&c) {
            self.search.hi.take().map(|h| String::from_utf16_lossy(&[h, c as u16]))
        } else {
            char::from_u32(c).filter(|ch| !ch.is_control()).map(|ch| ch.to_string())
        };
        if let Some(s) = s {
            self.search.ed.insert(&s);
            self.update_search();
            self.restart_search_caret();
            self.invalidate();
        }
    }

    /// Typing on the desktop (nothing being renamed): the search opens with what was typed.
    pub fn type_to_search(&mut self, c: u32) -> bool {
        let printable = char::from_u32(c).map(|ch| !ch.is_control() && !ch.is_whitespace()).unwrap_or(false);
        // (Both held: right Alt, which types letters.)
        let shortcut = crate::app::key_down(VK_CONTROL) != crate::app::key_down(VK_MENU);
        if !printable || shortcut || !self.settings.show_icons || !self.settings.search.type_to_search {
            return false;
        }
        self.open_search(None);
        self.search_char(c);
        true
    }

    pub fn search_caret_tick(&mut self) -> bool {
        if self.search.focused {
            self.search.caret_on = !self.search.caret_on;
            self.invalidate_local();
            return true;
        }
        false
    }

    /// The query (or placeholder) laid out in the pill, and the x it starts at.
    fn pill_text_layout(&self) -> Option<(r::TextLayout, f32)> {
        let p = self.pill_rect();
        let x = p.x + self.pill_text_x();
        let text = if self.search.scope.is_none() { self.search_query() } else { String::new() };
        let l = self.gpu.label(self.pill_tf(), &text, 10_000.0, 20.0, 1, false).ok()?;
        let room = p.right() - x - 80.0;
        let w = r::text_width(&l);
        let cx = r::caret_x(&l, self.search.ed.utf16_pos(self.search.ed.caret));
        let x = if w > room { x - (cx - room + 4.0).max(0.0) } else { x };
        Some((l, x))
    }

    /// Its color scheme (Settings › Search › Look): the Settings window's, the menus' or a
    /// preset; None: Windows' colors.
    fn search_scheme(&self) -> Option<deskboxes_core::menulook::WindowColors> {
        let s = &self.settings.search;
        let look = match s.look("scheme") {
            "" => return None,
            "window" => self.settings.window.palette_look(&self.settings.menu)?,
            "menus" => self.settings.menu.clone(),
            id => {
                let mut l = deskboxes_core::menulook::MenuLook::default();
                l.set_palette(id);
                l.accent = s.look("schemeAccent").to_string();
                l
            }
        };
        look.window_roles(if s.look("scheme") == "window" { self.settings.window.dark(!self.light) } else { !self.light })
    }

    /// How the field and its list look now (`light`: the desktop's theme where it is Windows').
    pub(crate) fn pill_look(&self, light: bool) -> PillLook {
        let s = &self.settings.search;
        let (ar, ag, ab) = crate::app::accent();
        let mut lk = match self.search_scheme() {
            Some(c) => {
                let bg = hex(&c.bg).unwrap_or(rgba(0x2B, 0x2B, 0x2B, 1.0));
                PillLook {
                    light: !c.dark,
                    scheme: true,
                    bg,
                    fg: hex(&c.text).unwrap_or(rgba(255, 255, 255, 1.0)),
                    accent: hex(&c.accent).unwrap_or(rgba(ar, ag, ab, 1.0)),
                    on_accent: bg,
                    opacity: 0.92,
                    border: hex(&c.border),
                    ..PillLook::windows(light)
                }
            }
            None => PillLook::windows(light),
        };
        if lk.scheme {
            lk.fg = readable(lk.fg, lk.bg, 5.5);
            lk.accent = readable(lk.accent, lk.bg, 3.2);
        }
        lk.on_accent = ink(lk.accent);
        lk.opacity = s.look_num("opacity", lk.opacity, 0.3, 1.0);
        lk.rest = s.look_num("rest", IDLE_ALPHA, 0.2, 1.0);
        lk.round = s.look_num("round", 1.0, 0.0, 1.0);
        lk.blur = s.look("blur") != "off";
        lk.shadow = s.look("shadow") != "off";
        let w = s.look_num("outlineW", 1.0, 0.5, 4.0);
        let accent = lk.border.unwrap_or(lk.accent);
        lk.outline = match s.look("outline") {
            "none" => None,
            "accent" => Some((Color { a: 0.95, ..accent }, w)),
            "white" => Some((rgba(255, 255, 255, 0.6), w)),
            "black" => Some((rgba(0, 0, 0, 0.5), w)),
            "custom" => Some((hex(s.look("outlineColor")).unwrap_or(accent), w)),
            _ => Some((Color { a: if lk.light { 0.09 } else { 0.11 }, ..lk.fg }, w)),
        };
        lk
    }

    fn draw_query(&self, dc: &Dc, l: &r::TextLayout, x: f32, y: f32, h: f32, fg: Color, caret: bool) -> r::R<()> {
        let (ar, ag, ab) = crate::app::accent();
        let (a, b) = self.search.ed.sel();
        if a != b {
            let (x0, x1) = (r::caret_x(l, self.search.ed.utf16_pos(a)), r::caret_x(l, self.search.ed.utf16_pos(b)));
            r::fill_rect(dc, rf(Rect::new(x + x0, y, x1 - x0, h)), rgba(ar, ag, ab, 0.6))?;
        }
        r::draw_text(dc, l, x, y, fg)?;
        if caret && self.search.caret_on {
            let cx = x + r::caret_x(l, self.search.ed.utf16_pos(self.search.ed.caret));
            r::fill_rect(dc, rf(Rect::new((cx * self.scale).round() / self.scale, y, 1.0, h)), fg)?;
        }
        Ok(())
    }

    /// A glyph of the icon font drawn with its ink centered on `c` (an icon font's glyph sits
    /// anywhere in its line box, and lays out in a box wider than itself: measured, it lands
    /// where it is meant to at every scale).
    fn glyph_centered(&self, dc: &Dc, glyph: &str, c: Pt, color: Color) -> r::R<()> {
        let Ok(g) = self.gpu.label(&self.glyph_tf, glyph, 40.0, 40.0, 1, false) else { return Ok(()) };
        let ink = r::ink_rect(&g).unwrap_or(RectF { left: 0.0, top: 0.0, right: r::text_width(&g), bottom: r::text_height(&g) });
        let (x, y) = (c.x - (ink.left + ink.right) / 2.0, c.y - (ink.top + ink.bottom) / 2.0);
        // (On whole device pixels, as the rest of the scene.)
        let snap = |v: f32| (v * self.scale).round() / self.scale;
        r::draw_text(dc, &g, snap(x), snap(y), color)
    }

    /// The pill at the bottom of the desktop.
    pub fn paint_search(&self, dc: &Dc) -> r::R<()> {
        if !self.pill_shown() {
            return Ok(());
        }
        self.paint_panel(dc)?;
        let p = self.pill_rect();
        let s = &self.search;
        let lk = self.pill_look(self.light);
        let global = s.scope.is_none();
        let awake = s.hover || (global && (s.focused || self.searching()));
        let ft = ease_out(s.hover_t.elapsed().as_secs_f32() / PILL_FADE_S);
        let a = if awake { lk.rest + (1.0 - lk.rest) * ft } else { 1.0 + (lk.rest - 1.0) * ft };
        let a = if global && (s.focused || self.searching()) { 1.0 } else { a };
        let rad = p.h / 2.0 * lk.round.max(0.12);
        // While it is dragged: the lines it snapped to.
        if matches!(self.drag, crate::app::Drag::Pill { .. }) {
            let k = self.work;
            let line = Color { a: 0.85, ..lk.accent };
            for g in &s.guides {
                match *g {
                    layout::Guide::V(x) => r::fill_rect(dc, rf(Rect::new((x * self.scale).round() / self.scale - 0.5, k.y, 1.0, k.h)), line)?,
                    layout::Guide::H(y) => r::fill_rect(dc, rf(Rect::new(k.x, (y * self.scale).round() / self.scale - 0.5, k.w, 1.0)), line)?,
                }
            }
        }
        if lk.shadow {
            for (spread, alpha) in [(1.0, 0.10), (3.0, 0.05), (6.0, 0.03)] {
                r::fill_round(dc, rf(p.offset(0.0, spread * 0.5).inflate(spread)), rad + spread, rgba(0, 0, 0, alpha * a))?;
            }
        }
        // Frosted like the boxes when their blurred wallpaper is at hand.
        let frosted = lk.blur && {
            r::push_clip(dc, rf(p));
            let f = self.frost(dc, p, rad, self.settings.default_style.blur as i32)?;
            r::pop_clip(dc);
            f
        };
        // Idle fades the lettering and outline. Fading the scheme itself a second
        // time turned light fields gray on dark wallpapers and vice versa.
        let bg_a = if lk.scheme { glass_alpha(lk.opacity) } else { lk.opacity * (0.65 + 0.35 * a) * if frosted { 0.95 } else { 1.0 } };
        r::fill_round(dc, rf(p), rad, Color { a: bg_a, ..lk.bg })?;
        if let Some((c, w)) = lk.outline {
            r::stroke_round(dc, rf(p.inflate(-w / 2.0)), (rad - w / 2.0).max(0.0), Color { a: c.a * a, ..c }, w)?;
        }
        let lk = lk.on_glass(self, p, bg_a);
        let fg = lk.text(a);
        if global && s.focused {
            r::push_clip(dc, rf(Rect::new(p.x, p.bottom() - 2.0, p.w, 2.0)));
            r::fill_round(dc, rf(p), rad, lk.accent)?;
            r::pop_clip(dc);
        }
        let collapsed = p.w <= p.h + 0.5;
        // The magnifier: in the middle of a round one, else in the middle of its own square.
        let idle_text = |alpha| {
            let c = lk.text(alpha * a);
            readable(c, lk.bg, (1.0 + 4.5 * a).max(3.5))
        };
        self.glyph_centered(dc, "\u{E721}", Pt { x: if collapsed { p.x + p.w / 2.0 } else { p.x + p.h / 2.0 + 2.0 }, y: p.y + p.h / 2.0 }, idle_text(0.8))?;
        if collapsed {
            return Ok(());
        }
        let tx = p.x + self.pill_text_x();
        let clear_w = if global && self.searching() { self.pill_clear_rect().w + 8.0 } else { 12.0 };
        r::push_clip(dc, rf(Rect::new(tx - 4.0, p.y, (p.right() - clear_w - (tx - 4.0)).max(0.0), p.h)));
        if global && self.searching() {
            // The query, then how many were found.
            let n = s.matches.len();
            let count = if n == 0 { t(self.lang, S::NoResults).to_string() } else { format!("{} / {}", s.cur + 1, n) };
            let cl = self.gpu.label(&self.tip_tf, &count, 200.0, 20.0, 1, false)?;
            let cw = r::text_width(&cl);
            if let Some((l, x)) = self.pill_text_layout() {
                let h = r::text_height(&l);
                r::push_clip(dc, rf(Rect::new(tx - 4.0, p.y, (p.right() - clear_w - cw - 12.0 - (tx - 4.0)).max(0.0), p.h)));
                self.draw_query(dc, &l, x, p.y + (p.h - h) / 2.0, h, fg, s.focused)?;
                r::pop_clip(dc);
            }
            r::draw_text(dc, &cl, p.right() - clear_w - cw - 4.0, p.y + (p.h - r::text_height(&cl)) / 2.0, lk.text(0.6 * a))?;
        } else {
            let ph = self.gpu.label(self.pill_tf(), t(self.lang, S::SearchDesktop), (p.right() - clear_w - tx).max(1.0).floor(), 20.0, 1, false)?;
            let y = p.y + (p.h - r::text_height(&ph)) / 2.0;
            r::draw_text(dc, &ph, tx, y, idle_text(0.72))?;
            if global && s.focused && s.caret_on {
                r::fill_rect(dc, rf(Rect::new((tx * self.scale).round() / self.scale, y, 1.0, r::text_height(&ph))), fg)?;
            }
            // Settings › Search › Show the shortcut: Ctrl+F at its end, where there is room.
            if self.settings.search.look("hint") == "on" {
                let hl = self.gpu.label(&self.tip_tf, "Ctrl+F", 120.0, 20.0, 1, false)?;
                let hw = r::text_width(&hl);
                let hx = p.right() - p.h / 2.0 - 4.0 - hw;
                if hx > tx + r::text_width(&ph) + 12.0 {
                    let key = Rect::new(hx - 6.0, p.y + (p.h - 20.0) / 2.0, hw + 12.0, 20.0);
                    r::stroke_round(dc, rf(key.inflate(-0.5)), 5.0, lk.text(0.22 * a), 1.0)?;
                    r::draw_text(dc, &hl, hx, p.y + (p.h - r::text_height(&hl)) / 2.0, idle_text(0.55))?;
                }
            }
        }
        r::pop_clip(dc);
        if global && self.searching() {
            let c = self.pill_clear_rect();
            if s.hover_x {
                r::fill_round(dc, rf(c), 4.0, lk.soft(0.08))?;
            }
            self.glyph_centered(dc, "\u{E711}", Pt { x: c.x + c.w / 2.0, y: c.y + c.h / 2.0 }, lk.text(0.75 * a))?;
        }
        Ok(())
    }

    /// A box being searched: the field over its title.
    pub fn paint_box_search(&self, dc: &Dc, b: &BoxModel, light: bool) -> r::R<()> {
        let Some((id, f)) = self.box_search_field() else { return Ok(()) };
        if id != b.id {
            return Ok(());
        }
        let lk = self.pill_look(light);
        let rad = crate::app::title_radius(3.0, f.h);
        let opacity = if lk.scheme { glass_alpha(lk.opacity) } else { lk.opacity };
        r::fill_round(dc, rf(f), rad, Color { a: opacity, ..lk.bg })?;
        let lk = lk.on_glass(self, f, opacity);
        let fg = lk.fg;
        if let Some((c, w)) = lk.outline {
            r::stroke_round(dc, rf(f.inflate(-w / 2.0)), (rad - w / 2.0).max(0.0), c, w)?;
        }
        if self.search.focused {
            r::push_clip(dc, rf(Rect::new(f.x, f.bottom() - 2.0, f.w, 2.0)));
            r::fill_round(dc, rf(f), rad, lk.accent)?;
            r::pop_clip(dc);
        }
        self.glyph_centered(dc, "\u{E721}", Pt { x: f.x + 14.0, y: f.y + f.h / 2.0 }, lk.text(0.7))?;
        let x0 = f.x + 26.0;
        let room = f.right() - 30.0 - x0;
        r::push_clip(dc, rf(Rect::new(x0, f.y, room.max(0.0), f.h)));
        if self.searching() {
            let n = self.search.matches.len();
            let count = if n == 0 { t(self.lang, S::NoResults).to_string() } else { format!("{} / {}", self.search.cur + 1, n) };
            let cl = self.gpu.label(&self.tip_tf, &count, 200.0, 20.0, 1, false)?;
            let cw = r::text_width(&cl);
            let l = self.gpu.label(&self.search_tf, &self.search_query(), 10_000.0, 20.0, 1, false)?;
            let h = r::text_height(&l);
            let tr = room - cw - 8.0;
            let cx = r::caret_x(&l, self.search.ed.utf16_pos(self.search.ed.caret));
            let x = x0 - (cx - tr + 4.0).max(0.0);
            r::push_clip(dc, rf(Rect::new(x0, f.y, tr.max(0.0), f.h)));
            self.draw_query(dc, &l, x, f.y + (f.h - h) / 2.0, h, fg, self.search.focused)?;
            r::pop_clip(dc);
            r::draw_text(dc, &cl, x0 + room - cw, f.y + (f.h - r::text_height(&cl)) / 2.0, Color { a: fg.a * 0.6, ..fg })?;
        } else {
            let ph = self.gpu.label(&self.search_tf, t(self.lang, S::SearchBox), room, 20.0, 1, false)?;
            let y = f.y + (f.h - r::text_height(&ph)) / 2.0;
            r::draw_text(dc, &ph, x0, y, Color { a: fg.a * 0.6, ..fg })?;
            if self.search.focused && self.search.caret_on {
                r::fill_rect(dc, rf(Rect::new((x0 * self.scale).round() / self.scale, y, 1.0, r::text_height(&ph))), fg)?;
            }
        }
        r::pop_clip(dc);
        let c = Rect::new(f.right() - 26.0, f.y, 24.0, f.h);
        if let Ok(g) = self.gpu.label(&self.glyph_tf, "\u{E711}", c.w, c.h, 1, true) {
            r::draw_text(dc, &g, c.x, c.y + (c.h - r::text_height(&g)) / 2.0, Color { a: fg.a * 0.7, ..fg })?;
        }
        Ok(())
    }
}

// ------------------------------------------------------------------------------- the panel

impl App {
    /// The panel belongs out: the desktop is being searched for something, and Settings asks
    /// for the list or the "Hide the others" switch.
    fn panel_wanted(&self) -> bool {
        let s = &self.settings.search;
        (s.results || s.hide_toggle) && self.search.scope.is_none() && self.searching() && self.pill_shown()
    }

    /// Slide the panel out or back when that changes.
    pub fn sync_panel(&mut self) {
        let want = self.panel_wanted();
        if want != self.search.panel {
            self.search.panel = want;
            flip(&mut self.search.panel_t, PANEL_S);
            if !want {
                self.search.picking = false;
                self.search.hover_ctl = None;
            }
            self.invalidate();
        }
    }

    /// The matches on this page that can be moved into a box (not ones in folder boxes or locked
    /// boxes, and not loose icons when the desktop is locked).
    fn movable_matches(&self) -> Vec<ItemKey> {
        let boxed: HashSet<&ItemKey> = self
            .layout
            .boxes
            .iter()
            .filter(|b| !b.is_folder() && !self.settings.lock_all)
            .flat_map(|b| b.tabs.iter().enumerate().filter(move |(i, _)| !b.settings_for(*i).icons_locked()).flat_map(|(_, t)| t.items.iter()))
            .collect();
        let loose_ok = !self.settings.lock_all;
        self.search
            .matches
            .iter()
            .filter(|k| (loose_ok && self.layout.loose.contains_key(*k)) || boxed.contains(k))
            .cloned()
            .collect()
    }

    /// The boxes the matches can be moved to.
    fn move_targets(&self) -> Vec<(u32, usize)> {
        self.layout.boxes.iter().filter(|b| !b.is_folder() && !self.settings.lock_all)
            .flat_map(|b| (0..b.tabs.len()).filter(move |i| !b.settings_for(*i).icons_locked()).map(move |i| (b.id, i)))
            .collect()
    }

    fn text_w(&self, s: &str) -> f32 {
        self.gpu.label(&self.tip_tf, s, 2000.0, 20.0, 1, false).map(|l| r::text_width(&l)).unwrap_or(s.chars().count() as f32 * 7.0)
    }

    fn chip_text(&self, cat: Option<&'static str>, n: usize) -> String {
        match cat {
            None => t(self.lang, S::ChipAll).to_string(),
            Some(c) => {
                let name = CHIPS.iter().find(|(id, _)| *id == c).map(|(_, s)| t(self.lang, *s)).unwrap_or(c);
                format!("{name}  {n}")
            }
        }
    }

    /// Where the panel's parts are (None: not out).
    pub fn panel_layout(&self) -> Option<Panel> {
        if !self.search.panel && eased(false, self.search.panel_t, PANEL_S) <= 0.01 {
            return None;
        }
        let s = &self.settings.search;
        let top = self.search_on_top();
        let pill = self.pill_rect();
        let w = self.pill_wide_w().max(300.0).min(self.pill_max_w());
        let x = (pill.x + pill.w / 2.0 - w / 2.0).clamp(self.work.x + 8.0, (self.work.right() - 8.0 - w).max(self.work.x + 8.0)).round();
        let (ix, iw) = (x + PANEL_PAD, w - 2.0 * PANEL_PAD);
        let picking = self.search.picking;
        let count = if picking { self.move_targets().len() } else { self.search.matches.len() };
        let chips_on = s.results && !picking && !self.search.chips.is_empty();
        let here = s.results && !picking && !self.movable_matches().is_empty();
        let foot = s.results && (picking || here);
        let fixed = PANEL_PAD + HEAD_H + if chips_on { CHIPS_H } else { 0.0 } + if foot { FOOT_H } else { 0.0 } + PANEL_PAD;
        let room = if top { self.work.bottom() - 8.0 - (pill.bottom() + PANEL_GAP) } else { pill.y - PANEL_GAP - (self.work.y + 8.0) };
        let rows = if s.results { count.max(1).min(MAX_ROWS).min(((room - fixed) / ROW_H).floor().max(1.0) as usize) } else { 0 };
        let h = fixed + rows as f32 * ROW_H;
        // (On a small screen there can be no room for one row on that side: kept on the screen.)
        let y = if top { pill.bottom() + PANEL_GAP } else { pill.y - PANEL_GAP - h };
        let y = y.min(self.work.bottom() - 4.0 - h).max(self.work.y + 4.0);
        let frame = Rect::new(x, y, w, h);
        let mut y = frame.y + PANEL_PAD;
        let toggle = (s.hide_toggle && !picking).then(|| {
            let tw = self.text_w(t(self.lang, S::SearchHideOthers)) + 12.0 + 36.0 + 12.0;
            Rect::new(ix + iw - tw, y + 3.0, tw, HEAD_H - 6.0)
        });
        y += HEAD_H;
        let mut chips = vec![];
        if chips_on {
            let mut cx = ix;
            let all = std::iter::once((None, 0)).chain(self.search.chips.iter().map(|(c, n)| (Some(*c), *n)));
            for (cat, n) in all {
                let text = self.chip_text(cat, n);
                let cw = (self.text_w(&text) + 22.0).ceil();
                if cx + cw > ix + iw {
                    break;
                }
                chips.push((cat, text, Rect::new(cx, y + 4.0, cw, 26.0)));
                cx += cw + 6.0;
            }
            y += CHIPS_H;
        }
        let list = (rows > 0).then(|| Rect::new(ix, y, iw, rows as f32 * ROW_H));
        y += rows as f32 * ROW_H;
        let (mut make, mut mv, mut cancel) = (None, None, None);
        if foot {
            let by = y + 6.0;
            if picking {
                let cw = self.text_w(t(self.lang, S::Cancel)) + 28.0;
                cancel = Some(Rect::new(ix + iw - cw, by, cw, 30.0));
            } else {
                let mw = self.text_w(t(self.lang, S::SearchMakeBox)) + 28.0;
                make = Some(Rect::new(ix, by, mw, 30.0));
                if !self.move_targets().is_empty() {
                    let vw = self.text_w(t(self.lang, S::SearchMoveToBox)) + 28.0;
                    mv = Some(Rect::new(ix + mw + 8.0, by, vw, 30.0));
                }
            }
        }
        Some(Panel { frame, toggle, chips, list, rows, count, make, mv, cancel })
    }

    /// The pointer is on the panel.
    pub fn panel_at(&self, p: Pt) -> bool {
        self.search.panel && self.panel_layout().is_some_and(|pl| pl.frame.contains(p))
    }

    fn panel_ctl_at(&self, p: Pt) -> Option<PanelCtl> {
        if !self.search.panel {
            return None;
        }
        let pl = self.panel_layout()?;
        if !pl.frame.contains(p) {
            return None;
        }
        if pl.toggle.is_some_and(|r| r.contains(p)) {
            return Some(PanelCtl::Toggle);
        }
        if let Some((cat, _, _)) = pl.chips.iter().find(|(_, _, r)| r.contains(p)) {
            return Some(PanelCtl::Chip(*cat));
        }
        if let Some(l) = pl.list.filter(|l| l.contains(p)) {
            let i = ((p.y - l.y + self.search_scroll_shown()) / ROW_H).floor() as usize;
            return (i < pl.count).then_some(PanelCtl::Row(i));
        }
        for (r, c) in [(pl.make, PanelCtl::Make), (pl.mv, PanelCtl::Move), (pl.cancel, PanelCtl::Cancel)] {
            if r.is_some_and(|r| r.contains(p)) {
                return Some(c);
            }
        }
        None
    }

    /// A click on the panel (a double-click on a row opens it). True if it was on the panel.
    pub fn search_panel_down(&mut self, p: Pt, dbl: bool) -> bool {
        if !self.panel_at(p) {
            return false;
        }
        self.search.focused = true;
        unsafe {
            let _ = SetFocus(Some(self.hwnd));
        }
        match self.panel_ctl_at(p) {
            Some(PanelCtl::Toggle) => self.set_search_hide(!self.settings.search.hide),
            Some(PanelCtl::Chip(c)) => {
                if self.search.filter != c {
                    self.search.filter = c;
                    self.update_search();
                }
            }
            Some(PanelCtl::Row(i)) if self.search.picking => {
                if let Some(id) = self.move_targets().get(i).copied() {
                    self.move_matches_to(id);
                }
            }
            Some(PanelCtl::Row(i)) => {
                self.search.cur = i;
                self.show_current_match();
                self.ensure_row_visible();
                if dbl {
                    if let Some(path) = self.search.matches.get(i).and_then(|k| self.items.get(k)).map(|it| it.parsing_name.clone()) {
                        deskboxes_shell::open_default(vec![path], self.hwnd.0 as isize);
                        self.close_search();
                    }
                }
            }
            Some(PanelCtl::Make) => self.make_box_of_matches(),
            Some(PanelCtl::Move) => {
                self.search.picking = true;
                self.search.pick_cur = 0;
                self.search.scroll = 0.0;
                self.search.scroll_from = None;
            }
            Some(PanelCtl::Cancel) => {
                self.search.picking = false;
                self.search.scroll = 0.0;
                self.search.scroll_from = None;
                self.ensure_row_visible();
            }
            None => {}
        }
        self.restart_search_caret();
        self.invalidate();
        true
    }

    /// The wheel over the panel scrolls its list. True if it was on the panel.
    pub fn search_panel_wheel(&mut self, p: Pt, delta: i16) -> bool {
        if !self.panel_at(p) {
            return false;
        }
        if let Some(pl) = self.panel_layout() {
            let max = (pl.count.saturating_sub(pl.rows)) as f32 * ROW_H;
            // (From where it is going, so quick turns of the wheel add up.)
            self.set_search_scroll((self.search.scroll - delta as f32 / 120.0 * ROW_H * 1.5).clamp(0.0, max));
            self.search_hover(p);
            self.invalidate();
        }
        true
    }

    /// The results' scroll bar.
    pub fn search_track(&self) -> Option<crate::scrollbar::Track> {
        let pl = self.panel_layout()?;
        let l = pl.list?;
        let max = (pl.count.saturating_sub(pl.rows)) as f32 * ROW_H;
        let w = crate::scrollbar::ZONE_W;
        (max > 0.0).then(|| crate::scrollbar::Track {
            zone: Rect::new(l.right() - w, l.y, w + 4.0, l.h),
            y: l.y,
            h: l.h,
            view: l.h,
            max,
            s: self.search_scroll_shown(),
            edge: l.right() - 1.0,
            at_right: true,
        })
    }

    /// The results scrolled to `s` at once (their bar held).
    pub fn search_scroll_jump(&mut self, s: f32) {
        self.search.scroll = s;
        self.search.scroll_from = None;
    }

    /// The list scrolled so the current match is in it.
    fn ensure_row_visible(&mut self) {
        let Some(pl) = self.panel_layout() else { return };
        if pl.rows == 0 || self.search.picking {
            return;
        }
        let y = self.search.cur as f32 * ROW_H;
        let h = pl.rows as f32 * ROW_H;
        if y < self.search.scroll {
            self.set_search_scroll(y);
        } else if y + ROW_H > self.search.scroll + h {
            self.set_search_scroll(y + ROW_H - h);
        }
    }

    /// "Hide the others" on or off (kept for the next search).
    pub fn set_search_hide(&mut self, on: bool) {
        if self.settings.search.hide == on {
            return;
        }
        self.settings.search.hide = on;
        flip(&mut self.search.hide_t, HIDE_S);
        self.sync_search_hide();
        self.save_settings_soon();
        self.settings_sent = self.settings_sig();
        self.invalidate();
    }

    /// The new box's name: what was searched for (or the type filter).
    fn results_title(&self) -> String {
        let q = self.search_query();
        let q = q.trim();
        if !q.is_empty() {
            return q.to_string();
        }
        self.search
            .filter
            .and_then(|c| CHIPS.iter().find(|(id, _)| *id == c))
            .map(|(_, s)| t(self.lang, *s).to_string())
            .unwrap_or_else(|| t(self.lang, S::NewBoxTitle).to_string())
    }

    /// "Make a box of these": a new box with this page's matches, in a free spot, its name
    /// ready to change.
    fn make_box_of_matches(&mut self) {
        let keys = self.movable_matches();
        if keys.is_empty() || !self.icons_movable(&keys, None) {
            return;
        }
        let n = keys.len();
        let cols = n.clamp(3, 5);
        let rows = n.div_ceil(cols).min(4);
        let (w, h) = (cols as f32 * self.grid.cell_w + 2.0 * PAD, header_h() + rows as f32 * self.grid.cell_h + 8.0);
        let want = Rect::new(self.work.x + (self.work.w - w) / 2.0, self.work.y + (self.work.h - h) / 2.0, w, h);
        let r = deskboxes_core::pages::clear_spot(&self.layout, want, &self.room());
        let title = self.results_title();
        let style = self.settings.default_style.clone();
        let mut id = 0;
        self.change_layout(|l, _| {
            id = layout::create_box(l, r, &title, style);
            layout::move_to_box(l, &keys, id, None);
        });
        log::info!("search: box {id} made of {n} match(es)");
        self.close_search();
        self.sel.set = keys.into_iter().collect();
        self.begin_rename(crate::app::RenameTarget::Box { id, tab: 0 });
    }

    /// Move to the chosen box, even when a sibling is currently visible.
    fn move_matches_to(&mut self, (id, index): (u32, usize)) {
        let Some(b) = self.box_by_id(id) else { return };
        let Some(target) = b.tabs.get(index) else { return };
        let keys: Vec<ItemKey> = self.movable_matches().into_iter().filter(|k| !target.items.contains(k)).collect();
        if keys.is_empty() || b.settings_for(index).icons_locked() || !self.icons_movable(&keys, None) {
            self.search.picking = false;
            return;
        }
        self.change_layout(|l, _| {
            layout::move_to_tab(l, &keys, id, index, None);
        });
        self.set_active_tab(id, index);
        self.close_search();
        self.sel.set = keys.into_iter().collect();
    }

    /// Where a match is: its box (and tab), or the desktop, and its page when it is another.
    fn place_of(&self, k: &ItemKey) -> String {
        let desk = t(self.lang, S::SearchOnDesktop);
        let in_boxes = |boxes: &[BoxModel]| {
            boxes.iter().find_map(|b| {
                b.tabs.iter().find(|t| t.items.contains(k)).map(|tab| tab.title.clone())
            })
        };
        if let Some(s) = in_boxes(&self.layout.boxes) {
            return s;
        }
        if self.layout.loose.contains_key(k) {
            return desk.to_string();
        }
        for p in deskboxes_core::pages::ids(&self.layout).into_iter().filter(|p| *p != self.layout.page) {
            let Some(c) = self.layout.parked.get(&p) else { continue };
            if let Some(w) = in_boxes(&c.boxes).or_else(|| c.loose.contains_key(k).then(|| desk.to_string())) {
                return format!("{} · {w}", self.page_title(p));
            }
        }
        String::new()
    }

    /// Mark the matched runs without changing the shared label layout.
    #[allow(clippy::too_many_arguments)]
    pub fn paint_search_hits(&self, dc: &Dc, key: &ItemKey, layout: &r::TextLayout, x: f32, y: f32, fg: Color, accent: Color) -> r::R<()> {
        let q = &self.search.query;
        if q.is_empty() || !self.search.set.contains(key) {
            return Ok(());
        }
        // Only resolve the labels actually painted, once per query.
        let mut cache = self.search.highlights.borrow_mut();
        let ranges = cache.entry(key.clone()).or_insert_with(|| {
            let Some(it) = self.items.get(key) else { return vec![] };
            let name = &it.display_name;
            let mut scratch = Scratch::default();
            match self.search.folded.get(key).filter(|f| f.display == *name) {
                Some(f) => f.name.highlights(name, q, &mut scratch),
                None => Folded::new(name).highlights(name, q, &mut scratch),
            }
        });
        // DirectWrite splits wrapped and bidirectional ranges into the actual runs on screen.
        // Shade the accent away from the label's foreground so the letters stay legible.
        let light_text = 0.21 * fg.r + 0.72 * fg.g + 0.07 * fg.b > 0.55;
        let tint = |v: f32| if light_text { v * 0.57 } else { 0.54 + v * 0.46 };
        let fill = Color { r: tint(accent.r), g: tint(accent.g), b: tint(accent.b), a: 0.78 * fg.a };
        let mut hits = [windows::Win32::Graphics::DirectWrite::DWRITE_HIT_TEST_METRICS::default(); 8];
        for span in ranges {
            let mut count = 0;
            let hit = |out: &mut [_], n: &mut u32| unsafe { layout.HitTestTextRange(span.start, span.end - span.start, x, y, Some(out), n) };
            let mut extra;
            let runs = if hit(&mut hits, &mut count).is_ok() {
                &hits[..count as usize]
            } else if count as usize > hits.len() {
                extra = vec![Default::default(); count as usize];
                if hit(&mut extra, &mut count).is_err() {
                    continue;
                }
                &extra[..count as usize]
            } else {
                continue;
            };
            for h in runs {
                if h.isText.as_bool() && !h.isTrimmed.as_bool() && h.width > 0.0 {
                    let rect = r::rect(h.left - 1.0, h.top + 0.5, h.width + 2.0, h.height - 1.0);
                    r::fill_round(dc, rect, 2.5, fill)?;
                    r::fill_round(dc, r::rect(h.left, h.top + h.height - 1.5, h.width, 1.25), 0.6, Color { a: fg.a, ..accent })?;
                }
            }
        }
        Ok(())
    }

    /// The panel above (or below) the field.
    fn paint_panel(&self, dc: &Dc) -> r::R<()> {
        let a = eased(self.search.panel, self.search.panel_t, PANEL_S);
        if a <= 0.01 {
            return Ok(());
        }
        let Some(pl) = self.panel_layout() else { return Ok(()) };
        // Sliding out of the field.
        let dy = (1.0 - a) * 12.0 * if self.search_on_top() { -1.0 } else { 1.0 };
        let o = |x: Rect| x.offset(0.0, dy);
        // (In the field's look: Settings › Search › Look.)
        let lk = self.pill_look(self.light);
        let f = o(pl.frame);
        // (Its corners follow the field's: square field, square panel.)
        let pr = PANEL_R * lk.round.max(0.34);
        if lk.shadow {
            for (spread, alpha) in [(1.0, 0.12), (4.0, 0.06), (10.0, 0.04)] {
                r::fill_round(dc, rf(f.offset(0.0, spread * 0.5).inflate(spread)), pr + spread, rgba(0, 0, 0, alpha * a))?;
            }
        }
        let frosted = lk.blur && {
            r::push_clip(dc, rf(f));
            let fr = self.frost(dc, f, pr, self.settings.default_style.blur as i32)?;
            r::pop_clip(dc);
            fr
        };
        let opacity = if lk.scheme { glass_alpha(lk.opacity) } else { lk.opacity * if frosted { 0.86 } else { 1.0 } };
        r::fill_round(dc, rf(f), pr, Color { a: opacity * a, ..lk.bg })?;
        if let Some((c, w)) = lk.outline {
            r::stroke_round(dc, rf(f.inflate(-w / 2.0)), (pr - w / 2.0).max(0.0), Color { a: c.a * a, ..c }, w)?;
        }
        let lk = lk.on_glass(self, f, opacity);
        let fg = lk.text(a);
        let accent = |al: f32| Color { a: al * a, ..lk.accent };
        let soft = |al: f32| lk.soft(al * a);
        let on_accent = Color { a, ..lk.on_accent };
        let hov = self.search.hover_ctl;
        let (ix, iw) = (f.x + PANEL_PAD, f.w - 2.0 * PANEL_PAD);
        let head_y = f.y + PANEL_PAD;
        // How many were found (or what the list is for now).
        let head = if self.search.picking {
            t(self.lang, S::SearchPickBox).replace("{n}", &self.movable_matches().len().to_string())
        } else if pl.count == 0 {
            t(self.lang, S::NoResults).to_string()
        } else {
            t(self.lang, S::SearchFound).replace("{n}", &pl.count.to_string())
        };
        let head_w = pl.toggle.map_or(iw, |r| r.x - ix - 8.0);
        let hl = self.gpu.label(&self.tip_tf_bold, &head, head_w.max(1.0), 20.0, 1, false)?;
        r::draw_text(dc, &hl, ix + 6.0, head_y + (HEAD_H - r::text_height(&hl)) / 2.0, Color { a: fg.a * 0.85, ..fg })?;
        // "Hide the others": a label and a switch.
        if let Some(tr) = pl.toggle.map(o) {
            if hov == Some(PanelCtl::Toggle) {
                r::fill_round(dc, rf(tr), 6.0, soft(0.06))?;
            }
            let k = eased(self.settings.search.hide, self.search.hide_t, HIDE_S);
            let ll = self.gpu.label(&self.tip_tf, t(self.lang, S::SearchHideOthers), tr.w, 20.0, 1, false)?;
            r::draw_text(dc, &ll, tr.x + 8.0, tr.y + (tr.h - r::text_height(&ll)) / 2.0, fg)?;
            let track = Rect::new(tr.right() - 8.0 - 36.0, tr.y + (tr.h - 18.0) / 2.0, 36.0, 18.0);
            if k > 0.01 {
                r::fill_round(dc, rf(track), 9.0, accent(k))?;
            }
            r::stroke_round(dc, rf(track.inflate(-0.5)), 9.0, Color { a: fg.a * 0.6 * (1.0 - k), ..fg }, 1.0)?;
            let kx = track.x + 9.0 + k * 18.0;
            let knob = Rect::new(kx - 5.0, track.y + 4.0, 10.0, 10.0);
            let kc = if k > 0.5 { on_accent } else { Color { a: fg.a * 0.8, ..fg } };
            r::fill_round(dc, rf(knob), 5.0, kc)?;
        }
        // Type filters.
        for (cat, text, cr) in &pl.chips {
            let cr = o(*cr);
            let sel = self.search.filter == *cat;
            if sel {
                r::fill_round(dc, rf(cr), 13.0, accent(0.95))?;
            } else {
                r::fill_round(dc, rf(cr), 13.0, soft(if hov == Some(PanelCtl::Chip(*cat)) { 0.12 } else { 0.06 }))?;
                r::stroke_round(dc, rf(cr.inflate(-0.5)), 13.0, soft(0.10), 1.0)?;
            }
            let l = self.gpu.label(&self.tip_tf, text, cr.w, 20.0, 1, false)?;
            r::draw_text(dc, &l, cr.x + (cr.w - r::text_width(&l)) / 2.0, cr.y + (cr.h - r::text_height(&l)) / 2.0, if sel { on_accent } else { fg })?;
        }
        // The list.
        if let Some(lr) = pl.list.map(o) {
            r::push_clip(dc, rf(lr));
            let scroll = self.search_scroll_shown();
            let first = (scroll / ROW_H).floor() as usize;
            let targets = if self.search.picking { self.move_targets() } else { vec![] };
            if pl.count == 0 && !self.search.picking {
                let l = self.gpu.label(&self.tip_tf, t(self.lang, S::NoResults), iw, 20.0, 1, false)?;
                r::draw_text(dc, &l, lr.x + 12.0, lr.y + (ROW_H - r::text_height(&l)) / 2.0, Color { a: fg.a * 0.6, ..fg })?;
            }
            for i in first..pl.count.min(first + pl.rows + 1) {
                let row = Rect::new(lr.x, lr.y + i as f32 * ROW_H - scroll, lr.w, ROW_H);
                let selected = if self.search.picking { i == self.search.pick_cur } else { i == self.search.cur };
                let row_bg = mix(lk.bg, lk.accent, if selected { 0.22 } else { 0.0 });
                let fg = if lk.scheme { Color { a, ..readable(lk.fg, row_bg, 4.5) } } else { fg };
                let secondary = readable(Color { a: 0.6, ..fg }, row_bg, 3.5);
                let secondary = Color { a: secondary.a * a, ..secondary };
                if selected {
                    r::fill_round(dc, rf(row.inflate(-1.0)), 6.0, accent(0.22))?;
                    r::fill_round(dc, rf(Rect::new(row.x + 1.0, row.y + 12.0, 3.0, ROW_H - 24.0)), 1.5, accent(1.0))?;
                } else if hov == Some(PanelCtl::Row(i)) {
                    r::fill_round(dc, rf(row.inflate(-1.0)), 6.0, soft(0.07))?;
                }
                let tx = row.x + 44.0;
                if self.search.picking {
                    let Some(tab) = targets.get(i).and_then(|(id, ix)| self.box_by_id(*id)?.tabs.get(*ix)) else { continue };
                    if let Ok(g) = self.gpu.label(&self.glyph_tf, "\u{E8A9}", 24.0, 24.0, 1, true) {
                        r::draw_text(dc, &g, row.x + 12.0, row.y + (ROW_H - r::text_height(&g)) / 2.0, Color { a: fg.a * 0.8, ..fg })?;
                    }
                    let n = tab.items.len();
                    let cl = self.gpu.label(&self.tip_tf, &n.to_string(), 80.0, 20.0, 1, false)?;
                    let cw = r::text_width(&cl);
                    r::draw_text(dc, &cl, row.right() - 12.0 - cw, row.y + (ROW_H - r::text_height(&cl)) / 2.0, secondary)?;
                    let nl = self.gpu.label(&self.search_tf, &tab.title, (row.right() - 24.0 - cw - tx).max(20.0), 20.0, 1, false)?;
                    r::draw_text(dc, &nl, tx, row.y + (ROW_H - r::text_height(&nl)) / 2.0, fg)?;
                    continue;
                }
                let Some(k) = self.search.matches.get(i) else { continue };
                let Some(it) = self.items.get(k) else { continue };
                if let Some((_, bmp)) = self.icon_bitmap(it, &self.metrics(None)) {
                    let sz = unsafe { bmp.GetSize() };
                    let sc = 24.0 / sz.width.max(sz.height).max(1.0);
                    let (bw, bh) = (sz.width * sc, sz.height * sc);
                    let d = Rect::new(row.x + 10.0 + (24.0 - bw) / 2.0, row.y + (ROW_H - bh) / 2.0, bw, bh);
                    r::draw_bitmap(dc, bmp, rf(d), a);
                }
                let place = self.place_of(k);
                let pw = if place.is_empty() { 0.0 } else { self.text_w(&place).min(lr.w * 0.42) };
                if pw > 0.0 {
                    let pll = self.gpu.label(&self.tip_tf, &place, pw + 1.0, 20.0, 1, false)?;
                    r::draw_text(dc, &pll, row.right() - 12.0 - r::text_width(&pll), row.y + (ROW_H - r::text_height(&pll)) / 2.0, secondary)?;
                }
                let nl = self.gpu.label(&self.search_tf, &it.display_name, (row.right() - 24.0 - pw - tx).max(20.0), 20.0, 1, false)?;
                let ty = row.y + (ROW_H - r::text_height(&nl)) / 2.0;
                self.paint_search_hits(dc, k, &nl, tx, ty, fg, lk.accent)?;
                r::draw_text(dc, &nl, tx, ty, fg)?;
            }
            r::pop_clip(dc);
            // More than fits: a thin bar showing where the list is.
            if pl.count > pl.rows {
                let dy = lr.y - pl.list.map(|l| l.y).unwrap_or(lr.y);
                self.paint_bar(dc, crate::scrollbar::Bar::Results, soft(1.0), 1.0, dy)?;
            }
        }
        // Buttons.
        for (br, ctl, s, strong) in [(pl.make, PanelCtl::Make, S::SearchMakeBox, true), (pl.mv, PanelCtl::Move, S::SearchMoveToBox, false), (pl.cancel, PanelCtl::Cancel, S::Cancel, false)] {
            let Some(br) = br.map(o) else { continue };
            let h = hov == Some(ctl);
            if strong {
                r::fill_round(dc, rf(br), 6.0, accent(if h { 0.85 } else { 1.0 }))?;
            } else {
                r::fill_round(dc, rf(br), 6.0, soft(if h { 0.12 } else { 0.07 }))?;
                r::stroke_round(dc, rf(br.inflate(-0.5)), 6.0, soft(0.10), 1.0)?;
            }
            let l = self.gpu.label(&self.tip_tf, t(self.lang, s), br.w, 20.0, 1, false)?;
            r::draw_text(dc, &l, br.x + (br.w - r::text_width(&l)) / 2.0, br.y + (br.h - r::text_height(&l)) / 2.0, if strong { on_accent } else { fg })?;
        }
        Ok(())
    }
}
