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

pub(crate) mod motion;

use crate::beat::Gone;
use crate::app::{ease_out, header_h, App, Drag, Hit, PAD};
use crate::moving::Moved;
use crate::textedit::TextEdit;
use crate::flex::{Pressed, ThumbOf};
use crate::widgets::win::{switch_thumb, switch_way, BoxLine, Type};
use crate::appearance::{glass_alpha, ink, mix, readable};
use deskboxes_core::find::{Folded, Query, Scratch};
use deskboxes_core::*;
use deskboxes_i18n::{t, S};
use deskboxes_render::{self as r, rgba, Color, Dc, RectF};
use serde_json::json;
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};
use windows::core::PCWSTR;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

pub use deskboxes_core::find::fold;

/// Width change of the pill when it opens or closes, s.
const PILL_ANIM_S: f32 = crate::pace::NORMAL;
/// The pill's fade between quiet and full, s.
const PILL_FADE_S: f32 = crate::pace::QUICK;
/// Non-matching icons fading out, s.
const DIM_S: f32 = crate::pace::NORMAL;
/// Its height at the usual size, a text box's of Windows (Settings › Search › Size: 28, 32, 40).
const PILL_H: f32 = 32.0;
const PILL_IDLE_W: f32 = 220.0;
/// The button at its end (the magnifier), and the room beside that.
const PILL_BTN: f32 = 32.0;
const PILL_BTN_EDGE: f32 = 4.0;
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
/// How much the quiet field shows.
const IDLE_ALPHA: f32 = 1.0;
/// The panel sliding out of the field (and back), s; "Hide the others" fading, s.
const PANEL_S: f32 = crate::pace::LARGE;
const HIDE_S: f32 = crate::pace::NORMAL;
/// The line under a chosen filter growing, s.
const FILTER_S: f32 = crate::pace::NORMAL;
const PANEL_GAP: f32 = 8.0;
// The list of what was found, as a flyout of WinUI's with its controls in it, line in and all.
/// Its corners (`OverlayCornerRadius`), the most they are rounded, and the room above its head.
const PANEL_R: f32 = 8.0;
const PANEL_R_MAX: f32 = 16.0;
/// The corners of the sheet in the style "Glass".
const SHEET_R: f32 = 26.0;
/// The least it is wide.
const SHEET_W: f32 = 320.0;
/// There the field is this much higher while it is typed into, and its letters as much larger.
const SHEET_FIELD: f32 = 1.5;
/// A result there: its icon, its name, and under that where it is.
const SHEET_ROW: f32 = 54.0;
const SHEET_ROWS: usize = 6;
const PANEL_TOP: f32 = 13.0;
/// From its sides to its text, to what ends it at the right, and to a row's background.
const PANEL_TEXT: f32 = 17.0;
const PANEL_END: f32 = 13.0;
const PANEL_ROW: f32 = 5.0;
const HEAD_H: f32 = 32.0;
const CHIPS_H: f32 = 42.0;
/// A filter's height, and the room between two.
const CHIP_H: f32 = 28.0;
const CHIP_GAP: f32 = 4.0;
/// How far from the sides of the sheet of glass its text and buttons are.
const SHEET_X: f32 = 20.0;
const ROW_H: f32 = 40.0;
/// The buttons under the list, and the room around them.
const FOOT_H: f32 = 60.0;
const FOOT_TOP: f32 = 12.0;
const FOOT_BTN: f32 = 32.0;
const MAX_ROWS: usize = 7;
/// Where the text of a header's field begins in it.
const FIND_LEFT: f32 = 10.0;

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
    /// Keys go to the search field.
    pub focused: bool,
    /// None: the whole desktop; Some(box): that box only (its field is in its title).
    pub scope: Option<u32>,
    /// The fields in boxes' titles: out or going back in, how far out it was then, and when.
    pub in_boxes: HashMap<u32, (bool, f32, Instant)>,
    /// The pointer is on the pill / on its clear button.
    pub hover: bool,
    pub hover_x: bool,
    pub hover_t: Instant,
    /// The pill is open (wide); since when.
    pub open: bool,
    pub open_t: Instant,
    /// How far it was open then.
    open_from: f32,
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
    /// How high the results were on the sheet of glass when they were last there: from that it goes back in.
    sheet_h: std::cell::Cell<f32>,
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
    /// The type filter was changed (the line under it grows).
    pub filter_t: Instant,
    /// What is not found is hidden now, before the next edit: on the whole desktop, or in this box.
    hiding: Option<Option<u32>>,
    /// The left button is held on the text of this field: moved, it selects.
    selecting: Option<Field>,
    motion: Option<motion::Motion>,
    query: Query,
    highlights: std::cell::RefCell<HashMap<ItemKey, Vec<std::ops::Range<u32>>>>,
    /// Names folded for matching, kept between keystrokes: per icon, the display name and file
    /// name they were made from, the display name's and the file name's (None: it folds the same).
    pub folded: HashMap<ItemKey, FoldedName>,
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
    }
}

impl Default for Search {
    fn default() -> Self {
        let past = Instant::now() - Duration::from_secs(5);
        Search {
            ed: TextEdit::new(""),
            focused: false,
            scope: None,
            in_boxes: HashMap::new(),
            scope_items: Default::default(),
            hover: false,
            hover_x: false,
            hover_t: past,
            open: false,
            open_t: past,
            open_from: 0.0,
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
            sheet_h: Default::default(),
            panel_t: past,
            scroll: 0.0,
            scroll_from: None,
            hover_ctl: None,
            picking: false,
            pick_cur: 0,
            hide_t: past,
            filter_t: past,
            hiding: None,
            selecting: None,
            motion: None,
            query: Query::default(),
            highlights: Default::default(),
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
    /// One of Windows' materials, in place of `bg` at `opacity` over the blurred wallpaper.
    pub made: Option<r::Material>,
    pub opacity: f32,
    /// How much it shows at rest.
    pub rest: f32,
    /// Its corners, DIPs.
    pub radius: f32,
    pub blur: bool,
    pub shadow: bool,
    pub outline: Option<(Color, f32)>,
    /// In the style "Glass" (`App::pill_glass`).
    pub glass: bool,
    /// `outline` is what Windows' own have.
    pub usual_line: bool,
}

impl PillLook {
    /// Windows' colors, as it always looked.
    fn windows(light: bool) -> PillLook {
        let (ar, ag, ab) = crate::app::accent_on(light);
        PillLook {
            light,
            scheme: false,
            bg: if light { rgba(0xF9, 0xF9, 0xF9, 1.0) } else { rgba(0x2B, 0x2B, 0x2B, 1.0) },
            fg: if light { rgba(0, 0, 0, 0.9) } else { rgba(255, 255, 255, 1.0) },
            accent: rgba(ar, ag, ab, 1.0),
            on_accent: if light { rgba(255, 255, 255, 1.0) } else { rgba(0, 0, 0, 1.0) },
            border: None,
            made: None,
            opacity: if light { 0.92 } else { 0.88 },
            rest: IDLE_ALPHA,
            radius: 4.0,
            blur: true,
            shadow: true,
            outline: None,
            glass: false,
            usual_line: true,
        }
    }

    /// Account for the wallpaper at low opacity, including a nearly transparent
    /// field over wallpaper of the opposite tone.
    fn on_glass(self, app: &App, rect: Rect, opacity: f32) -> Self {
        let surface = crate::appearance::surface(
            |wall| mix(wall, self.bg, opacity),
            || app.wall_color_at(Pt { x: rect.x + rect.w * 0.5, y: rect.y + rect.h * 0.5 }),
        );
        self.on(surface)
    }

    /// The same on its material.
    fn on_material(self, app: &App, rect: Rect, m: r::Material) -> Self {
        let made = app.material_color(m, Pt { x: rect.x + rect.w * 0.5, y: rect.y + rect.h * 0.5 });
        let more = self.more_color(1.0);
        self.on(mix(made, more, more.a))
    }

    /// Over its material in a scheme: more of the scheme's color than a material has.
    fn more_color(&self, a: f32) -> Color {
        Color { a: if self.scheme { 0.5 * a } else { 0.0 }, ..self.bg }
    }

    fn on(mut self, surface: Color) -> Self {
        self.bg = surface;
        self.fg = readable(self.fg, surface, 4.5);
        self
    }

    /// Its colors for WinUI's controls: Windows' own, unless a scheme or what is behind it takes others.
    fn controls(&self) -> crate::widgets::Look {
        let dark_text = self.fg.r + self.fg.g + self.fg.b < 1.5;
        let look = crate::widgets::controls_look(dark_text, self.bg, self.fg, self.accent, self.on_accent, self.scheme || dark_text != self.light);
        if self.glass { crate::widgets::Look { glass: true, tile: 12.0, ..look } } else { look }
    }

    fn line(&self) -> BoxLine {
        match self.outline {
            Some((_, w)) if self.usual_line => BoxLine::Usual(w),
            Some((c, w)) => BoxLine::Own(c, w),
            None => BoxLine::None,
        }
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
    let e = ease_out(t0.gone() / s);
    if on {
        e
    } else {
        1.0 - e
    }
}

/// Restart a reversible animation from where it is now.
fn flip(t0: &mut Instant, s: f32) {
    let done = (t0.gone() / s).min(1.0);
    *t0 = Instant::now() - Duration::from_secs_f32((1.0 - done) * s);
    crate::anim::set(true);
}

/// A key that changes what is typed in a field, or moves in it. False: not one of those (characters come as
/// `WM_CHAR`).
pub(crate) fn typed_key(ed: &mut TextEdit, vk: VIRTUAL_KEY, ctrl: bool, shift: bool, owner: isize) -> bool {
    match vk {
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
            _ => return false,
        },
        _ => return false,
    }
    true
}

/// A field to search with, as the pointer selects in it.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Field {
    Desktop,
    Box(u32),
    Clip(u32),
}

/// Where a search field in a header is, in a header that ends at `right`: beside its name (`name`: how much of
/// the header that takes), or, without room for both, all of the header from `left` on (true).
pub(crate) fn field_span(left: f32, name: f32, right: f32) -> (f32, bool) {
    const WIDEST: f32 = 220.0;
    const LEAST: f32 = 140.0;
    let room = right - name;
    if room >= LEAST { (room.min(WIDEST), false) } else { ((right - left).max(20.0), true) }
}

/// A search field in a header: a box's, the clipboard widget's.
pub(crate) struct FindField<'a> {
    pub at: Rect,
    pub close: Rect,
    pub rad: f32,
    /// In the style "Glass".
    pub glass: bool,
    /// (None: it is on its way back in, empty.)
    pub ed: Option<&'a TextEdit>,
    /// It has the keyboard, and its caret shows now.
    pub typing: bool,
    pub caret: bool,
    /// What it says while nothing is typed.
    pub hint: &'a str,
    /// How much was found.
    pub count: Option<String>,
    /// How lit its close button is.
    pub hot: f32,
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
            self.pill_usual_w()
        }
    }

    /// For Settings › Search: its width at rest, the widest it can be, and the usual width.
    pub(crate) fn pill_rest_w(&self) -> f32 {
        if self.settings.search.collapsed { self.pill_usual_w() } else { self.pill_idle_w() }
    }
    pub(crate) fn pill_max_w_now(&self) -> f32 {
        self.pill_max_w()
    }
    /// Its width until it is given one: with room for the shortcut at its end where that is on.
    pub(crate) fn pill_usual_w(&self) -> f32 {
        match (self.settings.search.look("hint") == "on", self.settings.search.look("size")) {
            (false, _) => PILL_IDLE_W,
            (_, "l") => 300.0,
            _ => 270.0,
        }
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
            "s" => 28.0,
            "l" => 40.0,
            _ => PILL_H,
        }
    }

    /// How far it is open (0..1, eased).
    fn pill_open(&self) -> f32 {
        let t = self.search.open_t.gone() / self.pill_s();
        let (from, to) = (self.search.open_from, if self.search.open { 1.0 } else { 0.0 });
        from + (to - from) * if self.pill_glass() { crate::pace::spring(t) } else { ease_out(t) }
    }

    /// How long that takes. (On glass longer: all of it is one piece that grows.)
    fn pill_s(&self) -> f32 {
        if self.pill_glass() { crate::pace::LARGE } else { PILL_ANIM_S }
    }

    /// Its height now: on glass it grows as it is opened.
    fn field_h(&self) -> f32 {
        let h = self.pill_h();
        if self.pill_glass() { (h * (1.0 + (SHEET_FIELD - 1.0) * self.pill_open()) * self.scale).round() / self.scale } else { h }
    }

    /// How much larger its letters are drawn than they are laid out, while it grows.
    fn field_k(&self) -> f32 {
        if self.pill_glass() { self.field_h() / (self.pill_h() * if self.search.open { SHEET_FIELD } else { 1.0 }) } else { 1.0 }
    }

    /// The height of one result.
    fn row_h(&self) -> f32 {
        if self.pill_glass() { SHEET_ROW } else { ROW_H }
    }

    /// The text format of its words, for its size.
    fn pill_tf(&self) -> &windows::Win32::Graphics::DirectWrite::IDWriteTextFormat {
        if self.pill_glass() {
            let size = match self.settings.search.look("size") {
                "s" => 0,
                "l" => 2,
                _ => 1,
            };
            return &self.search_tf_glass[size + if self.search.open { 3 } else { 0 }];
        }
        match self.settings.search.look("size") {
            "s" => &self.search_tf_small,
            "l" => &self.search_tf_large,
            _ => &self.search_tf,
        }
    }

    /// Where its words start.
    fn pill_text_x(&self) -> f32 {
        if self.pill_front() { self.field_h() + 4.0 } else { 11.0 }
    }

    /// As it was until 0.3.0 beta 4 (Settings › Search › Style): round, the magnifier in front in the
    /// accent color.
    pub(crate) fn pill_classic(&self) -> bool {
        self.settings.search.look("style") == "classic"
    }

    /// In the style "Glass": the magnifier in front too, and what is found on the same sheet of glass, that
    /// grows out of the field, as Spotlight's does.
    pub(crate) fn pill_glass(&self) -> bool {
        self.settings.search.look("style") == "glass"
    }

    /// Its magnifier is in front.
    fn pill_front(&self) -> bool {
        self.pill_classic() || self.pill_glass()
    }

    /// The magnifier's place: at its end, or in front.
    fn pill_glyph_rect(&self) -> Rect {
        let p = self.pill_rect();
        if self.pill_front() {
            return Rect::new(p.x + 2.0, p.y, p.h, p.h);
        }
        Rect::new(p.right() - PILL_BTN_EDGE - PILL_BTN, p.y + 2.0, PILL_BTN, p.h - 4.0)
    }

    fn pill_max_w(&self) -> f32 {
        (self.work.w - 16.0).clamp(PILL_MIN_W, 1200.0)
    }

    fn pill_wide_w(&self) -> f32 {
        // (On glass what is found is in it: as wide as that needs.)
        let (least, most) = if self.pill_glass() { (SHEET_W, 560.0) } else { (PILL_IDLE_W, 440.0) };
        (self.work.w * 0.5).clamp(least, most).max(self.pill_idle_w())
    }

    /// The pill's middle: where it was dragged, or the middle of the bottom (top) of the screen.
    fn pill_center(&self, h: f32) -> Pt {
        let w = self.work;
        match self.settings.search.at {
            Some([fx, fy]) => Pt { x: w.x + fx * w.w, y: w.y + fy * w.h },
            None if self.settings.search.position == "top" => Pt { x: w.x + w.w / 2.0, y: w.y + 14.0 + h / 2.0 },
            None => Pt { x: w.x + w.w / 2.0, y: w.bottom() - 16.0 - h / 2.0 },
        }
    }

    /// A pill `w` wide around `c`, kept on the screen.
    pub(crate) fn pill_rect_as(&self, c: Pt, w: f32, h: f32) -> Rect {
        let k = self.work;
        let x = (c.x - w / 2.0).clamp(k.x + 4.0, (k.right() - 4.0 - w).max(k.x + 4.0));
        let y = (c.y - h / 2.0).clamp(k.y + 4.0, (k.bottom() - 4.0 - h).max(k.y + 4.0));
        Rect::new(x.round(), y.round(), w.round(), h)
    }

    /// How wide it is when it is open. (On a smaller screen now: no wider than that.)
    fn pill_open_w(&self) -> f32 {
        self.search.open_width.map_or_else(|| self.pill_wide_w(), |w| if self.pill_glass() { w.max(SHEET_W) } else { w }).min(self.pill_max_w().max(PILL_IDLE_W))
    }

    /// The pill, where it is drawn now (its width eases between quiet and open).
    pub fn pill_rect(&self) -> Rect {
        // (Moved onto a snap, or let go mid-glide: easing the last few DIPs in.)
        let o = self.moving.offset(Moved::Search);
        let (idle, wide) = (self.pill_idle_w(), self.pill_open_w());
        let h = self.field_h();
        let w = idle + (wide - idle) * self.pill_open();
        if let Drag::Pill { preview: Some(r), end, .. } = self.drag {
            // Keep growing around the dragged center if the press came
            // before the opening animation finished.
            let c = Pt { x: r.x + r.w / 2.0, y: r.y + r.h / 2.0 };
            let width = if matches!(end, 0 | PILL_PRESS) { w } else { r.w };
            return self.pill_rect_as(c, width, h).offset(o.x, o.y);
        }
        self.pill_rect_as(self.pill_center(h), w, h).offset(o.x, o.y)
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
    fn pill_focus_at(&mut self, p: Pt, dbl: bool) {
        if self.searching() && self.search.scope.is_none() && self.pill_clear_rect().contains(p) {
            self.close_search();
            self.open_search(None);
        } else {
            self.open_search(None);
            self.field_press(Field::Desktop, p, dbl);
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
            self.pill_focus_at(p, dbl);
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
        if preview.is_none() {
            self.move_start(Moved::Search);
        }
        let r = if end == 0 || end == PILL_PRESS {
            self.move_to(Moved::Search, orig.offset(dx, p.y - start.y))
        } else {
            let raw = if end > 0 { orig.w + dx } else { orig.w - dx };
            let collapse = raw < PILL_COLLAPSE_W;
            // Steps of 20, and the usual width.
            let raw = if self.snapping() && !collapse {
                let step = (raw / 20.0).round() * 20.0;
                let usual = self.pill_usual_w();
                if (raw - usual).abs() <= 6.0 { usual } else if (raw - step).abs() <= 4.0 { step } else { raw }
            } else {
                raw
            };
            let w = if collapse { self.pill_h() } else { raw.clamp(PILL_MIN_W, self.pill_max_w()) };
            self.pill_rect_as(Pt { x: if end > 0 { orig.x + w / 2.0 } else { orig.right() - w / 2.0 }, y: orig.y + orig.h / 2.0 }, w, self.field_h())
        };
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
        let Drag::Pill { preview, end, .. } = self.drag else { return false };
        let moved = matches!(end, 0 | PILL_PRESS);
        self.cancel_pill_drag();
        if let Some(r) = preview {
            let k = self.work;
            let s = &mut self.settings.search;
            s.at = Some([((r.x + r.w / 2.0 - k.x) / k.w.max(1.0)).clamp(0.0, 1.0), ((r.y + r.h / 2.0 - k.y) / k.h.max(1.0)).clamp(0.0, 1.0)]);
            if !moved {
                s.collapsed = r.w < PILL_COLLAPSE_W;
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
            // (Nothing is typed in it yet, and the button is up: no place in it to go to.)
            self.open_search(None);
        }
        true
    }

    pub fn cancel_pill_drag(&mut self) -> bool {
        if !matches!(self.drag, Drag::Pill { .. }) {
            return false;
        }
        self.drag = Drag::None;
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
        if self.pill_front() {
            let p = self.pill_rect();
            return Rect::new(p.right() - 5.0 - PILL_BTN, p.y + 2.0, PILL_BTN, p.h - 4.0);
        }
        // (Before the magnifier, as in WinUI's AutoSuggestBox.)
        self.pill_glyph_rect().offset(-PILL_BTN, 0.0)
    }

    /// The magnifier in a box's title (left of the other buttons).
    pub fn header_search_rect(&self, b: &BoxModel) -> Rect {
        self.title_search_rect(b)
    }

    /// The pointer is on it.
    pub fn on_title_search(&self, b: &BoxModel, p: Pt) -> bool {
        let r = self.header_search_rect(b);
        r.w > 0.0 && self.buttons_visible(b) && r.inflate(1.0).contains(p)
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
        self.settings.show_icons && !(self.tucked.0 && self.settings.hide.search) && (self.settings.search.field || (self.search.scope.is_none() && (self.search.open || self.search.focused)))
    }

    /// The field of a box being searched: its title area.
    pub fn box_search_field(&self) -> Option<(u32, Rect)> {
        let id = self.search.scope?;
        if !(self.search.focused || self.searching()) {
            return None;
        }
        let b = self.box_by_id(id)?;
        Some((id, self.box_field(b).0))
    }

    /// This box is being searched: its title has the field in place of its buttons.
    pub fn box_searched(&self, id: u32) -> bool {
        self.search.scope == Some(id) && (self.search.focused || self.searching())
    }

    /// Where a box's search field is: at the right of its title, its tabs or its name beside it. Without
    /// room for both, all of the title (true).
    pub fn box_field(&self, b: &BoxModel) -> (Rect, bool) {
        let (r, (_, side)) = (self.shown_rect(b), crate::app::title_btn(b));
        let last = self.title_slot(b);
        let beside = if b.is_folder() { 28.0 } else { 0.0 } + if b.tabs.len() > 1 { 56.0 * b.tabs.len() as f32 } else { 80.0 };
        let (w, whole) = field_span(side, side + beside + 12.0, r.w - side);
        let x = ((last.right() - w) * self.scale).round() / self.scale;
        (Rect::new(x, last.y, last.right() - x, last.h), whole)
    }

    /// The square at the field's end that closes it.
    pub fn box_field_x(&self, b: &BoxModel) -> Rect {
        let f = self.box_field(b).0;
        let gap = (2.0 * self.scale).round() / self.scale;
        Rect::new(f.right() - f.h + gap, f.y + gap, f.h - 2.0 * gap, f.h - 2.0 * gap)
    }

    /// How far a box's search field has come out (0..1, eased).
    pub fn box_field_out(&self, id: u32) -> f32 {
        self.search.in_boxes.get(&id).map_or(0.0, |(out, from, t0)| {
            let to = f32::from(*out);
            from + (to - from) * crate::app::ease_out(t0.gone() / crate::app::HDR_ROOM_S)
        })
    }

    /// The fields come out and go back in as boxes begin and end being searched.
    fn sync_box_fields(&mut self) {
        let now = self.box_search_field().map(|(id, _)| id);
        self.search.in_boxes.retain(|_, (out, _, t0)| *out || t0.gone() < crate::app::HDR_ROOM_S);
        let mut turned: Vec<(u32, bool)> = self.search.in_boxes.iter().filter(|(id, s)| s.0 != (now == Some(**id))).map(|(id, s)| (*id, !s.0)).collect();
        turned.extend(now.filter(|id| !self.search.in_boxes.contains_key(id)).map(|id| (id, true)));
        for (id, out) in turned {
            let from = if crate::pages::windows_animates() { self.box_field_out(id) } else { f32::from(out) };
            self.search.in_boxes.insert(id, (out, from, crate::beat::now()));
            crate::anim::set(true);
        }
    }

    fn set_open(&mut self, open: bool) {
        if self.search.open != open {
            if open {
                self.search.open_width = None;
            }
            // Reverse from where the width is now.
            self.search.open_from = self.pill_open();
            self.search.open = open;
            self.search.open_t = Instant::now();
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
        // (One search at a time: what is typed goes to this one.)
        self.clip_find_close();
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
        self.sync_box_fields();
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
        self.sync_box_fields();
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
            self.finish_search_change(None, motion);
            self.search.dim_t = None;
            self.search.picking = false;
            self.sync_panel();
            if was {
                self.invalidate();
            }
            return;
        }
        if self.search.dim_t.is_none() {
            self.search.dim_t = Some(crate::beat::now());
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
        if self.search_hiding() {
            return if self.search_hides(k) { 0.0 } else { 1.0 };
        }
        let t = ease_out(t0.gone() / DIM_S);
        1.0 + (DIM_ALPHA - 1.0) * t
    }

    /// The search that hides what it does not find looks for this icon, too.
    fn search_covers(&self, k: &ItemKey) -> bool {
        match self.search.hiding {
            None => false,
            Some(None) => true,
            // (Searching one box: the rest of the desktop is left alone.)
            Some(Some(id)) => match self.box_by_id(id) {
                Some(b) => {
                    let (ig, lg) = (self.items_gen, self.layout_gen);
                    let mut c = self.search.scope_items.borrow_mut();
                    if !matches!(&*c, Some((cid, cig, clg, _)) if *cid == id && *cig == ig && *clg == lg) {
                        *c = Some((id, ig, lg, b.active().into_iter().flat_map(|t| t.items.iter().cloned()).collect()));
                    }
                    c.as_ref().map(|(_, _, _, set)| set.contains(k)).unwrap_or(false)
                }
                None => false,
            },
        }
    }

    /// How far searching has gone in (0..1, with the others' fading): icons and boxes stop
    /// blending into the wallpaper meanwhile, so the matches stand out.
    pub fn search_unblend(&self) -> f32 {
        match self.search.dim_t {
            Some(t0) => ease_out(t0.gone() / DIM_S),
            None => 0.0,
        }
    }

    /// What is not found is hidden: always in a box that is searched, on the desktop with "Hide the others".
    fn hide_requested(&self) -> Option<Option<u32>> {
        let s = &self.settings.search;
        (self.searching() && (self.search.scope.is_some() || (s.hide_toggle && s.hide))).then_some(self.search.scope)
    }

    pub fn search_hiding(&self) -> bool {
        self.search.hiding.is_some()
    }

    /// The whole desktop's search hides what it does not find.
    pub fn search_hiding_all(&self) -> bool {
        self.search.hiding == Some(None)
    }

    /// Box `id` shows only what was found.
    pub fn search_hides_in(&self, id: u32) -> bool {
        self.search.hiding.is_some_and(|scope| scope.is_none_or(|s| s == id))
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

    /// The matches a box shows while the others are hidden, closed up (None: all its icons).
    pub fn search_shown_filter(&self, b: &BoxModel) -> Option<(u64, &HashSet<ItemKey>)> {
        self.search_hides_in(b.id).then_some((self.search.gen, &self.search.set))
    }

    /// An icon that is hidden, as it was not found (not there for the pointer either).
    pub fn search_hides(&self, k: &ItemKey) -> bool {
        !self.search.set.contains(k) && self.search_covers(k)
    }

    /// A tab (not open) holding matches gets a dot.
    pub fn tab_has_matches(&self, tab: &Tab) -> bool {
        self.searching() && tab.items.iter().any(|k| self.search.set.contains(k))
    }

    pub fn search_animating(&self) -> bool {
        self.search.motion.is_some()
            || self.search.panel_t.gone() < PANEL_S
            || self.search.hide_t.gone() < HIDE_S
            || self.search.open_t.gone() < self.pill_s()
            || self.search.in_boxes.values().any(|(.., t0)| t0.gone() < crate::app::HDR_ROOM_S)
            || self.search.hover_t.gone() < PILL_FADE_S
            || self.search.dim_t.map(|t| t.gone() < DIM_S).unwrap_or(false)
            || self.search.scroll_from.is_some_and(|(_, t0)| t0.gone() < crate::app::SCROLL_S)
    }

    /// Where the results list is scrolled to as drawn: gliding to `scroll`, as a box's list does.
    pub fn search_scroll_shown(&self) -> f32 {
        let to = self.search.scroll;
        match self.search.scroll_from {
            Some((from, t0)) if self.settings.extras.smooth_scroll => from + (to - from) * crate::app::ease_out(t0.gone() / crate::app::SCROLL_S),
            _ => to,
        }
    }

    /// The results list scrolled to `s` (gliding there from where it is drawn).
    fn set_search_scroll(&mut self, s: f32) {
        let from = self.search_scroll_shown();
        self.search.scroll = s;
        if self.settings.extras.smooth_scroll && (from - s).abs() > 0.5 {
            self.search.scroll_from = Some((from, crate::beat::now()));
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
            let done = (self.search.hover_t.gone() / PILL_FADE_S).min(1.0);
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
    pub fn search_click(&mut self, p: Pt, hit: &Hit, dbl: bool) -> bool {
        if let Some((id, f)) = self.box_search_field() {
            if f.contains(p) && matches!(hit, crate::app::Hit::Header { id: h, .. } if *h == id) {
                // The × at the field's right end closes it; elsewhere the field takes the keyboard.
                if self.box_by_id(id).is_some_and(|b| self.box_field_x(b).contains(p)) {
                    self.close_search();
                } else {
                    self.open_search(Some(id));
                    self.field_press(Field::Box(id), p, dbl);
                }
                return true;
            }
        }
        if let crate::app::Hit::Header { id, .. } = hit {
            if let Some(b) = self.box_by_id(*id) {
                if self.on_title_search(b, p) && (self.hover_hdr.map(|h| h.0 == *id).unwrap_or(false) || self.hdr_kept(b) > 0.5) {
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

    /// The character of a field's text at `p`.
    fn field_pos(&self, field: Field, p: Pt) -> Option<usize> {
        let ((l, x), ed) = match field {
            Field::Desktop => (self.pill_text_layout()?, &self.search.ed),
            Field::Box(id) => {
                let b = self.box_by_id(id).filter(|_| self.box_searched(id))?;
                (self.find_text(&self.box_find(b, self.box_field(b).0, true))?, &self.search.ed)
            }
            Field::Clip(id) => {
                let (at, ed) = self.clip_find_text(id)?;
                (at, ed)
            }
        };
        Some(ed.char_pos(r::caret_at(&l, p.x - x)))
    }

    fn field_ed(&mut self, field: Field) -> Option<&mut TextEdit> {
        match field {
            Field::Clip(id) => self.clip_find_ed(id),
            _ => Some(&mut self.search.ed),
        }
    }

    fn field_moved(&mut self, field: Field) {
        match field {
            Field::Clip(_) => self.clip_find_caret(),
            _ => self.restart_search_caret(),
        }
        self.invalidate_local();
    }

    /// The left button goes down on a field's text: the caret goes there (Shift: selecting up to it), twice
    /// takes the word. Held and moved, it selects.
    pub(crate) fn field_press(&mut self, field: Field, p: Pt, dbl: bool) {
        let Some(i) = self.field_pos(field, p) else { return };
        let Some(ed) = self.field_ed(field) else { return };
        if dbl {
            let (a, b) = ed.word_at(i);
            ed.move_to(a, false);
            ed.move_to(b, true);
        } else {
            ed.move_to(i, crate::app::key_down(VK_SHIFT));
            self.search.selecting = Some(field);
            unsafe {
                SetCapture(self.hwnd);
            }
        }
        self.field_moved(field);
    }

    /// The pointer moved with the button held on a field's text (true).
    pub fn field_drag(&mut self, p: Pt) -> bool {
        let Some(field) = self.search.selecting else { return false };
        if let Some(i) = self.field_pos(field, p) {
            if let Some(ed) = self.field_ed(field) {
                ed.move_to(i, true);
            }
            self.field_moved(field);
        }
        true
    }

    /// The button is let go, or lost. Whether it was held on a field's text.
    pub fn field_release(&mut self) -> bool {
        self.search.selecting.take().is_some()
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
                    let (top, rows) = (self.search.pick_cur as f32 * self.row_h(), self.panel_layout().map(|p| p.rows).unwrap_or(1) as f32);
                    if top < self.search.scroll {
                        self.search.scroll = top;
                    } else if top + self.row_h() > self.search.scroll + rows * self.row_h() {
                        self.search.scroll = top + self.row_h() - rows * self.row_h();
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
            _ => {
                if !typed_key(ed, vk, ctrl, shift, owner) {
                    return;
                }
            }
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
        let room = p.right() - x - if self.pill_front() { 1.0 } else { 2.0 } * PILL_BTN - 72.0;
        let cx = r::caret_x(&l, self.search.ed.utf16_pos(self.search.ed.caret));
        let left = self.search.ed.follow(cx, r::text_width(&l), room - 4.0);
        Some((l, x - left))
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
        let (ar, ag, ab) = crate::app::accent_on(light);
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
        // An accent chosen in place of the palette's, or of Windows' with its colors.
        let chosen = match s.look("schemeAccent") {
            "windows" => {
                let (r, g, b) = crate::app::accent_on(lk.light);
                Some(rgba(r, g, b, 1.0))
            }
            c => hex(c),
        };
        if let Some(c) = chosen {
            lk.accent = readable(c, lk.bg, 3.2);
            lk.border = lk.border.map(|_| c);
        }
        if lk.scheme {
            lk.fg = readable(lk.fg, lk.bg, 5.5);
            lk.accent = readable(lk.accent, lk.bg, 3.2);
        }
        lk.on_accent = ink(lk.accent);
        lk.opacity = s.look_num("opacity", lk.opacity, 0.3, 1.0);
        lk.blur = s.look("blur") != "off";
        let own = lk.scheme.then(|| [lk.bg.r, lk.bg.g, lk.bg.b].map(|v| (v * 255.0).round() as u8).into());
        if let Some(m) = crate::liquid::made_of(s.surface(), lk.light, own, s.look("clear").parse().ok().filter(|c: &f32| c.is_finite())) {
            // (`bg` and `opacity` for where it can't be one: over a box's title, in Settings.)
            lk = PillLook { made: Some(m), bg: m.plain(), opacity: if m.system_mica { 1.0 } else if m.kind == r::Kind::Mica { 0.92 } else { 0.85 }, blur: !m.system_mica, ..lk };
        }
        lk.rest = s.look_num("rest", IDLE_ALPHA, 0.2, 1.0);
        let classic = self.pill_classic();
        lk.glass = self.pill_glass();
        lk.radius = s.look_num("radius", if classic || lk.glass { SEARCH_RADIUS_MAX } else { lk.radius }, 0.0, SEARCH_RADIUS_MAX);
        lk.usual_line = s.look("outline").is_empty() && !classic && !lk.glass;
        lk.shadow = s.look("shadow") != "off";
        if let Some(m) = lk.made.as_mut().filter(|m| m.kind == r::Kind::Liquid) {
            m.shadow = lk.shadow;
        }
        let w = s.look_num("outlineW", 1.0, 0.5, 4.0);
        let accent = lk.border.unwrap_or(lk.accent);
        lk.outline = match s.look("outline") {
            "none" => None,
            "accent" => Some((Color { a: 0.95, ..accent }, w)),
            "white" => Some((rgba(255, 255, 255, 0.6), w)),
            "black" => Some((rgba(0, 0, 0, 0.5), w)),
            "custom" => Some((hex(s.look("outlineColor")).unwrap_or(accent), w)),
            // (Glass has light around its edge, no line.)
            "" if lk.glass && lk.made.is_some_and(|m| m.kind == r::Kind::Liquid) => None,
            // (The old one in a palette: a line in its color.)
            _ if classic && lk.scheme => Some((Color { a: 0.55, ..accent }, w)),
            _ => Some((Color { a: if lk.light { 0.09 } else { 0.11 }, ..lk.fg }, w)),
        };
        lk
    }

    fn draw_query(&self, dc: &Dc, ed: &TextEdit, l: &r::TextLayout, x: f32, y: f32, h: f32, fg: Color, accent: Color, caret: bool) -> r::R<()> {
        let (a, b) = ed.sel();
        if a != b {
            let (x0, x1) = (r::caret_x(l, ed.utf16_pos(a)), r::caret_x(l, ed.utf16_pos(b)));
            r::fill_rect(dc, rf(Rect::new(x + x0, y, x1 - x0, h)), Color { a: 0.6, ..accent })?;
        }
        r::draw_text(dc, l, x, y, fg)?;
        if caret {
            let cx = x + r::caret_x(l, ed.utf16_pos(ed.caret));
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
        let p = self.pill_rect();
        let out = eased(self.search.panel, self.search.panel_t, PANEL_S);
        if self.pill_glass() && out > 0.01 {
            return self.paint_glass_sheet(dc, p, out);
        }
        self.paint_panel(dc)?;
        let s = &self.search;
        let lk = self.pill_look(self.light);
        let global = s.scope.is_none();
        let awake = s.hover || (global && (s.focused || self.searching()));
        let ft = ease_out(s.hover_t.gone() / PILL_FADE_S);
        let a = if awake { lk.rest + (1.0 - lk.rest) * ft } else { 1.0 + (lk.rest - 1.0) * ft };
        let a = if global && (s.focused || self.searching()) { 1.0 } else { a };
        let rad = lk.radius.min(p.h / 2.0);
        let lk = self.paint_sheet(dc, p, rad, a, 6, &lk)?;
        if a < 0.999 {
            r::push_layer(dc, rf(p.inflate(1.0)), a)?;
        }
        let res = self.paint_field(dc, p, rad, if s.hover { ft } else { 1.0 - ft }, &lk);
        if a < 0.999 {
            r::pop_layer(dc);
        }
        res
    }

    /// What the field is on, at `p`: as far there as `a`. Its look on that.
    fn paint_sheet(&self, dc: &Dc, p: Rect, rad: f32, a: f32, shadow: usize, lk: &PillLook) -> r::R<PillLook> {
        if lk.shadow {
            crate::widgets::gfx::soft_shadow(dc, p, rad, shadow, a)?;
        }
        // Frosted like the boxes when their blurred wallpaper is at hand.
        let frosted = lk.made.is_none() && lk.blur && {
            r::push_clip(dc, rf(p));
            let f = self.frost(dc, p, rad, self.settings.default_style.blur as i32)?;
            r::pop_clip(dc);
            f
        };
        // Idle fades the lettering and outline. Fading the scheme itself a second
        // time turned light fields gray on dark wallpapers and vice versa.
        let bg_a = if lk.scheme { glass_alpha(lk.opacity) } else { lk.opacity * (0.65 + 0.35 * a) * if frosted { 0.95 } else { 1.0 } };
        match lk.made {
            // (Quiet, all of it fades, not only its letters.)
            Some(m) => {
                self.material_fading(dc, p, rad, m, a)?;
                r::fill_round(dc, rf(p), rad, lk.more_color(a))?;
            }
            None => r::fill_round(dc, rf(p), rad, Color { a: bg_a, ..lk.bg })?,
        }
        Ok(match lk.made {
            Some(m) => lk.on_material(self, p, m),
            None => lk.on_glass(self, p, bg_a),
        })
    }

    /// The field and what is found on one sheet, `out` of the way out of the field.
    fn paint_glass_sheet(&self, dc: &Dc, p: Rect, out: f32) -> r::R<()> {
        let Some(pl) = self.panel_layout() else { return Ok(()) };
        let lk = self.pill_look(self.light);
        let top = self.search_on_top();
        // (What was typed is gone before the sheet is: it goes back in as high as it was, and empty.)
        let gone = !self.search.panel && self.search.matches.is_empty();
        if !gone {
            self.search.sheet_h.set(pl.frame.h);
        }
        let h = self.search.sheet_h.get() * out;
        let snap = |v: f32| (v * self.scale).round() / self.scale;
        let y = if top { p.y } else { snap(p.y - h) };
        let sheet = Rect::new(p.x, y, p.w, if top { snap(p.bottom() + h) - y } else { p.bottom() - y });
        // (From the field's corners to those of a sheet.)
        let small = lk.radius.min(p.h / 2.0);
        let rad = small + ((SHEET_R * lk.radius / SEARCH_RADIUS_MAX) - small) * out;
        let lk = self.paint_sheet(dc, sheet, rad, 1.0, 14, &lk)?;
        let look = lk.controls();
        if let Some((c, w)) = lk.outline {
            r::stroke_round(dc, rf(sheet.inflate(-w / 2.0)), (rad - w / 2.0).max(0.0), c, w)?;
        }
        let line = if top { p.bottom() } else { p.y - 1.0 };
        r::fill_rect(dc, rf(Rect::new(p.x + SHEET_X, line, p.w - 2.0 * SHEET_X, 1.0)), Color { a: 0.14 * out * look.fg.a, ..look.fg })?;
        // (As far as there is glass under it.)
        if gone {
            return self.paint_field(dc, p, small, 0.0, &PillLook { outline: None, ..lk });
        }
        let shown = if top { Rect::new(sheet.x, p.bottom(), sheet.w, sheet.bottom() - p.bottom()) } else { Rect::new(sheet.x, sheet.y, sheet.w, p.y - sheet.y) };
        r::push_layer(dc, rf(shown), out)?;
        let res = self.paint_results(dc, &pl, pl.frame, 0.0, rad, &PillLook { outline: None, ..lk }, &look);
        r::pop_layer(dc);
        res?;
        self.paint_field(dc, p, small, 0.0, &PillLook { outline: None, ..lk })
    }

    /// The field on its material: WinUI's AutoSuggestBox (`p`; `hot`: how far it is pointed at).
    fn paint_field(&self, dc: &Dc, p: Rect, rad: f32, hot: f32, lk: &PillLook) -> r::R<()> {
        let s = &self.search;
        let global = s.scope.is_none();
        let typing = global && s.focused;
        let look = lk.controls();
        let classic = self.pill_classic();
        let k = self.field_k();
        self.set_font_glass(lk.glass);
        if classic {
            if hot > 0.0 {
                r::fill_round(dc, rf(p), rad, Color { a: 0.05 * hot, ..look.fg })?;
            }
            if let Some((c, w)) = lk.outline {
                r::stroke_round(dc, rf(p.inflate(-w / 2.0)), (rad - w / 2.0).max(0.0), c, w)?;
            }
            // (Typed into: the accent color along its foot.)
            if typing {
                r::push_clip(dc, rf(Rect::new(p.x, p.bottom() - 2.0, p.w, 2.0)));
                let res = r::fill_round(dc, rf(p), rad, lk.accent);
                r::pop_clip(dc);
                res?;
            }
        } else if lk.glass {
            if hot > 0.0 && !typing {
                r::fill_round(dc, rf(p), rad, Color { a: 0.05 * hot, ..look.fg })?;
            }
            if let Some((c, w)) = lk.outline {
                r::stroke_round(dc, rf(p.inflate(-w / 2.0)), (rad - w / 2.0).max(0.0), c, w)?;
            }
        } else {
            self.win_text_box(dc, p, rad, hot, typing, lk.scheme, lk.line(), &look)?;
        }
        // The magnifier: in the middle of a field that is only that, else at its end (or in front).
        let glass = if classic { lk.accent } else { look.fg2 };
        if p.w <= p.h + 0.5 {
            return self.glyph(dc, "\u{E721}", 14.0 * if lk.glass { p.h / self.pill_h() } else { 1.0 }, p.x + p.w / 2.0, p.y + p.h / 2.0, if classic { glass } else { look.fg });
        }
        let g = self.pill_glyph_rect();
        if lk.glass {
            self.glyph(dc, "\u{E721}", 14.0 * (p.h / self.pill_h()).min(1.4), g.x + g.w / 2.0, p.y + p.h / 2.0, glass)?;
        } else {
            self.glyph_centered(dc, "\u{E721}", Pt { x: g.x + g.w / 2.0, y: p.y + p.h / 2.0 }, glass)?;
        }
        let tx = p.x + self.pill_text_x();
        let searching = global && self.searching();
        let end = if searching { self.pill_clear_rect().x - 4.0 } else if self.pill_front() { p.right() - 14.0 } else { g.x };
        r::push_clip(dc, rf(Rect::new(tx - 4.0, p.y, (end - (tx - 4.0)).max(0.0), p.h)));
        if searching {
            // The query, then how many were found.
            let n = s.matches.len();
            let count = if n == 0 { t(self.lang, S::NoResults).to_string() } else { format!("{} / {}", s.cur + 1, n) };
            let cw = self.win_width(&count, Type::Caption);
            if let Some((l, x)) = self.pill_text_layout() {
                let h = r::text_height(&l);
                r::push_clip(dc, rf(Rect::new(tx - 4.0, p.y, (end - cw - 8.0 - (tx - 4.0)).max(0.0), p.h)));
                let mid = p.y + p.h / 2.0;
                crate::widgets::gfx::scaled(dc, tx, mid, k, k, || self.draw_query(dc, &s.ed, &l, x, mid - h / 2.0, h, look.fg, look.accent, s.focused && s.caret_on))?;
                r::pop_clip(dc);
            }
            self.win_text(dc, &count, Type::Caption, end, p.y + p.h / 2.0, 1.0, 120.0, look.fg2)?;
        } else {
            let ph = self.gpu.label(self.pill_tf(), t(self.lang, S::SearchDesktop), (end - tx).max(1.0).floor(), 20.0, 1, false)?;
            let y = p.y + (p.h - r::text_height(&ph)) / 2.0;
            crate::widgets::gfx::scaled(dc, tx, p.y + p.h / 2.0, k, k, || r::draw_text(dc, &ph, tx, y, look.fg2))?;
            if typing && s.caret_on {
                r::fill_rect(dc, rf(Rect::new((tx * self.scale).round() / self.scale, y, 1.0, r::text_height(&ph))), look.fg)?;
            }
            // Settings › Search › Show the shortcut: Ctrl+F before the magnifier, where there is room.
            if self.settings.search.look("hint") == "on" && end - self.win_width("Ctrl+F", Type::Caption) > tx + r::text_width(&ph) + 8.0 {
                self.win_text(dc, "Ctrl+F", Type::Caption, end, p.y + p.h / 2.0, 1.0, 80.0, look.fg3)?;
            }
        }
        r::pop_clip(dc);
        if searching {
            let c = self.pill_clear_rect();
            if s.hover_x {
                let c = if lk.glass { Rect::new(c.x + (c.w - c.w.min(c.h)) / 2.0, c.y + (c.h - c.w.min(c.h)) / 2.0, c.w.min(c.h), c.w.min(c.h)) } else { c };
                r::fill_round(dc, rf(c.inflate(-1.0)), if lk.glass { c.h / 2.0 } else { 4.0_f32.min(rad) }, crate::widgets::win::subtle(look.light))?;
            }
            self.glyph_centered(dc, "\u{E711}", Pt { x: c.x + c.w / 2.0, y: p.y + p.h / 2.0 }, look.fg2)?;
        }
        Ok(())
    }

    /// A box's search field in its title: Windows' text box, whatever the desktop's own search looks like.
    pub fn paint_box_search(&self, dc: &Dc, b: &BoxModel, light: bool) -> r::R<()> {
        let out = self.box_field_out(b.id);
        if out <= 0.0 {
            return Ok(());
        }
        let here = self.box_searched(b.id);
        let full = self.box_field(b).0;
        // (Out of its right end, where the buttons were.)
        let w = full.h + (full.w - full.h) * out;
        let x = ((full.right() - w) * self.scale).round() / self.scale;
        let f = Rect::new(x, full.y, full.right() - x, full.h);
        if out < 1.0 {
            r::push_layer(dc, rf(f.inflate(1.0)), crate::glasstabs::field_for_buttons(out).1)?;
        }
        let res = self.paint_find_field(dc, &self.box_find(b, f, here), light);
        if out < 1.0 {
            r::pop_layer(dc);
        }
        res
    }

    /// A box's field, now at `f` (`here`: it is searched, not only on its way back in).
    fn box_find(&self, b: &BoxModel, f: Rect, here: bool) -> FindField<'_> {
        FindField {
            at: f,
            close: self.box_field_x(b),
            rad: if self.glass_title(b) { f.h / 2.0 } else { crate::app::control_radius(b) },
            glass: self.glass_title(b),
            ed: here.then_some(&self.search.ed),
            typing: self.search.focused || !here,
            caret: here && self.search.focused && self.search.caret_on,
            hint: t(self.lang, S::SearchBox),
            count: (here && self.searching()).then(|| self.found_text(self.search.cur, self.search.matches.len())),
            hot: self.btn_hover(b.id, 3),
        }
    }

    /// Which one of how many that were found is chosen.
    pub(crate) fn found_text(&self, cur: usize, n: usize) -> String {
        if n == 0 { t(self.lang, S::NoResults).to_string() } else { format!("{} / {}", cur + 1, n) }
    }

    /// What is typed in a header's field, laid out, and the x it starts at (None: nothing is).
    pub(crate) fn find_text(&self, q: &FindField) -> Option<(r::TextLayout, f32)> {
        let ed = q.ed.filter(|e| !e.text.is_empty())?;
        let l = self.gpu.label(if q.glass { &self.search_tf_glass[1] } else { &self.search_tf }, &ed.string(), 10_000.0, 20.0, 1, false).ok()?;
        let left = ed.follow(r::caret_x(&l, ed.utf16_pos(ed.caret)), r::text_width(&l), self.find_room(q) - 4.0);
        Some((l, q.at.x + FIND_LEFT - left))
    }

    /// The room for it, before how much was found.
    fn find_room(&self, q: &FindField) -> f32 {
        q.close.x - 4.0 - (q.at.x + FIND_LEFT) - q.count.as_ref().map_or(0.0, |c| self.win_width(c, Type::Caption) + 8.0)
    }

    /// Windows' text box in a header, with a button that closes it.
    pub(crate) fn paint_find_field(&self, dc: &Dc, q: &FindField, light: bool) -> r::R<()> {
        let (ar, ag, ab) = crate::app::accent_on(light);
        let fg = if light { rgba(0, 0, 0, 0.9) } else { rgba(255, 255, 255, 1.0) };
        let look = crate::widgets::Look { glass: q.glass, ..crate::widgets::controls_look(light, fg, fg, rgba(ar, ag, ab, 1.0), fg, false) };
        let (f, close) = (q.at, q.close);
        self.win_text_box(dc, f, q.rad, 0.0, q.typing, false, BoxLine::Usual(1.0), &look)?;
        let (x0, mid, end) = (f.x + FIND_LEFT, f.y + f.h / 2.0, close.x - 4.0);
        r::push_clip(dc, rf(Rect::new(x0 - 2.0, f.y, (end - x0 + 2.0).max(0.0), f.h)));
        if q.ed.is_none_or(|e| e.text.is_empty()) {
            let ph = self.gpu.label(if q.glass { &self.search_tf_glass[1] } else { &self.search_tf }, q.hint, 400.0, 20.0, 1, false)?;
            let y = f.y + (f.h - r::text_height(&ph)) / 2.0;
            r::draw_text(dc, &ph, x0, y, look.fg2)?;
            if q.caret {
                r::fill_rect(dc, rf(Rect::new(((x0 - 1.0) * self.scale).round() / self.scale, y, 1.0, r::text_height(&ph))), look.fg)?;
            }
        } else if let (Some(ed), Some((l, x))) = (q.ed, self.find_text(q)) {
            let h = r::text_height(&l);
            r::push_clip(dc, rf(Rect::new(x0 - 2.0, f.y, (self.find_room(q) + 2.0).max(0.0), f.h)));
            self.draw_query(dc, ed, &l, x, f.y + (f.h - h) / 2.0, h, look.fg, look.accent, q.caret)?;
            r::pop_clip(dc);
            if let Some(count) = &q.count {
                self.win_text(dc, count, Type::Caption, end, mid, 1.0, 120.0, look.fg2)?;
            }
        }
        r::pop_clip(dc);
        if q.hot > 0.0 {
            let c = if light { rgba(0, 0, 0, 0.039) } else { rgba(255, 255, 255, 0.059) };
            r::fill_round(dc, rf(close), q.rad.min(close.h / 2.0), Color { a: c.a * q.hot, ..c })?;
        }
        self.title_glyph(dc, "\u{E711}", close, look.fg2)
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

    fn chip_text(&self, cat: Option<&'static str>, n: usize) -> String {
        match cat {
            None => t(self.lang, S::ChipAll).to_string(),
            Some(c) => {
                let name = CHIPS.iter().find(|(id, _)| *id == c).map(|(_, s)| t(self.lang, *s)).unwrap_or(c);
                format!("{name} {n}")
            }
        }
    }

    /// Where the panel's parts are (None: not out).
    pub fn panel_layout(&self) -> Option<Panel> {
        self.set_font_glass(self.pill_glass());
        if !self.search.panel && eased(false, self.search.panel_t, PANEL_S) <= 0.01 {
            return None;
        }
        let s = &self.settings.search;
        let top = self.search_on_top();
        let pill = self.pill_rect();
        // (On glass it is a part of the field's sheet.)
        let glass = self.pill_glass();
        let (text_in, end_in) = if glass { (SHEET_X, SHEET_X) } else { (PANEL_TEXT, PANEL_END) };
        let gap = if glass { 0.0 } else { PANEL_GAP };
        let w = if glass { pill.w } else { self.pill_wide_w().max(300.0).min(self.pill_max_w()) };
        let x = if glass { pill.x } else { (pill.x + pill.w / 2.0 - w / 2.0).clamp(self.work.x + 8.0, (self.work.right() - 8.0 - w).max(self.work.x + 8.0)).round() };
        let picking = self.search.picking;
        let count = if picking { self.move_targets().len() } else { self.search.matches.len() };
        let chips_on = s.results && !picking && !self.search.chips.is_empty();
        let here = s.results && !picking && !self.movable_matches().is_empty();
        let foot = s.results && (picking || here);
        let (row_h, most) = if glass { (SHEET_ROW, SHEET_ROWS) } else { (ROW_H, MAX_ROWS) };
        // (Without filters or buttons, some room in their place.)
        let under_head = if chips_on { CHIPS_H } else if s.results { 4.0 } else { 0.0 };
        let fixed = PANEL_TOP + HEAD_H + under_head + if foot { FOOT_H } else if s.results { PANEL_ROW } else { PANEL_TOP };
        let room = if top { self.work.bottom() - 8.0 - (pill.bottom() + gap) } else { pill.y - gap - (self.work.y + 8.0) };
        let rows = if s.results { count.min(most).min(((room - fixed) / row_h).floor().max(1.0) as usize) } else { 0 };
        let h = fixed + rows as f32 * row_h;
        // (On a small screen there can be no room for one row on that side: kept on the screen.)
        let y = if top { pill.bottom() + gap } else { pill.y - gap - h };
        let y = y.min(self.work.bottom() - 4.0 - h).max(self.work.y + 4.0);
        let frame = Rect::new(x, y, w, h);
        let mut y = frame.y + PANEL_TOP;
        let toggle = (s.hide_toggle && !picking).then(|| {
            let tw = (self.win_width(t(self.lang, S::SearchHideOthers), Type::Body) + 12.0 + 40.0).ceil();
            Rect::new(frame.right() - end_in - tw, y, tw, HEAD_H)
        });
        y += HEAD_H;
        let mut chips = vec![];
        if chips_on {
            let (mut cx, end, gap) = (x + end_in, frame.right() - end_in, if glass { 8.0 } else { CHIP_GAP });
            let all = std::iter::once((None, 0)).chain(self.search.chips.iter().map(|(c, n)| (Some(*c), *n)));
            for (cat, n) in all {
                let text = self.chip_text(cat, n);
                let cw = (self.win_width(&text, Type::Body) + 24.0).ceil();
                if cx + cw > end {
                    break;
                }
                chips.push((cat, text, Rect::new(cx, y + 6.0, cw, if glass { 24.0 } else { CHIP_H })));
                cx += cw + gap;
            }
            // (On glass all are as wide as each other, as far as there is room.)
            let (n, widest) = (chips.len() as f32, chips.iter().map(|c| c.2.w).fold(0.0, f32::max));
            let each = ((end - x - SHEET_X - gap * (n - 1.0)) / n).min(144.0).floor();
            if glass && each >= widest {
                chips.iter_mut().enumerate().for_each(|(i, c)| (c.2.x, c.2.w) = (x + SHEET_X + i as f32 * (each + gap), each));
            }
        }
        y += under_head;
        let list = (rows > 0).then(|| Rect::new(x + 1.0, y, w - 2.0, rows as f32 * row_h));
        y += rows as f32 * row_h;
        let (mut make, mut mv, mut cancel) = (None, None, None);
        if foot {
            let by = y + FOOT_TOP;
            let wide = |s| self.win_button_w(t(self.lang, s)).ceil();
            if picking {
                let cw = wide(S::Cancel);
                cancel = Some(Rect::new(frame.right() - text_in - cw, by, cw, FOOT_BTN));
            } else {
                let mw = wide(S::SearchMakeBox);
                make = Some(Rect::new(x + text_in, by, mw, FOOT_BTN));
                if !self.move_targets().is_empty() {
                    mv = Some(Rect::new(x + text_in + mw + 8.0, by, wide(S::SearchMoveToBox), FOOT_BTN));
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
            let i = ((p.y - l.y + self.search_scroll_shown()) / self.row_h()).floor() as usize;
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
        let pl = self.panel_layout().filter(|_| self.pill_glass());
        let on = pl.and_then(|pl| [pl.make, pl.mv, pl.cancel].into_iter().enumerate().find_map(|(i, r)| r.filter(|r| r.contains(p)).map(|r| (i, r))));
        if let Some((i, r)) = on {
            self.glass_press(0, Pressed::Panel(i as u8), r, r, false, p);
        }
        match self.panel_ctl_at(p) {
            Some(PanelCtl::Toggle) => {
                self.set_search_hide(!self.settings.search.hide);
                self.thumb_pop(ThumbOf::Others);
            }
            Some(PanelCtl::Chip(c)) => {
                if self.search.filter != c {
                    self.search.filter = c;
                    self.search.filter_t = Instant::now();
                    crate::anim::set(true);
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
            let max = (pl.count.saturating_sub(pl.rows)) as f32 * self.row_h();
            // (From where it is going, so quick turns of the wheel add up.)
            self.set_search_scroll((self.search.scroll - delta as f32 / 120.0 * self.row_h() * 1.5).clamp(0.0, max));
            self.search_hover(p);
            self.invalidate();
        }
        true
    }

    /// The results' scroll bar.
    pub fn search_track(&self) -> Option<crate::scrollbar::Track> {
        let pl = self.panel_layout()?;
        let l = pl.list?;
        let max = (pl.count.saturating_sub(pl.rows)) as f32 * self.row_h();
        use crate::scrollbar::Track;
        if self.pill_glass() {
            // (Beside the rows, over the sheet's edge.)
            return Track::over(l.right() - 3.0, l.y, l.h, l.h, max, self.search_scroll_shown());
        }
        Track::right(l.right() - 1.0, l.y, l.h, l.h, max, self.search_scroll_shown())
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
        let y = self.search.cur as f32 * self.row_h();
        let h = pl.rows as f32 * self.row_h();
        if y < self.search.scroll {
            self.set_search_scroll(y);
        } else if y + self.row_h() > self.search.scroll + h {
            self.set_search_scroll(y + self.row_h() - h);
        }
    }

    /// "Hide the others" on or off (kept for the next search).
    pub fn set_search_hide(&mut self, on: bool) {
        if self.settings.search.hide == on {
            return;
        }
        self.settings.search.hide = on;
        flip(&mut self.search.hide_t, HIDE_S);
        if self.search.panel && self.pill_glass() {
            let at = Rect::new(0.0, 0.0, 40.0, 20.0);
            self.thumb_lit(ThumbOf::Others, switch_way(at, true), switch_thumb(at), on, crate::pages::windows_animates());
        }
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
        // Sliding out of the field, as a flyout of Windows' does: quick at first, then coming to rest.
        let gone = (self.search.panel_t.gone() / PANEL_S).min(1.0);
        let way = if self.search.panel { 1.0 - crate::app::ease_out(gone) } else { crate::app::ease_out(gone) };
        let dy = way * 24.0 * if self.search_on_top() { -1.0 } else { 1.0 };
        let o = |x: Rect| x.offset(0.0, dy);
        // (In the field's look: Settings › Search › Look.)
        let lk = self.pill_look(self.light);
        let f = o(pl.frame);
        // (Its corners go with the field's, twice as round, as Windows' flyouts and controls are.)
        let pr = (PANEL_R * lk.radius / 4.0).min(PANEL_R_MAX);
        if lk.shadow {
            crate::widgets::gfx::soft_shadow(dc, f, pr, 14, a)?;
        }
        let frosted = lk.made.is_none() && lk.blur && {
            r::push_clip(dc, rf(f));
            let fr = self.frost(dc, f, pr, self.settings.default_style.blur as i32)?;
            r::pop_clip(dc);
            fr
        };
        let opacity = if lk.scheme { glass_alpha(lk.opacity) } else { lk.opacity * if frosted { 0.86 } else { 1.0 } };
        match lk.made {
            Some(m) => {
                self.material_fading(dc, f, pr, m, a)?;
                r::fill_round(dc, rf(f), pr, lk.more_color(a))?;
            }
            None => r::fill_round(dc, rf(f), pr, Color { a: opacity * a, ..lk.bg })?,
        }
        let lk = match lk.made {
            Some(m) => lk.on_material(self, f, m),
            None => lk.on_glass(self, f, opacity),
        };
        let look = lk.controls();
        // What is on it fades with it.
        if a < 0.999 {
            r::push_layer(dc, rf(f), a)?;
        }
        let res = self.paint_results(dc, &pl, f, dy, pr, &lk, &look);
        if a < 0.999 {
            r::pop_layer(dc);
        }
        res
    }

    /// What is on the panel (`f`, drawn `dy` lower than it is laid out): WinUI's controls.
    #[allow(clippy::too_many_arguments)]
    fn paint_results(&self, dc: &Dc, pl: &Panel, f: Rect, dy: f32, pr: f32, lk: &PillLook, look: &crate::widgets::Look) -> r::R<()> {
        let o = |x: Rect| x.offset(0.0, dy);
        let row_h = self.row_h();
        let text_in = if look.glass { SHEET_X } else { PANEL_TEXT };
        self.set_font_glass(look.glass);
        // (`SurfaceStrokeColorFlyout`, or the field's own.)
        let line = lk.outline.map(|(c, w)| if lk.usual_line { (crate::widgets::win::flyout_line(look.light), w) } else { (c, w) });
        if let Some((c, w)) = line {
            r::stroke_round(dc, rf(f.inflate(-w / 2.0)), (pr - w / 2.0).max(0.0), c, w)?;
        }
        let hov = self.search.hover_ctl;
        let hot = |c: PanelCtl| if hov == Some(c) { 1.0 } else { 0.0 };
        // How many were found (or what the list is for now).
        let head = if self.search.picking {
            t(self.lang, S::SearchPickBox).replace("{n}", &self.movable_matches().len().to_string())
        } else if pl.count == 0 {
            t(self.lang, S::NoResults).to_string()
        } else {
            t(self.lang, S::SearchFound).replace("{n}", &pl.count.to_string())
        };
        let head_end = pl.toggle.map_or(f.right() - text_in, |r| r.x - 12.0);
        self.win_text(dc, &head, Type::Strong, f.x + text_in, f.y + PANEL_TOP + HEAD_H / 2.0, 0.0, head_end - f.x - text_in, look.fg)?;
        // "Hide the others": a label and a switch.
        if let Some(tr) = pl.toggle.map(o) {
            let mid = tr.y + tr.h / 2.0;
            self.win_text(dc, t(self.lang, S::SearchHideOthers), Type::Body, tr.right() - 52.0, mid, 1.0, tr.w, look.fg)?;
            let lit = eased(self.settings.search.hide, self.search.hide_t, HIDE_S);
            self.win_switch(dc, Rect::new(tr.right() - 40.0, mid - 10.0, 40.0, 20.0), lit, hot(PanelCtl::Toggle), self.thumb(ThumbOf::Others), look)?;
        }
        // Type filters.
        let grown = crate::app::ease_out(self.search.filter_t.gone() / FILTER_S);
        for (cat, text, cr) in &pl.chips {
            let (cr, hot, chosen) = (o(*cr), hov == Some(PanelCtl::Chip(*cat)), self.search.filter == *cat);
            if look.glass {
                // (Lighter plates on the sheet, no color: the chosen one the lightest.)
                let k = 0.10 + if hot { 0.05 } else { 0.0 } + if chosen { 0.16 * grown } else { 0.0 };
                r::fill_round(dc, rf(cr), 7.0, rgba(255, 255, 255, k * if look.light { 2.6 } else { 1.0 }))?;
                self.win_text(dc, text, Type::Body, cr.x + cr.w / 2.0, cr.y + cr.h / 2.0, 0.5, cr.w - 8.0, if chosen { look.fg } else { look.fg2 })?;
                continue;
            }
            self.win_pill(dc, text, cr, hot, chosen, grown, look)?;
        }
        // The list.
        if let Some(lr) = pl.list.map(o) {
            r::push_clip(dc, rf(lr));
            let scroll = self.search_scroll_shown();
            let first = (scroll / row_h).floor() as usize;
            let targets = if self.search.picking { self.move_targets() } else { vec![] };
            let mid = |row: &Rect| row.y + row_h / 2.0;
            for i in first..pl.count.min(first + pl.rows + 1) {
                let inset = if look.glass { 10.0 } else { PANEL_ROW };
                let row = Rect::new(f.x + inset, lr.y + i as f32 * row_h - scroll, f.w - 2.0 * inset, row_h);
                let chosen = if self.search.picking { i == self.search.pick_cur } else { i == self.search.cur };
                let at = if look.glass { Rect::new(row.x, row.y + 1.0, row.w, row_h - 2.0) } else { Rect::new(row.x, row.y + 2.0, row.w, row_h - 4.0) };
                if look.glass {
                    // (Gray, as Spotlight's: the color of the letters over the glass.)
                    let k = if chosen { 0.17 } else { 0.07 * hot(PanelCtl::Row(i)) };
                    r::fill_round(dc, rf(at), 12.0, Color { a: k * look.fg.a * if look.light { 0.6 } else { 1.0 }, ..look.fg })?;
                } else {
                    self.win_row(dc, at, hot(PanelCtl::Row(i)), chosen, look)?;
                }
                let (tx, end, icon_x) = if look.glass { (f.x + 66.0, f.right() - SHEET_X, f.x + 38.0) } else { (f.x + 53.0, f.right() - PANEL_END, f.x + 29.0) };
                if self.search.picking {
                    let Some(tab) = targets.get(i).and_then(|(id, ix)| self.box_by_id(*id)?.tabs.get(*ix)) else { continue };
                    self.glyph(dc, "\u{E8A9}", 16.0, icon_x, mid(&row), look.fg)?;
                    let cw = self.win_text(dc, &tab.items.len().to_string(), Type::Caption, end, mid(&row), 1.0, 80.0, look.fg2)?;
                    self.win_text(dc, &tab.title, Type::Body, tx, mid(&row), 0.0, (end - cw - 12.0 - tx).max(20.0), look.fg)?;
                    continue;
                }
                let Some(k) = self.search.matches.get(i) else { continue };
                let Some(it) = self.items.get(k) else { continue };
                if let Some((_, bmp)) = self.icon_bitmap(it, &self.metrics(None)) {
                    let sz = unsafe { bmp.GetSize() };
                    let sc = if look.glass { 32.0 } else { 24.0 } / sz.width.max(sz.height).max(1.0);
                    let (bw, bh) = (sz.width * sc, sz.height * sc);
                    r::draw_bitmap(dc, bmp, rf(Rect::new(icon_x - bw / 2.0, row.y + (row_h - bh) / 2.0, bw, bh)), 1.0);
                }
                let place = self.place_of(k);
                if look.glass {
                    // (Its name, and under that where it is.)
                    let room = (end - tx).max(20.0);
                    self.text(dc, &it.display_name, crate::widgets::gfx::Face::Text, 14.0, 500, tx, row.y + 24.0, 0.0, room, look.fg)?;
                    self.text(dc, &place, crate::widgets::gfx::Face::Text, 12.0, 400, tx, row.y + 41.0, 0.0, room, look.fg2)?;
                    continue;
                }
                let pw = self.win_text(dc, &place, Type::Caption, end, mid(&row), 1.0, f.w * 0.4, look.fg2)?;
                let nl = self.gpu.label(&self.search_tf, &it.display_name, (end - pw - 12.0 - tx).max(20.0).floor(), 20.0, 1, false)?;
                let ty = row.y + (row_h - r::text_height(&nl)) / 2.0;
                self.paint_search_hits(dc, k, &nl, tx, ty, look.fg, lk.accent)?;
                r::draw_text(dc, &nl, tx, ty, look.fg)?;
            }
            r::pop_clip(dc);
            // More than fits: a thin bar showing where the list is.
            if pl.count > pl.rows {
                let dy = lr.y - pl.list.map(|l| l.y).unwrap_or(lr.y);
                self.paint_bar(dc, crate::scrollbar::Bar::Results, look.fg, 1.0, dy)?;
            }
        }
        // Buttons.
        for (i, (at, ctl, s)) in [(pl.make, PanelCtl::Make, S::SearchMakeBox), (pl.mv, PanelCtl::Move, S::SearchMoveToBox), (pl.cancel, PanelCtl::Cancel, S::Cancel)].into_iter().enumerate() {
            let Some(at) = at.map(o) else { continue };
            let state = (hot(ctl), 0, Pressed::Panel(i as u8));
            if ctl == PanelCtl::Make && !look.glass {
                self.win_accent_button(dc, t(self.lang, s), at, state, look)?;
            } else {
                self.win_text_button(dc, t(self.lang, s), at, state, look)?;
            }
        }
        Ok(())
    }
}
