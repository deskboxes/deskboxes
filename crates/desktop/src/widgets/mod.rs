//! Widgets: a clock, a calendar, the weather, a photo frame, stock prices, a note, a to-do
//! list, how busy the PC is and what plays now, lying on the
//! wallpaper under the boxes (`MonitorLayout::widgets`). Each sits on the boxes' own glass, on
//! glass of its own, or on nothing (white text with a soft shadow, as on the lock screen).
//! Dragged anywhere, snapping to the screen's edges and to the other widgets and boxes; changed
//! from its menu (right-click, or its "…" button) and Settings › Widgets.
//!
//! The kinds draw themselves (`clock.rs` …) in the widget's own coordinates; `gfx.rs` has the
//! drawing, `data.rs` what comes from the web, the clock and the disk.

mod ai;
mod bluetooth;
mod calendar;
pub(crate) mod clip;
mod controls;
mod clock;
pub mod data;
mod edit;
pub(crate) mod gfx;
mod github;
mod glass;
mod icons;
pub mod media;
mod motion;
mod notefmt;
mod notes;
mod photos;
mod resize;
mod sidebar;
mod screentime;
mod sources;
mod stocks;
mod system;
mod weather;
pub(crate) mod win;

pub(crate) use edit::widget_edit_frame;
pub(crate) use weather::clock_text;
pub use data::Got;
pub use sidebar::T_SIDEBAR;

use crate::beat::Gone;
use crate::appearance::{ink, readable};
use crate::flex::Pressed;
use crate::moving::Moved;
use crate::app::{accent_on, ease_out, widget_default_radius, App, Drag, Hit};
use deskboxes_core::model::Surface;
use deskboxes_core::pages as pg;
use deskboxes_core::*;
use deskboxes_i18n::Lang;
use deskboxes_render::{self as r, rgba, Color, Dc};
use gfx::{mix, rf};
use serde_json::{json, Value};
use std::cell::RefCell;
use std::collections::HashMap;
use std::time::Instant;
use windows::Win32::Graphics::Direct2D::ID2D1CommandList;

pub const T_WIDGET: usize = 62;
pub const T_WIDGET_VISIBILITY: usize = 77;

pub const KINDS: [&str; 15] = ["bluetooth", "clock", "calendar", "weather", "photos", "stocks", "notes", "todo", "system", "media", "ai", "controls", "clipboard", "screentime", "github"];

/// How long pointing at a widget takes to show its button.
const HOVER_S: f32 = crate::pace::QUICK;
/// The gap kept between widgets, and from the screen's edges, when one snaps to them.
const GAP: f32 = 16.0;

/// What a widget sits on.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Bg {
    /// Shared widget glass, optionally linked to boxes.
    Boxes,
    /// Glass of its own color, transparency and blur.
    Glass,
    /// Nothing: drawn on the wallpaper with a soft shadow.
    None,
}

/// What fills a widget that has a background.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Ground {
    /// Glass of the user's own: `tint` over what is behind it, as `opacity` and `blur` say.
    Glass,
    /// Mica, Acrylic or Glass. (`tint` is about the color it has here, `opacity` 1.)
    Made(r::Material),
    /// In a sidebar that is Mica or Acrylic: a card on it, as Windows does not put one material on
    /// another.
    Card,
}

impl Ground {
    /// Glass, if it is that.
    pub fn liquid(&self) -> Option<r::Material> {
        match self {
            Ground::Made(m) if m.kind == r::Kind::Liquid => Some(*m),
            _ => None,
        }
    }
}

/// A widget's colors on what it sits on.
#[derive(Clone, Debug)]
pub struct Look {
    pub bg: Bg,
    pub ground: Ground,
    pub tint: Color,
    /// Inherited cards sit on the panel, not on a fresh copy of the wallpaper.
    pub panel: Option<Color>,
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
    /// The icon beside its name (None: as its text).
    pub icon: Option<Color>,
    /// How much of a soft shadow its letters have (light ones on bright Glass).
    pub shade: f32,
    /// The corners of a tile in it: beside the widget's own, as its album cover's (`tile_radius`).
    pub tile: f32,
    /// Its parts look like glass ones (`is_glass`), not like WinUI's.
    pub glass: bool,
    /// Nothing on it has a color (`Tone::Clear`).
    pub mono: bool,
    /// It is on the plain ground of that style in color.
    pub plain: bool,
}

impl Look {
    /// What its glass is filled with, over what `glass_backdrop` drew (nothing where that is all).
    pub fn fill(&self) -> Color {
        Color { a: if self.ground == Ground::Glass { self.opacity.clamp(0.0, 1.0) } else { 0.0 }, ..self.tint }
    }

    /// As good as white (light glass with Windows' transparency effects off): a lighter shade does not show on it.
    pub fn white(&self) -> bool {
        self.light && gfx::lum(self.tint) > 0.93
    }

    /// The corners of tile `at`.
    pub fn tile_rad(&self, at: Rect) -> f32 {
        self.tile.min(at.h.min(at.w) * 0.5)
    }

    /// The corners of something in a tile, `room` from its edge.
    pub fn in_tile(&self, room: f32) -> f32 {
        // (Not less than Windows' 4, where the tile has that.)
        (self.tile - room).max(self.tile * 0.5).max(self.tile.min(4.0))
    }

    /// The corners of a button or a row: round with its height on glass, else as round as a tile as far as that
    /// suits something so low.
    pub fn button_rad(&self, at: Rect) -> f32 {
        if self.glass { at.h.min(at.w) * 0.5 } else { self.tile.min(at.h.min(at.w) * 0.36) }
    }
}

/// WinUI's colors for its controls outside of a widget (the search): `fg` its text there; `own`:
/// that is no color of Windows', so the paler shades are made of it.
pub(crate) fn controls_look(light: bool, bg: Color, fg: Color, accent: Color, on_accent: Color, own: bool) -> Look {
    let [a, b, c] = if own { [fg, Color { a: 0.77 * fg.a, ..fg }, Color { a: 0.55 * fg.a, ..fg }] } else { win::text_colors(light) };
    Look { bg: Bg::Glass, ground: Ground::Card, tint: bg, panel: None, opacity: 1.0, blur: 0.0, light, fg: a, fg2: b, fg3: c, line: gfx::alpha(a, 0.14), accent, on_accent, up: accent, down: accent, red: accent, icon: None, shade: 0.0, tile: 4.0, glass: false, mono: false, plain: false }
}

/// A color scheme's text, lines and accent on a look (the widget sidebar's scheme).
pub(super) fn scheme_text(lk: &mut Look, c: &menulook::WindowColors, bg: Color) {
    lk.light = !c.dark;
    if let Some(t) = gfx::hex(&c.text) {
        lk.fg = readable(t, bg, 5.0);
        lk.fg2 = readable(gfx::hex(&c.subtext).unwrap_or(gfx::alpha(t, 0.74)), bg, 4.5);
        lk.fg3 = readable(gfx::hex(&c.disabled).unwrap_or(gfx::alpha(t, 0.5)), bg, 4.0);
        lk.line = gfx::alpha(t, 0.14);
    }
    if let Some(a) = gfx::hex(&c.accent) {
        lk.accent = readable(a, bg, 3.5);
        lk.on_accent = ink(lk.accent);
    }
    // Calendar and price changes must follow the card, even when Windows is in the other mode.
    let (up, down) = status_colors(lk.light);
    lk.up = readable(up, bg, 4.5);
    lk.down = readable(down, bg, 4.5);
    lk.red = lk.down;
}

fn status_colors(light: bool) -> (Color, Color) {
    if light {
        (rgba(0x0F, 0x7B, 0x0F, 1.0), rgba(0xC4, 0x2B, 0x1C, 1.0))
    } else {
        (rgba(0x6C, 0xCB, 0x5F, 1.0), rgba(0xFF, 0x99, 0xA4, 1.0))
    }
}

/// A part of a widget the pointer can press.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Part {
    Prev,
    Next,
    Today,
    Day(i64),
    Row(usize),
    /// A to-do task's check box.
    Check(usize),
    /// The cross that deletes a to-do task.
    Del(usize),
    /// Now playing's play/pause.
    Play,
    /// Now playing's timeline.
    Timeline,
    /// The empty widget's "choose a place / folder".
    Setup,
    /// A note's title, and its header's buttons.
    Title,
    Tool(u8),
    /// The calendar's month or year picked in its month / year view.
    Pick(i32),
    Slider(controls::Slider),
    Clip(u64, bool),
    Drive(u64),
    /// A Bluetooth device to connect or disconnect.
    Device(u64),
    /// A sound output to choose.
    Output(u64),
    Notify(u64),
}

/// A press on a widget, a drag once it moves.
struct Press {
    id: u32,
    grab: Pt,
    start: Pt,
    rect: Rect,
    part: Option<Part>,
    /// Where that is.
    on: Rect,
    /// The timeline pointer while previewing a seek.
    scrub_x: Option<f32>,
    /// A switch that is dragged, not clicked.
    slid: bool,
    moving: Option<Instant>,
    /// Held by an edge: resizing (`resize.rs`).
    resize: Option<resize::Resize>,
    /// A to-do list's task dragged to another place in the list (`notes.rs`).
    task: Option<notes::TaskDrag>,
}

/// Whether `part` of `w` is a switch, which can be dragged.
fn is_switch(w: &Widget, part: Option<Part>) -> bool {
    w.kind == "bluetooth" && part == Some(Part::Tool(0))
}

/// Whether `part`, at `on`, is a button: not something the widget is held by when it is dragged. (The two sides of a
/// photo turn the page, and are nearly all there is of it.)
fn is_button(part: Part, on: Rect) -> bool {
    let what = matches!(part, Part::Tool(_) | Part::Setup | Part::Drive(_) | Part::Prev | Part::Next | Part::Today | Part::Play | Part::Check(_) | Part::Del(_) | Part::Clip(_, true));
    what && on.h <= 48.0 && on.w <= 240.0
}

#[derive(Default)]
pub struct Fetched<T> {
    pub got: Option<T>,
    pub err: Option<String>,
    pub asked: Option<Instant>,
    pub busy: bool,
    pub gen: u64,
    /// When `got` was got, milliseconds since 1970.
    pub at: u64,
}

impl<T> Fetched<T> {
    /// When what it still has is from, once it could not be fetched again.
    fn old(&self) -> Option<u64> {
        (self.got.is_some() && self.err.is_some()).then_some(self.at)
    }
}

/// A photo frame's pictures.
#[derive(Default)]
pub struct Photos {
    /// What was listed (folder and subfolders): another means listing again.
    pub key: String,
    pub gen: u64,
    pub files: Vec<std::path::PathBuf>,
    pub listed: bool,
    /// Consecutive empty/unavailable lists; only those get a bounded, backed-off rescan.
    empty_lists: u8,
    pub pos: usize,
    pub cur: Option<(std::path::PathBuf, r::Bitmap)>,
    /// The picture shown has no see-through parts (it hides the one before as it fades in).
    pub opaque: bool,
    pub prev: Option<r::Bitmap>,
    pub shown_at: Option<Instant>,
    pub loading: bool,
    /// When the next one is due (none was read yet: unset).
    pub next_at: Option<Instant>,
    /// How many in a row could not be read.
    pub failed: usize,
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
    /// How far the one before had drifted when it gave way (an arrow can turn it early): it
    /// drifts on from there (Ken Burns).
    pub prev_k: f32,
}

struct WidgetAnim {
    start: Instant,
    seconds: f32,
}

impl WidgetAnim {
    fn running(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.start).as_secs_f32() < self.seconds
    }
}

type Anims = HashMap<(u32, &'static str), WidgetAnim>;

#[derive(Default)]
pub struct WidState {
    text: RefCell<gfx::TextCache>,
    shadows: RefCell<HashMap<(usize, u32), (String, ID2D1CommandList)>>,
    shapes: RefCell<Option<gfx::Shapes>>,
    press: Option<Press>,
    /// A widget gliding to a new size: which, the rect it was drawn at, since.
    glide: Option<(u32, Rect, Instant)>,
    hover: motion::Hover,
    /// Widgets to draw again by themselves (`widget_timer`), and the second (of the local time)
    /// the time was looked at last.
    pub damage: std::collections::BTreeSet<u32>,
    drawn_at: i64,
    /// Widgets that could not be drawn (and how that failed), said once each.
    failed: RefCell<std::collections::HashSet<(u32, i32)>>,
    /// Widgets whose movement waits, nobody seeing it (the screen's number, theirs): as
    /// `widget_due_all` found it last.
    unseen: std::collections::HashSet<(usize, u32)>,
    /// Widgets that always move and can be seen, drawn in every frame: keyed by screen, as a sidebar may
    /// show on several.
    live_frames: std::collections::HashSet<(usize, u32)>,
    weather_clouds: RefCell<[Option<r::Bitmap>; 12]>,
    weather_exposure: RefCell<HashMap<u32, (u64, r::Bitmap)>>,
    weather_snow: RefCell<weather::SnowCache>,
    weather_moon: RefCell<Option<r::Bitmap>>,
    /// Forecast symbols (Windows 11's weather emoji), by kind and size in pixels.
    weather_icons: RefCell<HashMap<(u8, u32), r::Bitmap>>,
    weather_art: std::cell::OnceCell<Option<std::rc::Rc<weather::art::Art>>>,
    weather_played: RefCell<HashMap<u32, weather::art::Played>>,
    weather_drops: RefCell<[Option<r::Bitmap>; 3]>,
    weather_rivulets: RefCell<[Option<r::Bitmap>; 4]>,
    weather_wet_panes: RefCell<[[Option<r::Bitmap>; 3]; 2]>,
    weather_rain_layers: RefCell<[[[Option<r::Bitmap>; 3]; 4]; 2]>,
    weather_letters: RefCell<weather::GlassLetters>,
    /// Broad edits and settings changes. Data replies retire only the affected shadows.
    pub gen: u64,
    fetch_gen: u64,
    pub weather: HashMap<String, Fetched<data::Weather>>,
    pub quotes: HashMap<String, Fetched<Vec<data::Quote>>>,
    pub photos: HashMap<(usize, u32), Photos>,
    /// A calendar's month shown and day picked.
    pub cal: HashMap<u32, ((i32, u32), Option<i64>)>,
    /// A calendar showing months (1: of a year) or years (2: from a year) to jump to.
    pub cal_pick: HashMap<u32, (u8, i32)>,
    /// The first row (week, or four months or years) a calendar shows, where that is not its month's
    /// (year's, decade's) first.
    pub cal_row: HashMap<u32, i64>,
    /// A calendar moving from what it showed.
    cal_anim: HashMap<u32, calendar::CalAnim>,
    /// The place search Settings asked for last (widget id, words) and what it found.
    places: (u32, String, Vec<data::Place>),
    /// The widget a folder is being chosen for.
    pub pick: Option<u32>,
    /// Settings opens on this widget (and its "add an event" on this day, or the data sources).
    focus: Option<u32>,
    focus_sources: bool,
    event_date: Option<String>,
    photo_gen: u64,
    /// Texts that did not fit, whole, and where they are in their widget; and the widget being drawn now.
    cut: RefCell<HashMap<u32, Vec<(Rect, String)>>>,
    cut_in: std::cell::Cell<Option<(u32, windows_numerics::Matrix3x2)>>,
    /// `Look::shade` of the widget being drawn, below zero where its letters are dark.
    shade: std::cell::Cell<f32>,
    /// Widgets fading out, as they were, since when.
    pub(crate) gone: Vec<(Widget, Instant)>,
    /// Where the tasks of a list were (by their text) before some came or went.
    tasks_was: HashMap<u32, Vec<String>>,
    /// The tooltip of what the pointer is on.
    pub(crate) tip: Option<String>,
    /// What that is about, where it is.
    pub(crate) tip_of: Option<Rect>,
    /// Short animations: when each began and how long it lasts, by widget and what moves.
    anims: RefCell<Anims>,
    /// A price that just changed: when, and whether up (by symbol).
    pub flash: HashMap<String, (Instant, bool)>,
    /// What a digital clock showed and shows now, and since when (its digits roll).
    pub shown: RefCell<HashMap<u32, (String, String, Instant)>>,
    /// The text box open over a note or a task.
    pub edit: Option<edit::WEdit>,
    edit_exit: Option<edit::EditExit>,
    /// How far a widget's list or text is scrolled (`scroll_widget`), and whether one moved in
    /// the last frame.
    scroll: HashMap<u32, crate::glide::Glide>,
    scroll_moved: bool,
    /// Transient note/task feedback.
    feedback: HashMap<u32, notes::Feedback>,
    /// The task whose cross was pressed or menu opened: its widget, place and text.
    todo_aim: Option<(u32, usize, String)>,
    /// The next reminder's minute (by the user's clock), as of `gen` and the minute looked at.
    remind_next: Option<(u64, i64, i64)>,
    /// The words of a song laid out, by widget.
    lyric_sheets: RefCell<HashMap<u32, media::lyrics::KeptSheet>>,
    /// Each note laid out.
    note_lays: RefCell<HashMap<u32, (String, std::rc::Rc<notes::NoteLay>)>>,
    pub sys: system::Sys,
    pub media: media::MediaState,
    ai: ai::State,
    /// Antigravity's logo, by its width in pixels.
    /// By size, and for clear glass whether that is light.
    ai_logos: RefCell<HashMap<(u32, Option<bool>), r::Bitmap>>,
    clip: clip::State,
    controls: controls::State,
    screentime: screentime::State,
    github: github::State,
    bluetooth: bluetooth::State,
    /// The sidebar rolled out or back, scrolled, its handle pointed at.
    pub side: sidebar::SideState,
    /// The wheel's part of a notch left over (a touchpad turns it bit by bit), on which widget.
    wheel: (u32, i32),
}

/// A data reply changes either a shared service, one location or one photo frame.
enum WidgetUpdate {
    Kind(&'static str),
    Forecast(String),
    Photo(u32),
}

/// Include every stored widget so hidden drawings can be retired. Only the
/// pages currently displayed on a monitor need an immediate repaint.
fn visit_widget_pages(layout: &MonitorLayout, multi: bool, mut visit: impl FnMut(&Widget, bool)) {
    use deskboxes_core::screens::{screen_of, shown_on};
    for w in &layout.widgets { visit(w, true); }
    for w in &layout.sidebar.widgets { visit(w, layout.sidebar.on); }
    for (&page, parked) in &layout.parked {
        if parked.widgets.is_empty() { continue; }
        let visible = multi && shown_on(layout, screen_of(layout, page)) == Some(page);
        for w in &parked.widgets { visit(w, visible); }
    }
}

fn minute_dependent(w: &Widget) -> bool {
    match w.kind.as_str() {
        "clock" | "calendar" | "weather" | "stocks" | "ai" | "clipboard" => true,
        "notes" => on(w, "stamp", false),
        _ => false,
    }
}

#[cfg(test)]
mod damage_tests {
    use super::*;

    #[test]
    fn stock_mica_inherits_resets_and_keeps_saved_manual_strengths() {
        let mut settings = Settings::default();
        settings.default_style.set_surface(Surface::Mica);
        settings.widget_match_boxes = true;
        let mut w = new_widget("calendar");
        let desktop = |surface, clear| crate::liquid::made_of(surface, false, None, clear).unwrap();
        let inherited = |s: &Settings, w: &Widget| desktop(surface_of(w, s), s.widget_style().clear);
        assert!(inherited(&settings, &w).system_mica);

        settings.default_style.clear = Surface::Mica.chosen_clear(Some(0.5));
        assert_eq!(settings.default_style.clear, Some(0.5));
        assert!(!inherited(&settings, &w).system_mica);
        let style: deskboxes_core::model::BoxStyle = serde_json::from_value(serde_json::to_value(&settings.default_style).unwrap()).unwrap();
        assert_eq!(desktop(style.surface(), style.clear), inherited(&settings, &w));
        settings.default_style.clear = Surface::Mica.chosen_clear(None);
        assert!(inherited(&settings, &w).system_mica);
        assert!(serde_json::to_value(&settings.default_style).unwrap().get("clear").is_none());

        w.opts.insert("bg".into(), "glass".into());
        w.opts.insert("material".into(), "mica".into());
        w.opts.insert("clear".into(), "0.5".into());
        assert!(!desktop(surface_of(&w, &settings), own_clear(&w)).system_mica);
        w.opts.remove("clear");
        assert!(desktop(surface_of(&w, &settings), own_clear(&w)).system_mica);
        let search = &mut settings.search;
        search.set_look("clear", &serde_json::json!(0.5));
        assert!(!desktop(search.surface(), search.look("clear").parse().ok()).system_mica);
        search.set_look("clear", &serde_json::Value::Null);
        assert!(desktop(search.surface(), search.look("clear").parse().ok()).system_mica);
        assert_eq!(Surface::Acrylic.chosen_clear(Some(0.65)), None);
        assert_eq!(Surface::Liquid.chosen_clear(Some(0.5)), None);
    }

    /// Everything new has the background the others have; a clock from before stays on the wallpaper.
    #[test]
    fn a_new_widget_has_a_background_and_an_old_clock_keeps_none() {
        for kind in ["clock", "calendar", "notes", "media", "system"] {
            assert!(bg_of(&new_widget(kind)) == Bg::Boxes, "{kind}");
        }
        assert!(bg_of(&Widget { kind: "clock".into(), ..Default::default() }) == Bg::None);
    }

    #[test]
    fn glass_ignores_saved_materials_without_changing_other_styles() {
        let mut settings = Settings::default();
        let mut w = new_widget("calendar");
        w.opts.insert("theme".into(), "glass".into());
        assert_eq!(surface_of(&w, &settings), Surface::Liquid);
        w.opts.insert("bg".into(), "glass".into());
        w.opts.insert("material".into(), "acrylic".into());
        assert_eq!(surface_of(&w, &settings), Surface::Liquid);
        w.opts.insert("theme".into(), "windows".into());
        assert_eq!(surface_of(&w, &settings), Surface::Acrylic);
        w.opts.remove("bg");
        settings.default_style.set_surface(Surface::Liquid);
        assert_eq!(surface_of(&w, &settings), Surface::Liquid);
        settings.widget_theme = "glass".into();
        assert_eq!(surface_of(&w, &settings), Surface::Mica);
        w.opts.remove("theme");
        w.opts.insert("bg".into(), "glass".into());
        assert_eq!(surface_of(&w, &settings), Surface::Liquid);
    }

    #[test]
    fn parked_widgets_only_repaint_on_their_visible_monitor() {
        let widget = |id| Widget { id, kind: "screentime".into(), ..Default::default() };
        let mut l = MonitorLayout { page: 1, widgets: vec![widget(1)], ..Default::default() };
        for (id, screen) in [(1, "left"), (2, "left"), (3, "right"), (4, "right")] {
            l.pages.push(PageMeta { id, screen: screen.into(), ..Default::default() });
            if id != 1 {
                l.parked.insert(id, PageContent { widgets: vec![widget(id)], ..Default::default() }.into());
            }
        }
        l.shown.insert("right".into(), 4);
        l.sidebar.widgets.push(widget(5));
        let mut seen = Vec::new();
        visit_widget_pages(&l, true, |w, visible| seen.push((w.id, visible)));
        seen.sort();
        assert_eq!(seen, [(1, true), (2, false), (3, false), (4, true), (5, false)]);
    }

    #[test]
    fn a_saved_size_of_another_version_is_put_right() {
        let tall = Widget { id: 1, kind: "media".into(), size: "m".into(), rect: Rect::new(10.0, 20.0, 344.0, 224.0), ..Default::default() };
        let mut l = MonitorLayout { widgets: vec![tall.clone()], ..Default::default() };
        l.parked.insert(2, PageContent { widgets: vec![tall], ..Default::default() }.into());
        fit_sizes(&mut l);
        for w in l.widgets.iter().chain(&l.parked[&2].widgets) {
            assert_eq!((w.rect.x, w.rect.y, w.rect.w, w.rect.h), (10.0, 20.0, 344.0, 164.0));
        }
    }

    /// Small, medium and large are the same whatever is turned on. (A clock's other face is
    /// another shape: a round one.)
    #[test]
    fn no_option_changes_a_size() {
        let options = ["lyrics", "lyricswords", "art", "progress", "timestamps", "artist", "appname", "seconds", "date", "weeks", "red", "cpu", "gpu", "mem", "net", "disk", "count", "hidedone", "stamp", "numbers", "sky", "effects", "caption"];
        for kind in KINDS {
            for size in ["s", "m", "l"] {
                let plain = Widget { kind: kind.into(), size: size.into(), ..Default::default() };
                for (o, v) in options.iter().flat_map(|o| [(*o, "1"), (*o, "0")]).chain([("detail", "details"), ("detail", "daily"), ("notestyle", "sticky"), ("frame", "print"), ("controls", "none"), ("bg", "none"), ("bg", "glass")]) {
                    let mut w = plain.clone();
                    w.opts.insert(o.into(), v.into());
                    assert_eq!(dims(&w), dims(&plain), "{kind} {size} {o}={v}");
                }
            }
        }
    }

    #[test]
    fn only_timed_widgets_follow_the_minute() {
        let mut w = Widget { kind: "clock".into(), ..Default::default() };
        assert!(minute_dependent(&w));
        for kind in ["screentime", "photos", "notes"] {
            w.kind = kind.into();
            assert!(!minute_dependent(&w));
        }
        w.opts.insert("stamp".into(), "1".into());
        assert!(minute_dependent(&w));
    }

    #[test]
    fn stale_and_repeated_service_replies_need_no_frame() {
        let mut state = screentime::State::default();
        assert!(!state.got(1, Default::default()));
        assert!(state.got(0, Default::default()));
        assert!(!state.got(0, Default::default()));
        let mut clip = clip::State::default();
        assert!(!clip.got(0, Default::default()));
    }
}

/// Text `key` of the widgets' (and quick paste's, the preview's).
pub(crate) fn label(l: Lang, key: &str) -> &'static str {
    deskboxes_i18n::widget_text(l, key)
}

/// How long a price flashes after it changes.
pub const FLASH_S: f32 = 0.6;

pub fn default_size(kind: &str) -> &'static str {
    match kind {
        "calendar" | "todo" => "l",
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

/// Its size in DIPs: tiles of 164 with 16 between, a small one, two across, two by two. The same for every
/// kind, whatever is in it (Quick controls, AI usage and others were higher or wider). Only a round clock is no
/// tile.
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
    match s {
        "s" => (164.0, 164.0),
        "l" => (344.0, 344.0),
        _ => (344.0, 164.0),
    }
}

/// One that was just added. Lyrics are on for Now playing (the large one shows them). Not a default of
/// the option: widgets from before send no song's name to a lyrics library until that is turned on.
/// Nor is a clock's background: one from before stays on the wallpaper as it is. Nor the graphics card
/// in a System monitor: one from before keeps the readings it was set up with.
pub(super) fn new_widget(kind: &str) -> Widget {
    let mut w = Widget { kind: kind.into(), ..Default::default() };
    if kind == "media" {
        w.opts.insert("lyrics".into(), "1".into());
    }
    if kind == "clock" {
        w.opts.insert("bg".into(), "boxes".into());
    }
    if kind == "system" {
        w.opts.insert("gpu".into(), "1".into());
    }
    w
}

/// Every widget of a saved layout at its kind's and size's own dimensions (kept by a version that
/// had others, icons would stay clear of room that is free).
pub fn fit_sizes(l: &mut MonitorLayout) {
    let off = |w: &Widget| dims(w) != (w.rect.w, w.rect.h);
    let fit = |w: &mut Widget| (w.rect.w, w.rect.h) = dims(w);
    l.widgets.iter_mut().chain(&mut l.sidebar.widgets).for_each(fit);
    for page in l.parked.values_mut().filter(|p| p.widgets.iter().any(off)) {
        std::sync::Arc::make_mut(page).widgets.iter_mut().for_each(fit);
    }
}

pub fn bg_of(w: &Widget) -> Bg {
    match w.opt("bg") {
        "boxes" => Bg::Boxes,
        "glass" => Bg::Glass,
        "none" => Bg::None,
        // (A clock floats on the wallpaper; the others share the widget defaults.)
        _ if w.kind == "clock" => Bg::None,
        _ => Bg::Boxes,
    }
}

/// Its corners: its own, else the widget defaults.
pub fn widget_radius(w: &Widget) -> f32 {
    w.opt("radius").parse::<f32>().map(|r| r.clamp(0.0, 40.0)).unwrap_or_else(|_| widget_default_radius())
}

/// How a widget of the style Glass looks: without color on the glass itself, or in color on a plain dark or light ground.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Tone {
    Clear,
    Dark,
    Light,
    /// Dark or light, as Windows is.
    Auto,
}

impl Tone {
    pub fn named(s: &str) -> Tone {
        match s {
            "dark" => Tone::Dark,
            "light" => Tone::Light,
            "auto" => Tone::Auto,
            _ => Tone::Clear,
        }
    }
}

/// The look of `w`: its own, else that of all widgets.
pub(crate) fn tone_of(w: &Widget) -> Tone {
    match w.opt("tone") {
        "" => crate::app::widgets_tone(),
        s => Tone::named(s),
    }
}

/// Whether `w` has the style "Glass": its own choice, else that of all widgets.
pub(crate) fn is_glass(w: &Widget) -> bool {
    glass_style(w, crate::app::widgets_glass())
}

fn glass_style(w: &Widget, default: bool) -> bool {
    match w.opt("theme") {
        "glass" => true,
        "windows" => false,
        _ => default,
    }
}

/// The corners of the tiles in it. Two round corners, one in the other, run side by side where the inner radius is
/// the outer one less the room between them. (And not less than half: Windows has 4 in 8.)
pub fn tile_radius(w: &Widget) -> f32 {
    let r = widget_radius(w);
    (r - win::TILE).max(r * 0.5)
}

/// How far the widgets laid out from their edges (a heading 12 DIPs in, rows under it) move in
/// from a round corner: nothing at Windows' 8, more as the corners grow (14 at the most).
pub(super) fn corner_inset(w: &Widget) -> f32 {
    // (Laid out as Windows' widgets are, with their margins: only the roundest corners reach in.)
    if !matches!(w.kind.as_str(), "ai" | "bluetooth" | "controls" | "clipboard" | "screentime" | "github" | "stocks" | "system") {
        return 0.0;
    }
    ((widget_radius(w) - 32.0) * 0.4).max(0.0)
}

/// Where such a widget lays itself out in `at` (its whole rect).
pub(super) fn inner(w: &Widget, at: Rect) -> Rect {
    let e = corner_inset(w);
    Rect::new(at.x + e, at.y + e, at.w - 2.0 * e, at.h - 2.0 * e)
}

/// Its size to lay out in (`dims` less the corners' room).
pub(super) fn inner_dims(w: &Widget) -> (f32, f32) {
    let ((dw, dh), e) = (dims(w), corner_inset(w));
    (dw - 2.0 * e, dh - 2.0 * e)
}

/// Drawing and Settings use the same material, even for widgets saved with a different one.
fn surface_of(w: &Widget, settings: &Settings) -> Surface {
    if glass_style(w, settings.widget_theme == "glass") {
        return Surface::Liquid;
    }
    if bg_of(w) != Bg::Glass {
        // A widget set to Default can opt out of the shared Glass style.
        return if settings.widget_theme == "glass" { Surface::Mica } else { settings.widget_surface() };
    }
    // Older layouts stored only the opacity and blur.
    let num = |k: &str, or: f32| w.opt(k).parse().unwrap_or(or);
    Surface::named(w.opt("material")).unwrap_or_else(|| Surface::of_glass(num("opacity", 0.6), num("blur", 60.0)))
}

/// How much `w`'s own Mica or Acrylic lets through, if that was chosen.
fn own_clear(w: &Widget) -> Option<f32> {
    w.opt("clear").parse().ok().filter(|c: &f32| c.is_finite())
}

/// WinUI's `CardBackgroundFillColorDefault` and `CardStrokeColorDefault`.
pub(super) fn card(light: bool) -> (Color, Color) {
    if light { (rgba(255, 255, 255, 0.7), rgba(0, 0, 0, 0.06)) } else { (rgba(255, 255, 255, 0.05), rgba(0, 0, 0, 0.1)) }
}

/// How long a new (or resized) widget takes to come in.
const APPEAR_S: f32 = crate::pace::LARGE;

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

/// A box style's tint as Settings' color boxes name it ("" for the theme's).
fn hex_of(st: &BoxStyle) -> String {
    st.color.map(|c| format!("#{:02X}{:02X}{:02X}", c.r, c.g, c.b)).unwrap_or_default()
}

pub(crate) fn on(w: &Widget, k: &str, default: bool) -> bool {
    match w.opt(k) {
        "1" | "true" => true,
        "0" | "false" => false,
        _ => default,
    }
}

impl App {
    pub(crate) fn shapes(&self) -> r::R<std::cell::Ref<'_, gfx::Shapes>> {
        if self.wid.shapes.borrow().is_none() {
            let made = gfx::Shapes::new(&self.gpu.factory)?;
            *self.wid.shapes.borrow_mut() = Some(made);
        }
        Ok(std::cell::Ref::map(self.wid.shapes.borrow(), |s| s.as_ref().unwrap()))
    }

    /// Widget `id`: on the page shown, or in the sidebar.
    pub fn widget_by_id(&self, id: u32) -> Option<&Widget> {
        self.layout.widgets.iter().chain(self.layout.sidebar.widgets.iter()).find(|w| w.id == id)
    }

    /// The widgets on this screen now: the page's, then the sidebar's (when it is here).
    pub fn shown_widgets(&self) -> impl Iterator<Item = &Widget> + '_ {
        let side: &[Widget] = if self.sidebar_here() { &self.layout.sidebar.widgets } else { &[] };
        self.layout.widgets.iter().chain(side.iter())
    }

    /// The shown widgets there is something to see of: not under a rolled-up sidebar, with the
    /// desktop's icons hidden, or (the page's) while the boxes are above the windows. The others
    /// keep their time and data, and ask for no frames.
    pub fn drawn_widgets(&self) -> impl Iterator<Item = &Widget> + '_ {
        let desktop = !self.is_above();
        let side_out = self.side_out() > 0.0;
        self.shown_widgets().filter(move |w| {
            self.settings.show_icons && if self.in_sidebar(w.id) { side_out } else { desktop && self.widget_tuck_alpha(w) > 0.002 }
        })
    }

    /// Where widget `w` is drawn: where it is (in the sidebar: as far out as that is), or where
    /// it is being dragged.
    pub fn widget_rect(&self, w: &Widget) -> Rect {
        if let Some(p) = self.wid.press.as_ref().filter(|p| p.id == w.id && p.moving.is_some()) {
            let o = self.moving.offset(Moved::Widget(w.id));
            return p.rect.offset(o.x, o.y);
        }
        let (dw, dh) = dims(w);
        if self.in_sidebar(w.id) {
            // (Making way for one carried over it: where it goes then. Gliding there.)
            let carried = self.wid.press.as_ref().is_some_and(|p| p.moving.is_some());
            let made_way = self.wid.side.preview.as_ref().filter(|_| carried).and_then(|v| v.iter().find(|(id, _)| *id == w.id)).map(|(_, r)| *r);
            let to = made_way.unwrap_or(Rect::new(w.rect.x, w.rect.y, dw, dh));
            return self.side_pos(w.id, to).offset(self.side_dx(), self.side_scroll_off());
        }
        self.widget_glide(w, Rect::new(w.rect.x, w.rect.y, dw, dh)).0
    }

    pub fn look(&self, w: &Widget) -> Look {
        // (A sticky note is its paper, whatever its background.)
        let paper = notes::paper(w);
        let bg = if paper.is_some() { Bg::Glass } else { bg_of(w) };
        let auto = if self.light { rgba(0xF3, 0xF3, 0xF3, 1.0) } else { rgba(0x20, 0x20, 0x20, 1.0) };
        let (tint, own, opacity, blur) = if let Some(p) = paper { (p, true, 1.0, 0.0) } else { match bg {
            Bg::Boxes => {
                let st = self.settings.widget_style();
                (st.color.map(|c| rgba(c.r, c.g, c.b, 1.0)).unwrap_or(auto), st.color.is_some(), st.opacity, st.blur)
            }
            Bg::Glass => {
                let c = gfx::hex(w.opt("color"));
                (c.unwrap_or(auto), c.is_some(), w.opt("opacity").parse().unwrap_or(0.6f32).clamp(0.0, 1.0), w.opt("blur").parse().unwrap_or(60.0f32).clamp(0.0, 200.0))
            }
            Bg::None => (auto, false, 0.0, 0.0),
        } };
        // (As Microsoft's it is a widget as any other. On glass it has neither look.)
        let real = w.kind == "weather" && !is_glass(w) && self.weather_real(w);
        let weather = real && bg != Bg::None && self.weather_of(w).0.is_some();
        // (Without a place there is no sky yet: glass, as every other empty widget.)
        let sky = real && bg != Bg::None && weather::colors(w) && weather::key_of(w).is_some();
        // (Nor a cover: made as the others are, until one is there.)
        let covered = self.wid.media.covered();
        let album = w.kind == "media" && bg != Bg::None && covered && media::art_backdrop(w);
        let (tint, own) = if sky { (self.weather_pane(w), false) } else if album { (auto, false) } else { (tint, own) };
        let colored = own;
        let floating = w.kind != "sidebar" && bg == Bg::None && self.in_sidebar(w.id);
        // (A sky and an album's colors are painted over glass as it was.)
        let ground = if paper.is_some() || sky || album || self.weather_card_colors(w) { Ground::Glass } else { self.widget_ground(w) };
        let at = || Pt { x: w.rect.x + w.rect.w * 0.5, y: w.rect.y + w.rect.h * 0.5 };
        let (tint, own, opacity) = match ground {
            Ground::Glass => (tint, own, opacity),
            Ground::Made(m) => (self.material_color(m, at()), true, 1.0),
            Ground::Card => {
                let side = self.side_look();
                let (fill, _) = card(side.light);
                (Color { a: 1.0, ..mix(side.tint, fill, fill.a) }, true, 1.0)
            }
        };
        // The style Glass in color is on a plain ground, unless it has a color of its own.
        let tone = (is_glass(w) && bg != Bg::None && paper.is_none() && !album).then(|| tone_of(w));
        let (tint, own, opacity, ground) = match tone {
            Some(Tone::Clear) | None => (tint, own, opacity, ground),
            // (The rings of System monitor are on glass in every look.)
            Some(t) if !colored && w.kind != "system" => (glass::ground(t == Tone::Light || (t == Tone::Auto && self.light)), true, 1.0, Ground::Glass),
            _ => (tint, own, opacity, ground),
        };
        // (A cover's colors in the dark or light look: nothing of the wallpaper in them.)
        let opacity = if album && is_glass(w) && tone_of(w) != Tone::Clear { 1.0 } else { opacity };
        let plain = matches!(tone, Some(t) if t != Tone::Clear) && !colored && w.kind != "system";
        let white = rgba(255, 255, 255, 1.0);
        let black = rgba(0, 0, 0, 1.0);
        // What its texts are on, with a veil of `tone` under the glass.
        // A color of its own in the sidebar lies over that, not over the wallpaper.
        let under_it = (bg == Bg::Glass && colored && ground == Ground::Glass && self.on_side(w)).then(|| self.side_look().tint);
        let surface = |tone: Color| if ground != Ground::Glass { tint } else if let Some(side) = under_it { mix(side, tint, opacity) } else {
            // (Always the wallpaper there: a guess at the worst one jumped as the transparency was changed.)
            mix(mix(self.wall_color_at(at()), tone, 0.1 + 0.2 * opacity), tint, opacity)
        };
        let light = if floating {
            self.side_look().light
        } else if album && is_glass(w) && tone_of(w) != Tone::Clear {
            let t = tone_of(w);
            t == Tone::Light || (t == Tone::Auto && self.light)
        } else if sky || bg == Bg::None {
            false
        } else if album {
            opacity >= 0.35 && self.light
        } else if opacity < 0.35 {
            // (Glass this clear is as bright as what is behind it, whatever the theme.)
            ink(surface(black)).r == 0.0
        } else if let Some(m) = ground.liquid() {
            crate::liquid::dark_letters(&m, tint)
        } else if own {
            gfx::lum(tint) > 0.6
        } else {
            self.light
        };
        let (ar, ag, ab) = accent_on(light);
        let acc = rgba(ar, ag, ab, 1.0);
        let on_accent = if gfx::lum(acc) > if light { 0.6 } else { 0.4 } { black } else { white };
        let (up, down) = status_colors(light);
        let shade = ground.liquid().map_or(0.0, |m| crate::liquid::letter_shade(&m, tint, light));
        let (tile, glass) = (tile_radius(w), is_glass(w));
        let mut lk = if light {
            Look {
                bg,
                ground,
                tint,
                panel: None,
                opacity,
                blur,
                light,
                fg: rgba(0, 0, 0, 0.9),
                fg2: rgba(0, 0, 0, 0.6),
                fg3: rgba(0, 0, 0, 0.38),
                line: rgba(0, 0, 0, 0.09),
                accent: acc,
                on_accent,
                up,
                down,
                red: down,
                icon: None,
                shade,
                tile,
                glass,
                mono: false,
                plain,
            }
        } else {
            Look {
                bg,
                ground,
                tint,
                panel: None,
                opacity,
                blur,
                light,
                fg: white,
                fg2: rgba(255, 255, 255, 0.74),
                fg3: rgba(255, 255, 255, 0.5),
                line: rgba(255, 255, 255, 0.14),
                accent: acc,
                on_accent,
                up,
                down,
                red: down,
                icon: None,
                shade,
                tile,
                glass,
                mono: false,
                plain,
            }
        };
        // Shared or individually tinted glass can land on either a light or a dark
        // wallpaper. Keep quiet labels and calendar/stock colors legible there too.
        if bg != Bg::None && !sky && !album && paper.is_none() {
            let surface = surface(if light { white } else { black });
            lk.fg = readable(lk.fg, surface, 4.5);
            lk.fg2 = readable(lk.fg2, surface, 4.0);
            lk.fg3 = readable(lk.fg3, surface, 3.5);
            // (On Glass toward its letters, which have a soft shadow: a dark red beside white ones looked like a stain.)
            let toned = |c: Color| if ground.liquid().is_some() { crate::appearance::toward_letters(c, if light { black } else { white }, surface, 3.0) } else { readable(c, surface, 4.0) };
            (lk.up, lk.down) = (toned(lk.up), toned(lk.down));
            lk.red = lk.down;
            // (A blue accent on a blue of its own would hardly show. Only on a solid one: on glass what is
            // behind it changes with every step of its transparency, and the accent jumped to white.)
            if colored && ground != Ground::Glass {
                lk.accent = crate::appearance::toward_text(lk.accent, lk.fg, surface, 3.0);
                lk.on_accent = ink(lk.accent);
            }
        }
        lk.panel = under_it;
        win::set_text(&mut lk);
        // (Quiet words are lost over a photo that shows as it is.)
        if let Some(k) = ground.liquid().map(|m| crate::liquid::see_through(&m)).filter(|k| *k > 0.0) {
            lk.fg2.a += (0.9 - lk.fg2.a).max(0.0) * k;
            lk.fg3.a += (0.7 - lk.fg3.a).max(0.0) * k;
        }
        // Microsoft's weather card is as light as the theme, whatever it would stand on.
        if self.weather_card_colors(w) {
            lk.light = self.light;
            lk.fg = weather::card::text_color(self.light);
            let (r, g, b) = accent_on(self.light);
            lk.accent = rgba(r, g, b, 1.0);
            (lk.fg2, lk.fg3) = (gfx::alpha(lk.fg, 0.8), gfx::alpha(lk.fg, 0.6));
        }
        // Its own text and accent colors, when chosen.
        if let Some(c) = gfx::hex(w.opt("text")) {
            (lk.fg, lk.fg2, lk.fg3, lk.line) = (c, gfx::alpha(c, 0.74), gfx::alpha(c, 0.5), gfx::alpha(c, 0.14));
        }
        // Right on the wallpaper, whatever it is: nearly as strong as a desktop icon's name.
        if bg == Bg::None && !floating {
            (lk.fg2, lk.fg3) = (gfx::alpha(lk.fg, 0.92), gfx::alpha(lk.fg, 0.72));
        }
        if weather && (sky || on(w, "effects", true)) {
            lk.fg.a = 1.0;
            lk.fg2 = gfx::alpha(lk.fg, if w.opt("text").is_empty() { 0.95 } else { 1.0 });
        }
        if w.kind == "media" {
            self.media_accent(w, &mut lk);
        }
        // In a sidebar with a color scheme: its card color, text and accent (its own colors, when
        // chosen, still win). Not the weather in its own colors: they say what it is like.
        if w.kind != "sidebar" && paper.is_none() && !sky && !album && !self.weather_card_colors(w) && self.in_sidebar(w.id) && self.side_scheme_widgets() {
            if let Some(c) = self.side_scheme() {
                let own_glass = bg == Bg::Glass && gfx::hex(w.opt("color")).is_some();
                if bg != Bg::None && !own_glass {
                    // A menu hover fill is a highlight, not a card. Start from the sidebar
                    // surface, with a small lift like the cards in Settings.
                    if let Some(base) = gfx::hex(&c.bg) {
                        lk.tint = gfx::hex(&c.card).unwrap_or_else(|| mix(base, white, if c.dark { 0.05 } else { 0.7 }));
                        lk.panel = Some(base);
                        lk.ground = Ground::Glass;
                        lk.opacity = if ground == Ground::Glass { opacity } else { 0.9 };
                        lk.light = !c.dark;
                    }
                }
                if !own_glass && w.opt("text").is_empty() {
                    let panel = self.side_surface(gfx::hex(&c.bg).unwrap_or(lk.tint), !c.dark);
                    let base = lk.panel.map_or(panel, |base| mix(panel, base, gfx::under(opacity)));
                    let surface = if bg == Bg::None { panel } else { mix(base, lk.tint, opacity) };
                    scheme_text(&mut lk, &c, surface);
                }
            }
        }
        if tone == Some(Tone::Clear) || (is_glass(w) && bg == Bg::None && tone_of(w) == Tone::Clear) {
            lk.mono = true;
            let ink = if lk.light { black } else { white };
            (lk.accent, lk.on_accent) = (gfx::alpha(ink, 0.92), if lk.light { white } else { rgba(0x1C, 0x1C, 0x1E, 1.0) });
            (lk.up, lk.down, lk.red) = (ink, ink, ink);
        } else if lk.plain {
            (lk.up, lk.down) = (glass::color(glass::GREEN, lk.light), glass::color(glass::RED, lk.light));
        }
        if let Some(c) = gfx::hex(w.opt("accent")) {
            lk.accent = c;
            lk.on_accent = ink(c);
        }
        let own = w.opt("iconcolor");
        lk.icon = match if own.is_empty() { self.settings.widget_icons.as_str() } else { own } {
            "accent" => Some(lk.accent),
            // (Its background's own color, or where it has none what the wallpaper gives it: strong
            // enough to be seen on it.)
            "bg" => {
                let c = if colored { tint } else { self.wall_color_at(at()) };
                let (gray, most) = (gfx::lum(c), [c.r, c.g, c.b].into_iter().fold(0.02, f32::max));
                let full = |v: f32| ((gray + (v - gray) * 1.8) / most).clamp(0.0, 1.0);
                let c = Color { r: full(c.r), g: full(c.g), b: full(c.b), a: 1.0 };
                Some(crate::appearance::toward_text(c, lk.fg, if bg == Bg::None { black } else { tint }, 3.5))
            }
            c => gfx::hex(c),
        };
        lk
    }

    /// `w` is in a sidebar with a surface of its own: Mica, Acrylic or a color scheme. (On one of glass all is as
    /// clear as the user made it.)
    fn on_side(&self, w: &Widget) -> bool {
        w.kind != "sidebar" && self.in_sidebar(w.id) && (self.side_scheme().is_some() || matches!(self.side_look().ground, Ground::Made(_)))
    }

    /// What `w` stands on, by its background's settings.
    fn widget_ground(&self, w: &Widget) -> Ground {
        let bg = bg_of(w);
        if bg != Bg::None && self.on_side(w) {
            // In a sidebar with a surface of its own: a card on it, or its own color over it. Whatever
            // background it has: a material or glass is made from the wallpaper, as if the sidebar was not there.
            // (Widgets that take the sidebar's color scheme get theirs in `look`.)
            if bg == Bg::Glass && gfx::hex(w.opt("color")).is_some() {
                return Ground::Glass;
            }
            if self.side_scheme().is_none() || !self.side_scheme_widgets() {
                return Ground::Card;
            }
        }
        let (color, clear) = match bg {
            Bg::Boxes => (self.settings.widget_style().color.map(|c| (c.r, c.g, c.b)), self.settings.widget_style().clear),
            Bg::Glass => (gfx::hex(w.opt("color")).map(|c| [c.r, c.g, c.b].map(|v| (v * 255.0).round() as u8).into()), own_clear(w)),
            Bg::None => return Ground::Glass,
        };
        crate::liquid::made_of(surface_of(w, &self.settings), self.light, color, clear).map_or(Ground::Glass, |m| Ground::Made(r::Material { shadow: on(w, "shadow", true), ..m }))
    }

    /// This screen's widgets, those of its pages beside too.
    fn widgets_here(&self) -> impl Iterator<Item = &Widget> + '_ {
        let screen = deskboxes_core::screens::current(&self.layout);
        let parked = self.layout.parked.iter()
            .filter(move |(id, _)| !self.multi_screen() || deskboxes_core::screens::screen_of(&self.layout, **id) == screen)
            .flat_map(|(_, p)| p.widgets.iter());
        let sidebar = &self.layout.sidebar;
        let here = sidebar.on && (!self.multi_screen() || self.side_screen() == self.cur);
        self.layout.widgets.iter().chain(sidebar.widgets.iter().filter(move |_| here)).chain(parked)
    }

    /// The materials of `widgets_here`, and of the sidebar.
    pub fn widget_materials(&self) -> impl Iterator<Item = r::Material> + '_ {
        let made = |w: &Widget| match self.widget_ground(w) {
            Ground::Made(m) => Some(m),
            _ => None,
        };
        let side = std::iter::once_with(move || {
            if !self.sidebar_here() {
                return None;
            }
            made(&Widget { kind: "sidebar".into(), opts: self.layout.sidebar.look.clone(), ..Default::default() })
        }).flatten();
        self.widgets_here().filter_map(made).chain(side)
    }

    /// Include neighboring pages during slides, but only on the monitor that can show them.
    pub fn widget_blurs(&self) -> Vec<i32> {
        let sidebar = &self.layout.sidebar;
        let here = sidebar.on && (!self.multi_screen() || self.side_screen() == self.cur);
        let mut all = self.widgets_here().peekable();
        if !here && all.peek().is_none() { return Vec::new(); }
        let blur = sidebar.look.get("blur").and_then(|b| b.parse::<f32>().ok())
            .filter(|_| here && matches!(sidebar.look.get("bg").map(String::as_str), Some("glass" | "scheme")));
        all.filter(|w| bg_of(w) == Bg::Glass).map(|w| w.opt("blur").parse::<f32>().unwrap_or(60.0))
            .chain(blur).map(|v| v.clamp(0.0, 200.0).round() as i32)
            .chain([self.settings.widget_style().blur as i32]).collect()
    }

    /// Whether this screen's widget `id` waits with its movement (looked at each second while
    /// something moves): nobody can see it.
    pub(super) fn effects_paused(&self, id: u32) -> bool {
        self.wid.unseen.contains(&(self.cur, id))
    }

    /// Whether widget `w` moves: its Animations on, and Windows' animation effects.
    pub(super) fn moves(&self, w: &Widget) -> bool {
        on(w, "anim", true) && crate::pages::windows_animates()
    }

    /// Whether widget `w` moves with each second (a clock's hand, its digits), and can be seen to.
    pub(super) fn springs(&self, w: &Widget) -> bool {
        self.moves(w) && !self.effects_paused(w.id)
    }

    /// Starts (again) animation `what` of widget `id`, `dur` seconds long.
    pub(super) fn anim_start(&self, id: u32, what: &'static str, dur: f32) {
        self.wid.anims.borrow_mut().insert((id, what), WidgetAnim { start: Instant::now(), seconds: dur });
        crate::anim::request_frame();
    }

    /// The reply handler requests a partial frame after all affected widgets are known.
    fn reply_animation(&self, id: u32, what: &'static str, seconds: f32) {
        self.wid.anims.borrow_mut().insert((id, what), WidgetAnim { start: Instant::now(), seconds });
    }

    /// How far along (0…1) animation `what` of widget `id` is: 1 when it isn't running.
    pub(super) fn anim_t(&self, id: u32, what: &'static str) -> f32 {
        self.wid.anims.borrow().get(&(id, what)).map(|a| (a.start.gone() / a.seconds).min(1.0)).unwrap_or(1.0)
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
        self.wid.shown.borrow().iter().any(|(k, (_, _, t0))| (*k & !clock::TAIL) == id && t0.gone() < clock::ROLL_S)
    }

    fn anim_running(&self, id: u32) -> bool {
        let now = crate::beat::now();
        self.wid.anims.borrow().iter().any(|((i, _), a)| *i == id && a.running(now))
    }

    /// (Tests: the animations of widgets that run now, by name.)
    #[cfg(debug_assertions)]
    pub fn widgets_moving_names(&self) -> String {
        let now = crate::beat::now();
        let mut names: Vec<_> = self.wid.anims.borrow().iter().filter(|(_, a)| a.running(now)).map(|((_, n), _)| *n).collect();
        names.sort_unstable();
        names.join(",")
    }

    /// This screen's widgets that move now, each only itself.
    pub fn widgets_moving(&self) -> Vec<u32> {
        let flashing = self.wid.flash.values().any(|(t0, _)| t0.gone() < FLASH_S);
        self.drawn_widgets()
            .filter(|w| {
                self.wid.live_frames.contains(&(self.cur, w.id))
                    || self.anim_running(w.id)
                    || self.widget_flexing(w.id)
                    || (flashing && w.kind == "stocks")
                    || (w.kind == "clock" && ((self.rolling(w.id) && !self.effects_paused(w.id)) || (clock::springing(w) && self.springs(w))))
                    || (w.kind == "photos" && self.wid.photos.get(&(self.cur, w.id)).is_some_and(|p| p.prev.is_some() && p.shown_at.is_some_and(|t| t.gone() < photos::FADE_S)))
            })
            .map(|w| w.id)
            .collect()
    }

    /// Whether one is held by the pointer.
    pub fn widget_held(&self) -> bool {
        self.wid.press.is_some()
    }

    /// Widgets moving with what is around them: the sidebar, one being moved or resized.
    pub fn widgets_moving_together(&self) -> bool {
        self.side_animating() || self.widget_gliding()
    }

    // ---------------------------------------------------------------- painting

    /// The page's widgets (over its loose icons, under its boxes); the one being dragged is
    /// drawn over everything (`paint_held_widget`).
    pub fn paint_widgets(&self, dc: &Dc) -> r::R<()> {
        let held = self.wid.press.as_ref().filter(|p| p.moving.is_some()).map(|p| p.id);
        for w in self.layout.widgets.iter().filter(|w| Some(w.id) != held) {
            let alpha = self.widget_tuck_alpha(w);
            if alpha <= 0.002 {
                continue;
            }
            if alpha < 0.998 {
                r::push_layer(dc, rf(self.widget_rect(w).inflate(40.0)), alpha)?;
                let result = self.paint_one(dc, w);
                r::pop_layer(dc);
                result?;
            } else {
                self.paint_one(dc, w)?;
            }
        }
        // (Those removed, on their way out.)
        for (w, t0) in &self.wid.gone {
            let left = (1.0 - ease_out(t0.gone() / crate::pace::NORMAL)) * self.widget_tuck_alpha(w);
            let (at, k) = (self.widget_rest(w), 0.95 + 0.05 * left);
            if left > 0.002 {
                r::push_layer(dc, rf(at.inflate(40.0)), left)?;
                let res = gfx::scaled(dc, at.x + at.w / 2.0, at.y + at.h / 2.0, k, k, || self.paint_widget_now(dc, w));
                r::pop_layer(dc);
                res?;
            }
        }
        Ok(())
    }

    /// A widget that cannot be drawn is left out (said once): the rest of the desktop is drawn all
    /// the same. Not when it is the graphics device that failed: that ends the frame.
    fn paint_one(&self, dc: &Dc, w: &Widget) -> r::R<()> {
        dc.part(w.id as u64, || self.paint_or_leave_out(dc, w))
    }

    fn paint_or_leave_out(&self, dc: &Dc, w: &Widget) -> r::R<()> {
        let Err(e) = self.paint_widget(dc, w) else { return Ok(()) };
        if r::device_lost(&e) {
            return Err(e);
        }
        if self.wid.failed.borrow_mut().insert((w.id, e.code().0)) {
            log::warn!("widget {} ({}) not drawn: {e}", w.id, w.kind);
        }
        Ok(())
    }

    /// The widget being dragged to be put down on the page, and where it is drawn (not one over
    /// the sidebar, to go into it).
    pub fn widget_carried(&self) -> Option<(u32, Rect)> {
        let p = self.wid.press.as_ref().filter(|p| p.moving.is_some())?;
        self.widget_by_id(p.id).map(|w| (p.id, self.widget_rect(w)))
    }

    /// Where a widget on the page is once it is at rest.
    pub fn widget_rest(&self, w: &Widget) -> Rect {
        let (dw, dh) = dims(w);
        Rect::new(w.rect.x, w.rect.y, dw, dh)
    }

    /// The widget being dragged: over the boxes and the sidebar (it can go into it).
    pub fn paint_held_widget(&self, dc: &Dc) -> r::R<()> {
        match self.wid.press.as_ref().filter(|p| p.moving.is_some()) {
            Some(p) => self.paint_widget_part(dc, p.id),
            None => Ok(()),
        }
    }

    /// Widget `id`, wherever it is in the frame (made again by itself: `App::widget_parts`).
    pub fn paint_widget_part(&self, dc: &Dc, id: u32) -> r::R<()> {
        let Some(w) = self.widget_by_id(id) else { return Ok(()) };
        // (It is the part: one in it, and all of the frame would be made instead.)
        self.paint_or_leave_out(dc, w)
    }

    fn paint_widget(&self, dc: &Dc, w: &Widget) -> r::R<()> {
        let t = if self.moves(w) { self.anim_t(w.id, "appear") } else { 1.0 };
        if t >= 1.0 {
            return self.paint_widget_now(dc, w);
        }
        // Coming in: from a little smaller, fading in, as Windows' own panels do.
        let at = self.widget_rect(w);
        let k = 0.95 + 0.05 * crate::app::ease_out(t);
        r::push_layer(dc, rf(at.inflate(40.0)), ease_out(t * 1.6).min(1.0))?;
        let res = gfx::scaled(dc, at.x + at.w / 2.0, at.y + at.h / 2.0, k, k, || self.paint_widget_now(dc, w));
        r::pop_layer(dc);
        res
    }

    fn paint_widget_now(&self, dc: &Dc, w: &Widget) -> r::R<()> {
        let at = self.widget_rect(w);
        let look = self.look(w);
        let hov = self.hover_alpha(w.id);
        self.set_font_of(w);
        self.wid.shade.set(if look.light { -look.shade } else { look.shade });
        let shadow = on(w, "shadow", true);
        if w.kind == "photos" && !self.widget_hidden(w) {
            return self.paint_photos(dc, w, at, &look, hov);
        }
        let round = analog(w);
        let rad = if round { at.w / 2.0 } else { widget_radius(w) };
        if look.bg == Bg::None {
            // Pointed at: the mark desktop icons have (Settings › Selection: its color, strength
            // and outline), as a pane that shows what can be picked up.
            let a = hov;
            if a > 0.0 {
                let grays = [0x40, 0x60, 0x20].map(|g| rgba(255, 255, 255, g as f32 / 255.0));
                let m = self.mark_for(grays, None);
                r::fill_round(dc, rf(at), rad, deskboxes_render::Color { a: m.hover.a * a, ..m.hover })?;
                if self.settings.select.outline == "always" {
                    let ow = self.settings.select.outline_w.clamp(0.5, 4.0);
                    r::stroke_round(dc, rf(at.inflate(-ow / 2.0)), (rad - ow / 2.0).max(0.0), deskboxes_render::Color { a: m.hover_line.a * a, ..m.hover_line }, ow)?;
                }
            }
        } else {
            // (The same moving and at rest.)
            // (Glass has a shadow of its own.)
            gfx::card_shadow(dc, at, rad, if shadow && look.ground != Ground::Card && look.ground.liquid().is_none() { REST_SHADOW } else { 0.0 })?;
            if let Some(paper) = notes::paper(w) {
                let g = gfx::dog_eared(&self.gpu.factory, at, rad, notes::EAR)?;
                gfx::fill_c(dc, &g, paper)?;
                gfx::masked(dc, &g, at, || self.glass_outline(dc, at, rad, &look))?;
            } else if w.kind == "weather" {
                if glass::sky_colored(w) && self.weather_of(w).0.is_some() {
                    self.paint_glass_sky(dc, w, at, rad)?;
                } else if self.weather_card_colors(w) {
                    self.paint_weather_art(dc, w, at, rad)?;
                } else {
                    self.glass_backdrop(dc, at, rad, &look)?;
                    if self.weather_has_scene(w) {
                        self.paint_weather_scene(dc, w, at, rad, &look)?;
                    } else {
                        r::fill_round(dc, rf(at), rad, look.fill())?;
                    }
                }
                self.glass_outline(dc, at, rad, &look)?;
            } else if w.kind == "media" {
                self.paint_media_surface(dc, w, at, rad, &look)?;
            } else if look.plain && !look.light {
                glass::shade(dc, at, rad)?;
                self.glass_outline(dc, at, rad, &look)?;
            } else {
                self.glass(dc, at, rad, &look)?;
            }
        }
        // Gliding to a new size: the contents are laid out at that size and fade in as the
        // glass gets there (unless being dragged right now, in which case `at` is the live drag rect).
        let moving = self.wid.press.as_ref().is_some_and(|p| p.id == w.id && p.moving.is_some());
        let (dw, dh) = dims(w);
        let to = Rect::new(w.rect.x, w.rect.y, dw, dh);
        // (Only gliding into its place after a drag, it is all there and moves as one.)
        let sized = self.wid.glide.is_some_and(|(_, from, _)| (from.w, from.h) != (dw, dh));
        let (_, gt) = if moving || !sized { (at, 1.0) } else { self.widget_glide(w, to) };
        let at = if gt < 1.0 { to } else { at };
        // Privacy mode coming or going, when it changes what this one shows: what it shows and
        // what it shows instead crossfade, drawn both (the weather widget fades its place alone).
        let both = self.privacy_animating() && self.settings.privacy.hides_kind(&w.kind) && w.kind != "weather";
        // (Two draws only for those 225 ms, and only for such widgets; else one, as always.)
        let ways: [(Option<bool>, f32); 2] = if both {
            let (shown, hidden) = crate::app::privacy_weights(self.privacy_phase());
            [(Some(false), shown), (Some(true), hidden)]
        } else {
            [(None, 1.0), (None, 0.0)]
        };
        let local = Rect::new(0.0, 0.0, at.w, at.h);
        let mut res = Ok(());
        for (as_on, a) in ways {
            let a = gt * a;
            if a <= 0.0 {
                continue;
            }
            if a < 1.0 {
                r::push_layer(dc, rf(self.widget_rect(w)), a)?;
            }
            // Only override privacy for the paint itself, after fallible layer setup.
            let previous = self.privacy_as.replace(as_on);
            let r = if look.bg == Bg::None && shadow && !look.light {
                let mut sig = self.content_sig(w);
                if self.in_sidebar(w.id) {
                    sig.push_str(&format!("{:?}", look));
                }
                self.shadowed(dc, (self.cur, w.id), (at.x, at.y), &sig, |dc| self.paint_kind(dc, w, local, &look))
            } else {
                r::translated(dc, at.x, at.y, || self.paint_kind(dc, w, local, &look))
            };
            if a < 1.0 {
                r::pop_layer(dc);
            }
            self.privacy_as.set(previous);
            res = res.and(r);
        }
        res
    }

    fn paint_kind(&self, dc: &Dc, w: &Widget, rc: Rect, look: &Look) -> r::R<()> {
        let e = corner_inset(w);
        if e > 0.0 {
            return r::translated(dc, e, e, || self.paint_kind_in(dc, w, Rect::new(0.0, 0.0, rc.w - 2.0 * e, rc.h - 2.0 * e), look));
        }
        self.paint_kind_in(dc, w, rc, look)
    }

    fn paint_kind_in(&self, dc: &Dc, w: &Widget, rc: Rect, look: &Look) -> r::R<()> {
        // (Texts too long for their place are noted from here on: `App::text`.)
        self.wid.cut.borrow_mut().insert(w.id, vec![]);
        self.wid.cut_in.set(Some((w.id, dc.at())));
        let res = self.paint_kind_now(dc, w, rc, look);
        self.wid.cut_in.set(None);
        res
    }

    /// The whole of a text that is cut off where the pointer is.
    fn cut_text_at(&self, id: u32, p: Pt) -> Option<(Rect, String)> {
        let w = self.widget_by_id(id).filter(|w| !self.widget_hidden(w))?;
        let (at, e) = (self.widget_rect(w), corner_inset(w));
        let p = Pt { x: p.x - at.x - e, y: p.y - at.y - e };
        self.wid.cut.borrow().get(&id)?.iter().find(|(r, _)| r.contains(p)).map(|(r, s)| (r.offset(at.x + e, at.y + e), s.clone()))
    }

    fn paint_kind_now(&self, dc: &Dc, w: &Widget, rc: Rect, look: &Look) -> r::R<()> {
        if self.widget_hidden(w) {
            return self.win_empty(dc, rc, &icons::EYE_OFF, self.widget_label("wPrivateHidden"), "", look);
        }
        if is_glass(w) {
            if let Some(done) = self.paint_glass_kind(dc, w, rc, look) {
                return done;
            }
        }
        match w.kind.as_str() {
            "clock" if analog(w) => self.paint_analog(dc, w, rc, look),
            "clock" => self.paint_digital(dc, w, rc, look),
            "calendar" => self.paint_calendar(dc, w, rc, look),
            "weather" => self.paint_weather(dc, w, rc, look),
            "stocks" => self.paint_stocks(dc, w, rc, look),
            "ai" => self.paint_ai(dc, w, rc, look),
            "controls" => self.paint_controls(dc, w, rc, look),
            "bluetooth" => self.paint_bluetooth(dc, w, rc, look),
            "clipboard" => self.paint_clip(dc, w, rc, look),
            "screentime" => self.paint_screentime(dc, w, rc, look),
            "github" => self.paint_github(dc, w, rc, look),
            "notes" => self.paint_note(dc, w, rc, look),
            "todo" => self.paint_todo(dc, w, rc, look),
            "system" => self.paint_system(dc, w, rc, look),
            "media" => self.paint_media(dc, w, rc, look),
            _ => Ok(()),
        }
    }

    /// Whether privacy mode hides what widget `w` shows: the person's own notes, plans,
    /// accounts, habits, pictures and money (the clipboard pauses on its own), as it hides
    /// icon names.
    pub(crate) fn widget_hidden(&self, w: &Widget) -> bool {
        w.kind != "clipboard" && self.privacy_on() && self.settings.privacy.hides_kind(&w.kind)
    }

    /// The clipboard widget shows nothing and takes no clicks (as drawn).
    pub(crate) fn clip_hidden(&self) -> bool {
        self.privacy_on() && self.settings.privacy.hides_kind("clipboard")
    }

    /// The clipboard is not looked at (privacy mode as set, not as drawn).
    pub(crate) fn clip_paused(&self) -> bool {
        self.settings.privacy.on && self.settings.privacy.hides_kind("clipboard")
    }

    /// What a widget with no background shows (its shadow is made again when this changes).
    fn content_sig(&self, w: &Widget) -> String {
        let n = data::now_in(w.opt("tz"));
        let at = self.scrolled_to(w.id, f32::MAX);
        let t = match w.kind.as_str() {
            "clock" if on(w, "seconds", analog(w)) => format!("{}:{}:{}", n.h, n.mi, n.s),
            "clock" => format!("{}:{}", n.h, n.mi),
            "media" => {
                if self.media_running() {
                    format!("{:?}:{:?}:{:?}:{}", self.media_second().map(|s| s.0), self.media_scrub_x(w.id), self.lyric_line(), self.lyrics_open(w))
                } else {
                    format!("{:?}:{}", self.media_scrub_x(w.id), self.lyrics_open(w))
                }
            }
            "system" => format!("{:?}", self.wid.sys.at),
            "ai" => format!("{}:{}", n.h, n.mi),
            "clipboard" => format!("{}:{}|{}|{at}|{}", n.h, n.mi, self.clip_hidden(), self.clip_sig(w.id)),
            "bluetooth" | "controls" => format!("{at}|{:.2}", self.bar_hot(crate::scrollbar::Bar::Widget(w.id))),
            "weather" => format!("{}|{}|{:?}", n.day(), self.hides_place(), self.weather_old(w).map(|_| n.h)),
            "stocks" => format!("{}|{at}|{:?}|{:.2}", n.day(), self.stocks_old(w).map(|_| n.h), self.bar_hot(crate::scrollbar::Bar::Widget(w.id))),
            "todo" => format!("{}|{at}|{:?}|{:.2}", n.day(), self.editing(w.id), self.bar_hot(crate::scrollbar::Bar::Widget(w.id))),
            "notes" => {
                let stamp = if on(w, "stamp", false) { n.h * 60 + n.mi } else { 0 };
                let hovered = self.wid.hover.current.is_some_and(|(h, _)| h == w.id);
                format!("{}|{stamp}|{:?}|{at}|{hovered}|{:.2}", n.day(), self.editing(w.id), self.bar_hot(crate::scrollbar::Bar::Widget(w.id)))
            }
            _ => format!("{}", n.day()),
        };
        // (Hidden by privacy mode or not: both are drawn while it fades.)
        let t = format!("{t}|{}", self.widget_hidden(w));
        let part = self.wid.hover.current.filter(|(h, _)| *h == w.id).and_then(|(_, part)| part);
        let stocks_anim = w.kind == "stocks"
            && !self.effects_paused(w.id)
            && self.wid.flash.values().any(|(t0, _)| t0.gone() < FLASH_S);
        // (Moving: drawn again each frame.)
        let t = if self.anim_running(w.id) || (self.rolling(w.id) && !self.effects_paused(w.id)) || (clock::springing(w) && self.springs(w)) || stocks_anim || self.privacy_animating() {
            format!("{t}|{:?}", crate::beat::now())
        } else {
            t
        };
        let acc = crate::app::accent();
        format!(
            "{}|{}|{t}|{}|{:?}|{:?}|{:?}|{:?}|{}|{:02x}{:02x}{:02x}",
            self.wid.gen,
            self.widget_hidden(w),
            size_of(w),
            dims(w),
            w.opts,
            self.lang,
            part,
            self.light,
            acc.0,
            acc.1,
            acc.2
        )
    }

    // ---------------------------------------------------------------- finding them

    /// Whether a widget at `p` gets the pointer: nothing above the widgets is there (a box). The
    /// loose icons are drawn under the widgets.
    fn over_widget_layer(&self, p: Pt) -> bool {
        self.side_covers(p) || matches!(self.hit_test(p), Hit::Empty | Hit::Item { in_box: None, .. })
    }

    /// Whether `p` is on a widget, or on the sidebar beside them.
    pub fn on_a_widget(&self, p: Pt) -> bool {
        self.side_covers(p) || self.over_widget_layer(p) && self.widget_at(p).is_some()
    }

    /// The widget under `p` (on top first), if widgets are shown: over the sidebar, its own.
    pub fn widget_at(&self, p: Pt) -> Option<u32> {
        if !self.settings.show_icons {
            return None;
        }
        let side = self.side_covers(p);
        let list: &[Widget] = if side {
            &self.layout.sidebar.widgets
        } else if self.is_above() {
            return None;
        } else {
            &self.layout.widgets
        };
        for w in list.iter().rev() {
            if !side && self.widget_tuck_alpha(w) < 0.5 {
                continue;
            }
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
        self.part_on(w, at, p).map(|p| p.1)
    }

    /// The same, and where it is.
    fn part_on(&self, w: &Widget, at: Rect, p: Pt) -> Option<(Rect, Part)> {
        if self.widget_hidden(w) {
            return None;
        }
        self.set_font_of(w);
        let inn = inner(w, at);
        let local = Pt { x: p.x - inn.x, y: p.y - inn.y };
        let rc = Rect::new(0.0, 0.0, inn.w, inn.h);
        let laid = if is_glass(w) { self.glass_parts(w, rc) } else { None };
        let parts = match w.kind.as_str() {
            _ if laid.is_some() => laid.unwrap_or_default(),
            "calendar" => self.calendar_parts(w, rc),
            "photos" => self.photos_parts(w, rc),
            "stocks" => self.stocks_parts(w, rc),
            "ai" => self.ai_parts(w, rc),
            "controls" => self.controls_parts(w, rc),
            "bluetooth" => self.bluetooth_parts(w, rc),
            "clipboard" => self.clip_parts(w, rc),
            "github" => self.github_parts(w, rc),
            "weather" => self.weather_parts(w, rc),
            "todo" => self.todo_parts(w, rc),
            "media" => self.media_parts(w, rc),
            "notes" => self.note_parts(w, rc),
            _ => vec![],
        };
        parts.into_iter().find(|(r, _)| r.contains(local)).map(|(r, p)| (r.offset(inn.x, inn.y), p))
    }

    // ---------------------------------------------------------------- the pointer

    /// The button goes down at `p` on `part` of `w`, which is `at`: a button on glass gives way. (With all that is on its
    /// tray.)
    fn widget_pressed_on(&mut self, w: &Widget, at: Rect, part: Option<Part>, p: Pt) {
        let Some(part) = part.filter(|_| is_glass(w) && self.moves(w)) else { return };
        let Some((on, _)) = self.part_on(w, at, p).filter(|(on, _)| is_button(part, *on)) else { return };
        let inn = inner(w, at);
        let tray = match (w.kind.as_str(), part) {
            ("clipboard", Part::Tool(_)) => clip::tray_at(Rect::new(0.0, 0.0, inn.w, inn.h)),
            ("notes", Part::Tool(_)) => Some(Self::note_tray(Rect::new(0.0, 0.0, inn.w, inn.h))),
            _ => None,
        };
        let glass = tray.map(|t| t.offset(inn.x, inn.y)).unwrap_or(if on.w.max(on.h) <= win::BUTTON + 2.0 && w.kind != "media" { win::disc(on) } else { on });
        self.glass_press(w.id, Pressed::Part(part), glass, on, tray.is_some(), p);
    }

    /// A press of the left button: on a widget, taken (a drag, or a click on a part of it).
    pub fn widget_down(&mut self, p: Pt, dbl: bool) -> bool {
        if !self.over_widget_layer(p) {
            return false;
        }
        if let Some((id, edges)) = self.widget_edge_at(p) {
            return self.widget_resize_start(id, edges, p);
        }
        let Some(w) = self.widget_at(p).and_then(|id| self.widget_by_id(id)).cloned() else { return false };
        let at = self.widget_rect(&w);
        let part = self.part_at(&w, at, p);
        self.end_rename(true);
        if self.clip_finding(w.id) {
            // (On its field: the caret goes there, and what is held selects. Elsewhere in it the search goes on.)
            if part == Some(Part::Tool(clip::find::FIELD)) {
                self.sel.clear();
                self.clip_find_press(w.id, p, dbl);
                return true;
            }
        } else {
            self.clip_find_close();
        }
        // (No other search goes on under it, as with a click on the desktop.)
        self.blur_search();
        self.sel.clear();
        unsafe {
            let _ = windows::Win32::UI::Input::KeyboardAndMouse::SetFocus(Some(self.hwnd));
            windows::Win32::UI::Input::KeyboardAndMouse::SetCapture(self.hwnd);
        }
        // (A finger comes without pointing first. What shows only while it is pointed at shows then, and
        // does nothing yet: a task went with nothing there to say so.)
        let seen = self.part_seen(w.id, part);
        self.set_widget_hover(Some((w.id, part)));
        let part = part.filter(|_| seen);
        self.todo_aim(&w, part);
        let switch = is_switch(&w, part);
        if dbl && !switch && !matches!(part, Some(Part::Prev | Part::Next | Part::Timeline | Part::Slider(_))) {
            self.widget_double(&w, part);
            return true;
        }
        let scrub_x = (part == Some(Part::Timeline) && self.media_can_seek()).then_some(p.x);
        self.wid.press = Some(Press { id: w.id, grab: Pt { x: p.x - at.x, y: p.y - at.y }, start: p, rect: at, part, on: part.and_then(|_| self.part_on(&w, at, p)).map_or(Rect::default(), |(r, _)| r), scrub_x, slid: false, moving: None, resize: None, task: None });
        self.widget_pressed_on(&w, at, part, p);
        if let Some(Part::Slider(slider)) = part {
            self.control_held(w.id, slider, true);
            self.control_grab(w.id, slider, inner(&w, at), p.x);
            self.control_slide(w.id, slider, inner(&w, at), p.x);
        }
        if switch {
            self.bluetooth_hold(w.id);
        }
        self.invalidate_local();
        true
    }

    /// Whether `part` of widget `id` can be seen: a task's cross shows only while its row is pointed at.
    fn part_seen(&self, id: u32, part: Option<Part>) -> bool {
        match part {
            Some(Part::Del(i)) => self.widget_hot(id, Part::Row(i)) > 0.5,
            _ => true,
        }
    }

    /// The pointer moved: a widget dragged (true), or which one it is over.
    pub fn widget_move(&mut self, p: Pt) -> bool {
        if self.wid.press.as_ref().is_some_and(|pr| pr.resize.is_some()) {
            self.widget_resize_move(p);
            return true;
        }
        if let Some(pr) = self.wid.press.as_mut().filter(|pr| pr.part == Some(Part::Timeline)) {
            if pr.scrub_x.is_some() {
                pr.scrub_x = Some(p.x);
                self.invalidate_local();
            }
            return true;
        }
        if let Some((Part::Slider(slider), at, id)) = self.wid.press.as_ref().and_then(|pr| Some((pr.part?, pr.rect, pr.id))) {
            let at = self.widget_by_id(id).map_or(at, |w| inner(w, at));
            self.control_slide(id, slider, at, p.x);
            return true;
        }
        // A switch: its thumb goes along, not the widget.
        if let Some(pr) = self.wid.press.as_ref().filter(|pr| self.widget_by_id(pr.id).is_some_and(|w| is_switch(w, pr.part))) {
            let (id, by) = (pr.id, p.x - pr.start.x);
            let slid = pr.slid || by.abs() > 4.0;
            self.wid.press.as_mut().unwrap().slid = slid;
            self.bluetooth_drag(id, by);
            return true;
        }
        // A button that is held: on glass it stretches (`glass_pull`), and nowhere it takes the widget along.
        if self.wid.press.as_ref().is_some_and(|pr| pr.moving.is_none() && pr.part.is_some_and(|part| is_button(part, pr.on))) {
            return true;
        }
        // A task held and moved: it goes up or down the list (the widget stays).
        if self.todo_drag_move(p) {
            return true;
        }
        if let Some(pr) = self.wid.press.as_ref() {
            let id = pr.id;
            let locked = self.settings.lock_all || self.widget_by_id(id).map(|w| w.locked && !self.in_sidebar(id)).unwrap_or(true);
            let far = (p.x - pr.start.x).abs().max((p.y - pr.start.y).abs()) > 4.0;
            if pr.moving.is_none() && far && !locked {
                self.wid.press.as_mut().unwrap().moving = Some(crate::beat::now());
                self.set_widget_hover(Some((id, None)));
                self.move_start(Moved::Widget(id));
            }
            if self.wid.press.as_ref().unwrap().moving.is_some() {
                let pr = self.wid.press.as_ref().unwrap();
                let r0 = Rect::new(p.x - pr.grab.x, p.y - pr.grab.y, pr.rect.w, pr.rect.h);
                // (Over the sidebar: where the pointer takes it, to go in.)
                let r = if self.side_covers(p) { self.move_freely(Moved::Widget(id), r0) } else { self.move_to(Moved::Widget(id), r0) };
                self.wid.press.as_mut().unwrap().rect = r;
                // The sidebar's widgets make way for it (or close up behind it).
                self.side_carry(id, p, r);
                // The icons under it move out of its way as it goes, as for a box.
                self.update_preview();
                self.invalidate_local();
            }
            return true;
        }
        self.update_widget_hover_at(p);
        false
    }

    fn update_widget_hover_at(&mut self, p: Pt) {
        let over = if matches!(self.drag, Drag::None) && self.menu.is_none() && self.over_widget_layer(p) { self.widget_at(p) } else { None };
        let next = over.and_then(|id| self.widget_by_id(id)).map(|w| (w.id, self.part_at(w, self.widget_rect(w), p)));
        self.set_widget_hover(next);
        self.widget_tip_at(Some(p));
    }

    /// The part of a widget the pointer is on.
    pub(crate) fn widget_hovered(&self) -> Option<(u32, Part)> {
        self.wid.hover.current.and_then(|(id, part)| Some((id, part?)))
    }

    /// The pointer left the window.
    pub fn widget_leave(&mut self) {
        if self.wid.press.is_none() {
            self.set_widget_hover(None);
            self.widget_tip_at(None);
        }
    }

    /// Esc, or the mouse went to another window, while a widget was held: it stays as it was.
    pub fn widget_press_lost(&mut self) {
        self.glass_up();
        let Some(pr) = self.wid.press.take() else { return };
        if self.widget_by_id(pr.id).is_some_and(|w| is_switch(w, pr.part)) {
            self.bluetooth_lost(pr.id);
        }
        self.set_widget_hover(None);
        self.preview_loose = None;
        self.wid.side.slot = None;
        self.wid.side.preview = None;
        if let Some(rz) = pr.resize {
            self.widget_resize_restore(pr.id, rz);
        }
        // (A sidebar it opened rolls back.)
        self.side_move(self.cursor_dip());
        self.invalidate();
    }

    /// The left button let go: a widget dropped where it was dragged, or clicked.
    pub fn widget_up(&mut self, p: Pt) -> bool {
        self.glass_up();
        let Some(pr) = self.wid.press.take() else { return false };
        unsafe {
            let _ = windows::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture();
        }
        if pr.resize.is_some() {
            self.widget_resize_end(pr);
            return true;
        }
        if let Some(t) = pr.task {
            self.todo_reorder(pr.id, t.from, &t.text, t.slot);
            self.widget_move(p);
            return true;
        }
        if let Some(Part::Slider(slider)) = pr.part {
            let at = self.widget_by_id(pr.id).map_or(pr.rect, |w| inner(w, pr.rect));
            self.control_slide(pr.id, slider, at, p.x);
            self.control_held(pr.id, slider, false);
            self.widget_move(p);
            return true;
        }
        if self.widget_by_id(pr.id).is_some_and(|w| is_switch(w, pr.part)) {
            self.bluetooth_let_go(pr.id, pr.slid);
            self.widget_move(p);
            return true;
        }
        if pr.part == Some(Part::Timeline) {
            if let Some(w) = self.widget_by_id(pr.id).filter(|_| pr.scrub_x.is_some()).cloned() {
                self.media_seek(&w, pr.rect, p.x - pr.rect.x);
            }
            self.widget_move(p);
            self.invalidate_local();
            return true;
        }
        if pr.moving.is_some() {
            self.preview_loose = None;
            let to = pr.rect;
            let took = self.side_drop(pr.id, p, to);
            // (Let go away from a sidebar it opened: it rolls back.)
            self.side_move(p);
            if took {
                self.invalidate();
                return true;
            }
            log::info!("widget {} moved to {:.0},{:.0}", pr.id, to.x, to.y);
            // (Let go mid-glide: it settles from where it was drawn.)
            let o = self.moving.offset(Moved::Widget(pr.id));
            if o.x.abs() > 0.5 || o.y.abs() > 0.5 {
                self.wid.glide = Some((pr.id, to.offset(o.x, o.y), crate::beat::now()));
                crate::anim::set(true);
            }
            self.moving.settle();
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
        if self.wid.edit.is_none() {
            self.update_widget_hover_at(p);
        } else {
            self.set_widget_hover(None);
        }
        self.invalidate_local();
        true
    }

    fn widget_click(&mut self, w: &Widget, part: Part) {
        match w.kind.as_str() {
            "notes" => return self.note_click(w, part),
            "todo" => return self.todo_click(w, part),
            "media" => return self.media_click(part),
            "ai" => return self.ai_click(w, part),
            "controls" => return self.controls_click(w, part),
            // (Its device is no longer there: another is chosen in its settings.)
            "bluetooth" if part == Part::Setup && self.bluetooth_gone(w) => return self.widget_customize(w.id),
            "bluetooth" => return self.bluetooth_click(part),
            "clipboard" => return self.clip_click(w.id, part),
            "github" => return self.github_click(w, part),
            _ => {}
        }
        match part {
            Part::Setup => match w.kind.as_str() {
                "photos" => self.widget_pick_folder(w.id),
                "stocks" => {
                    self.wid.focus_sources = true;
                    self.widget_customize(w.id);
                }
                _ => self.widget_customize(w.id),
            },
            _ => match w.kind.as_str() {
                "calendar" => self.calendar_click(w, part),
                "photos" => self.photos_step(w.id, if part == Part::Prev { -1 } else { 1 }),
                "stocks" => {
                    if let Part::Row(i) = part {
                        self.widget_set_opt(w.id, "pick", &i.to_string());
                        self.anim_start(w.id, "chart", stocks::DRAW_S);
                        self.anim_start(w.id, "head", stocks::DRAW_S);
                    }
                }
                _ => {}
            },
        }
    }

    fn widget_double(&mut self, w: &Widget, part: Option<Part>) {
        if self.widget_hidden(w) {
            return;
        }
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
            // (Two quick clicks on its title or arrows: two steps.)
            ("calendar", Some(p)) => self.widget_click(w, p),
            ("calendar", None) => {}
            ("notes", Some(p @ (Part::Check(_) | Part::Title | Part::Tool(_)))) => self.widget_click(w, p),
            ("notes", _) => self.note_edit(w.id),
            // (Two quick clicks on a cross: that task alone, not the one that moves up under it.)
            ("todo", Some(Part::Del(_))) => {}
            // (Two quick clicks on a check box or a button: two clicks.)
            ("todo" | "media", Some(p)) => self.widget_click(w, p),
            ("todo" | "media", None) => {}
            ("system", _) => system::task_manager(),
            ("ai" | "bluetooth" | "clipboard" | "github" | "controls", Some(_)) => {}
            _ => self.widget_customize(w.id),
        }
    }

    /// A box above the widget takes precedence, a loose icon below it does not.
    pub(crate) fn widget_menu_at(&self, p: Pt) -> Option<u32> {
        self.widget_at(p).filter(|_| self.over_widget_layer(p))
    }

    /// Whole notches the wheel has turned over widget `id` (down: positive).
    fn wheel_steps(&mut self, id: u32, delta: i16) -> i32 {
        let (at, left) = self.wid.wheel;
        let d = -(delta as i32);
        // (Another widget, or the other way: from nothing.)
        let sum = if at == id && left.signum() * d.signum() >= 0 { left + d } else { d };
        self.wid.wheel = (id, sum % 120);
        sum / 120
    }

    /// The wheel over a widget: a calendar's weeks, a photo frame's pictures, a long note or
    /// list. `scrolls`: it is in a sidebar that scrolls, so only what scrolls takes it.
    pub fn widget_wheel(&mut self, p: Pt, delta: i16, scrolls: bool) -> bool {
        if !self.over_widget_layer(p) || delta == 0 {
            return false;
        }
        let Some(w) = self.widget_at(p).and_then(|id| self.widget_by_id(id)).cloned() else { return false };
        if self.widget_hidden(&w) {
            return false;
        }
        let notches = -(delta as f32) / 120.0;
        match w.kind.as_str() {
            "calendar" if size_of(&w) == "l" && !scrolls => {
                let by = self.wheel_steps(w.id, delta);
                if by != 0 {
                    self.calendar_scroll(w.id, by);
                }
            }
            "controls" if self.controls_wheel(&w, notches) => {}
            "bluetooth" if self.bluetooth_wheel(&w, notches) => {}
            "stocks" if self.stocks_wheel(&w, notches) => {}
            "clipboard" if self.clip_wheel(&w, notches) => {}
            "todo" if self.todo_wheel(w.id, notches) => {}
            "media" if self.lyrics_wheel(&w, notches) => {}
            "notes" if self.note_wheel(w.id, notches) => {}
            "photos" if !scrolls => {
                let by = self.wheel_steps(w.id, delta);
                if by != 0 {
                    self.photos_step(w.id, by);
                }
            }
            _ => return false,
        }
        // Scrolling can put another row or day under a stationary pointer.
        if self.wid.press.is_none() {
            self.update_widget_hover_at(p);
        }
        true
    }

    /// The other widgets and the boxes on the page, where they are.
    fn others(&self, id: Option<u32>) -> Vec<Rect> {
        self.layout.widgets.iter().filter(|w| Some(w.id) != id).map(|w| self.widget_rect(w)).chain(self.layout.boxes.iter().map(|b| b.rect)).collect()
    }

    /// Where widget `id` goes as it changes its size from `from` to `to`: there, but where that
    /// would put it over or under something it was clear of, the nearest free spot (what it grew
    /// for would be hidden there).
    fn spot_for(&self, id: u32, from: Rect, to: Rect) -> Rect {
        let others = self.others(Some(id));
        let clear = |r: &Rect| !others.iter().any(|o| o.intersects(r));
        let to = to.clamp_into(&self.room());
        if clear(&to) || !clear(&from) { to } else { self.free_spot(to, Some(id)) }
    }

    /// A spot near `r` where a new widget (or widget `id`) covers nothing (or `r` itself if none is near).
    fn free_spot(&self, r: Rect, id: Option<u32>) -> Rect {
        let wa = self.room().inflate(-GAP);
        let taken = self.others(id);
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
        let mut w = new_widget(kind);
        let (dw, dh) = dims(&w);
        let room = self.room();
        let p = at.unwrap_or(Pt { x: room.right() - GAP - dw, y: room.y + GAP });
        w.rect = self.free_spot(Rect::new(p.x, p.y, dw, dh), None);
        self.put_widget(w);
    }

    /// It fades in.
    pub(crate) fn widget_appears(&mut self, id: u32) {
        self.anim_start(id, "appear", APPEAR_S);
    }

    fn put_widget(&mut self, mut w: Widget) {
        let kind = w.kind.clone();
        let mut id = 0;
        self.change_layout(|l, _| {
            w.id = layout::alloc_id(l);
            id = w.id;
            l.widgets.push(w);
        });
        log::info!("widget {id} ({kind}) added");
        self.anim_start(id, "appear", APPEAR_S);
        self.widget_changed();
    }

    pub fn remove_widget(&mut self, id: u32) {
        if self.widget_by_id(id).is_none() {
            return;
        }
        if self.editing(id).is_some() {
            self.widget_edit_close(false);
        }
        self.change_layout(|l, _| {
            l.remove_widget(id);
        });
        // (As a removed box: a bar offers it back; a note or a list can hold a lot.)
        self.hist.label_last("widget");
        self.offer_undo("widget");
        self.wid.photos.retain(|&(_, wid), _| wid != id);
        self.wid.shadows.borrow_mut().retain(|&(_, wid), _| wid != id);
        self.wid.cal.remove(&id);
        self.wid.cal_pick.remove(&id);
        self.wid.cal_row.remove(&id);
        self.wid.cal_anim.remove(&id);
        self.wid.scroll.remove(&id);
        self.wid.note_lays.borrow_mut().remove(&id);
        self.wid.feedback.remove(&id);
        self.flex_forget(id);
        if self.wid.press.as_ref().is_some_and(|p| p.id == id) {
            self.wid.press = None;
        }
        if self.wid.glide.as_ref().is_some_and(|(wid, _, _)| *wid == id) {
            self.wid.glide = None;
        }
        self.wid.hover.forget(id);
        self.wid.anims.get_mut().retain(|(i, _), _| *i != id);
        if self.wid.todo_aim.as_ref().is_some_and(|(wid, _, _)| *wid == id) {
            self.wid.todo_aim = None;
        }
        self.widget_changed();
    }

    /// Size "s", "m" or "l" (its top-left corner stays; it stays on the screen).
    pub fn widget_resize(&mut self, id: u32, size: &str) {
        let Some(now) = self.widget_by_id(id) else { return };
        let (dw, dh) = dims(&Widget { size: size.into(), ..now.clone() });
        let to = self.resized_spot(id, now.rect, dw, dh);
        self.change_layout(|l, _| {
            if let Some(w) = l.widget_mut(id) {
                w.size = size.into();
                w.rect = to;
            }
        });
        self.anim_start(id, "appear", APPEAR_S);
        self.widget_changed();
    }

    /// Widget `id`'s place at another size (the sidebar lays its own out).
    fn resized_spot(&self, id: u32, now: Rect, w: f32, h: f32) -> Rect {
        let to = Rect::new(now.x, now.y, w, h);
        if self.in_sidebar(id) { to.clamp_into(&self.room()) } else { self.spot_for(id, now, to) }
    }

    /// Option `k` of widget `id` set to `v` ("" = its default). A face or size that changes its
    /// shape moves the icons under it out of the way, and can be undone.
    pub fn widget_set_opt(&mut self, id: u32, k: &str, v: &str) {
        self.widget_set_opts(id, &[(k, v)]);
    }

    /// Options of widget `id` set together (a place: its name, where it is and its time zone), as
    /// one change.
    pub fn widget_set_opts(&mut self, id: u32, opts: &[(&str, &str)]) {
        let Some(w) = self.widget_by_id(id).cloned() else { return };
        let opts: Vec<(&str, &str)> = opts.iter().copied().filter(|(k, v)| w.opt(k) != *v).collect();
        if opts.is_empty() {
            return;
        }
        let has = |n: &str| opts.iter().any(|(k, _)| *k == n);
        let (shape, glass) = (has("face"), ["blur", "bg", "material", "clear", "color"].iter().any(|k| has(k)));
        if let Some((_, value)) = opts.iter().find(|(k, _)| *k == "items") {
            self.tasks_changing(id, value);
        }
        let put = |w: &mut Widget| {
            for (k, v) in &opts {
                if v.is_empty() {
                    w.opts.remove(*k);
                } else {
                    w.opts.insert((*k).into(), (*v).into());
                }
            }
        };
        let mut after = w.clone();
        put(&mut after);
        let (dw, dh) = dims(&after);
        let to = if (dw, dh) != (w.rect.w, w.rect.h) { self.resized_spot(id, w.rect, dw, dh) } else { w.rect };
        let set = |l: &mut MonitorLayout| {
            if let Some(w) = l.widget_mut(id) {
                put(w);
                w.rect = to;
            }
        };
        if shape {
            self.change_layout(|l, _| set(l));
        } else {
            set(&mut self.layout);
            self.side_relayout();
            self.save_soon();
        }
        if glass {
            self.ensure_backdrops();
        }
        self.widget_changed();
    }

    /// Only how a widget shows changed (a task dragged, a note scrolled): drawn again, nothing
    /// asked for or told.
    pub(crate) fn widget_redraw(&mut self) {
        self.wid.gen += 1;
        self.invalidate();
    }

    /// Something about widget `id` changed: drawn again, its data asked for, Settings told.
    pub fn widget_changed(&mut self) {
        self.wid.gen += 1;
        self.widget_tick();
        if self.settings_open_request.is_some() && self.settings_sig() != self.settings_sent {
            self.send_settings(false, None);
        }
        self.invalidate();
    }

    pub fn widget_customize(&mut self, id: u32) {
        self.wid.focus = Some(id);
        self.settings_page = Some("widgets".into());
        self.send_settings(true, None);
        if self.in_sidebar(id) {
            self.side_hold();
        }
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
        let mut v = vec![json!({ "id": c("customize"), "text": deskboxes_i18n::t(l, deskboxes_i18n::S::WCustomizeWidget), "glyph": Self::SETTINGS_GLYPH })];
        let size = size_of(&w);
        let side = self.in_sidebar(id);
        // (In the sidebar: the sizes that fit in it.)
        let fits = |s: &str| !side || sidebar::side_fits(dims(&Widget { size: s.into(), ..w.clone() }).0);
        let sizes: Vec<Value> = [("s", deskboxes_i18n::t(l, deskboxes_i18n::S::WSmall)), ("m", deskboxes_i18n::t(l, deskboxes_i18n::S::WMedium)), ("l", deskboxes_i18n::t(l, deskboxes_i18n::S::WLarge))]
            .iter()
            .map(|(s, n)| json!({ "id": c(&format!("size.{s}")), "text": n, "radio": true, "checked": *s == size, "enabled": fits(s) }))
            .collect();
        v.push(json!({ "id": c("sizemenu"), "text": deskboxes_i18n::t(l, deskboxes_i18n::S::WSize), "glyph": "\u{E740}", "children": sizes }));
        v.push(json!({ "separator": true }));
        // (Hidden in privacy mode: nothing that shows or changes what it holds.)
        match if self.widget_hidden(&w) { "" } else { w.kind.as_str() } {
            "clock" => {
                let a = analog(&w);
                v.push(json!({ "id": c("face"), "text": if a { deskboxes_i18n::t(l, deskboxes_i18n::S::WDigitalClock) } else { deskboxes_i18n::t(l, deskboxes_i18n::S::WAnalogClock) }, "glyph": "\u{E823}" }));
                v.push(json!({ "id": c("seconds"), "text": deskboxes_i18n::t(l, deskboxes_i18n::S::WSeconds), "checkable": true, "checked": on(&w, "seconds", a) }));
            }
            "calendar" => {
                v.push(json!({ "id": c("addevent"), "text": deskboxes_i18n::t(l, deskboxes_i18n::S::WAddAnEvent), "glyph": "\u{E710}" }));
                v.push(json!({ "id": c("today"), "text": deskboxes_i18n::t(l, deskboxes_i18n::S::WGoToToday), "glyph": "\u{E8D1}" }));
            }
            "weather" => {
                v.push(json!({ "id": c("place"), "text": deskboxes_i18n::t(l, deskboxes_i18n::S::WChangeLocation), "glyph": "\u{E707}" }));
                v.push(json!({ "id": c("refresh"), "text": deskboxes_i18n::t(l, deskboxes_i18n::S::WRefresh), "glyph": "\u{E72C}" }));
            }
            "photos" => {
                v.push(json!({ "id": c("next"), "text": deskboxes_i18n::t(l, deskboxes_i18n::S::WNextPicture), "glyph": "\u{E893}" }));
                v.push(json!({ "id": c("open"), "text": deskboxes_i18n::t(l, deskboxes_i18n::S::WOpenThisPicture), "glyph": "\u{E8A7}" }));
                v.push(json!({ "id": c("folder"), "text": deskboxes_i18n::t(l, deskboxes_i18n::S::WChooseFolder), "glyph": "\u{ED25}" }));
            }
            "stocks" => {
                v.push(json!({ "id": c("symbols"), "text": deskboxes_i18n::t(l, deskboxes_i18n::S::WEditSymbols), "glyph": "\u{E70F}" }));
                v.push(json!({ "id": c("refresh"), "text": deskboxes_i18n::t(l, deskboxes_i18n::S::WRefresh), "glyph": "\u{E72C}" }));
            }
            "ai" | "github" => {
                v.push(json!({ "id": c("servicerefresh"), "text": self.widget_label("wRefresh"), "glyph": "\u{E72C}" }));
            }
            "bluetooth" => {
                let on = self.wid.bluetooth.now.power == bluetooth::Power::On;
                if self.wid.bluetooth.now.power != bluetooth::Power::Missing {
                    v.push(json!({ "id": c("btpower"), "text": self.widget_label(if on { "wBtPowerOff" } else { "wBtPowerOn" }), "glyph": "\u{E702}" }));
                }
                v.push(json!({ "id": c("btadd"), "text": self.widget_label("wBtAdd"), "glyph": "\u{E710}" }));
            }
            "clipboard" => {
                v.push(json!({ "id": c("clipmenu"), "text": self.widget_label("wClipShow"), "glyph": "\u{E71C}", "children": self.clip_show_menu(id) }));
                v.push(json!({ "id": c("clearclipboard"), "text": self.widget_label("wClearClipboard"), "glyph": "\u{E74D}" }));
            }
            "notes" => {
                v.push(json!({ "id": c("editnote"), "text": deskboxes_i18n::t(l, deskboxes_i18n::S::WEditNote), "glyph": "\u{E70F}" }));
                v.push(json!({ "id": c("copynote"), "text": deskboxes_i18n::t(l, deskboxes_i18n::S::WCopyNote), "glyph": "\u{E8C8}", "enabled": !w.opt("note").trim().is_empty() }));
            }
            "todo" => {
                let part = self.part_at(&w, self.widget_rect(&w), at);
                if self.todo_aim(&w, part) {
                    v.extend(self.todo_time_menu(&w, &c));
                    let (up, down) = self.todo_can_step(&w);
                    v.push(json!({ "id": c("taskup"), "text": deskboxes_i18n::t(l, deskboxes_i18n::S::WMoveUp), "glyph": "\u{E74A}", "enabled": up }));
                    v.push(json!({ "id": c("taskdown"), "text": deskboxes_i18n::t(l, deskboxes_i18n::S::WMoveDown), "glyph": "\u{E74B}", "enabled": down }));
                    v.push(json!({ "id": c("deltask"), "text": deskboxes_i18n::t(l, deskboxes_i18n::S::WDeleteTask), "glyph": "\u{E711}" }));
                }
                v.push(json!({ "id": c("addtask"), "text": deskboxes_i18n::t(l, deskboxes_i18n::S::WAddATask), "glyph": "\u{E710}" }));
                let any_done = notes::items(&w).iter().any(|t| t.done);
                v.push(json!({ "id": c("cleardone"), "text": deskboxes_i18n::t(l, deskboxes_i18n::S::WClearCompleted), "glyph": "\u{E894}", "enabled": any_done }));
                v.push(json!({ "id": c("hidedone"), "text": deskboxes_i18n::t(l, deskboxes_i18n::S::WHideCompleted), "checkable": true, "checked": on(&w, "hidedone", false) }));
            }
            "system" => {
                v.push(json!({ "id": c("taskmgr"), "text": deskboxes_i18n::t(l, deskboxes_i18n::S::WOpenTaskManager), "glyph": "\u{E9D9}" }));
            }
            "media" => {
                if let Some(n) = self.wid.media.now.as_ref() {
                    v.push(json!({ "id": c("mtoggle"), "text": if n.shows_playing() { deskboxes_i18n::t(l, deskboxes_i18n::S::WPause) } else { deskboxes_i18n::t(l, deskboxes_i18n::S::WPlay) }, "glyph": if n.shows_playing() { "\u{E769}" } else { "\u{E768}" }, "enabled": n.can_toggle }));
                    v.push(json!({ "id": c("mnext"), "text": deskboxes_i18n::t(l, deskboxes_i18n::S::WNext), "glyph": "\u{E893}", "enabled": n.can_next }));
                    v.push(json!({ "id": c("mprev"), "text": deskboxes_i18n::t(l, deskboxes_i18n::S::WPrevious), "glyph": "\u{E892}", "enabled": n.can_prev }));
                }
            }
            _ => {}
        }
        v.push(json!({ "separator": true }));
        if side {
            v.push(json!({ "id": c("todesk"), "text": deskboxes_i18n::t(l, deskboxes_i18n::S::WMoveToTheDesktop), "glyph": "\u{E8A9}" }));
        } else {
            v.push(json!({ "id": c("toside"), "text": deskboxes_i18n::t(l, deskboxes_i18n::S::WMoveToTheSidebar), "glyph": "\u{E8A0}" }));
        }
        if self.pages_on() && !side {
            let ch: Vec<Value> = pg::ids(&self.layout).into_iter().filter(|p| *p != self.layout.page).map(|p| json!({ "id": format!("dbx.w.topage.{p}:{id}"), "text": self.page_title(p) })).collect();
            if !ch.is_empty() {
                v.push(json!({ "id": c("pagemenu"), "text": deskboxes_i18n::t(l, deskboxes_i18n::S::MoveToPage), "glyph": crate::pages::PAGES_GLYPH, "children": ch }));
            }
        }
        if !side {
            if self.settings.hide.double_click && self.settings.hide.widgets {
                v.push(json!({ "id": c("stayvisible"), "text": deskboxes_i18n::t(l, deskboxes_i18n::S::StayVisible), "checkable": true, "checked": w.stays_visible() }));
            }
            v.push(json!({ "id": c("lock"), "text": deskboxes_i18n::t(l, deskboxes_i18n::S::LockInPlace), "glyph": "\u{E72E}", "checkable": true, "checked": w.locked, "enabled": !self.settings.lock_all }));
        }
        v.push(json!({ "separator": true }));
        v.push(json!({ "id": c("remove"), "text": deskboxes_i18n::t(l, deskboxes_i18n::S::WRemoveWidget), "glyph": "\u{E74D}" }));
        self.pages.menu_own = Some(v);
        self.show_menu(Hit::Empty, at, false, None);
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
        if self.widget_hidden(&w) && !matches!(what, "customize" | "remove" | "toside" | "todesk" | "lock" | "stayvisible") && !what.starts_with("size.") && !what.starts_with("topage.") {
            return;
        }
        match what {
            "customize" | "symbols" | "place" => self.widget_customize(id),
            "remove" => self.remove_widget(id),
            "toside" => self.widget_to_sidebar(id, true),
            "todesk" => self.widget_to_sidebar(id, false),
            "lock" => {
                let to = !w.locked;
                self.change_layout(|l, _| {
                    if let Some(w) = l.widget_mut(id) {
                        w.locked = to;
                    }
                });
                self.widget_changed();
            }
            "stayvisible" if !self.in_sidebar(id) => self.widget_set_opt(id, "stayVisible", if w.stays_visible() { "" } else { "1" }),
            "face" => self.widget_set_opt(id, "face", if analog(&w) { "" } else { "analog" }),
            "seconds" => {
                let v = if on(&w, "seconds", analog(&w)) { "0" } else { "1" };
                self.widget_set_opt(id, "seconds", v);
            }
            "addevent" => {
                let n = data::now_in("");
                self.calendar_add_event(id, &cal::fmt_date(n.y, n.mo, n.d));
            }
            "today" => self.calendar_today(id),
            "refresh" => {
                for f in self.wid.weather.values_mut() {
                    f.asked = None;
                }
                for f in self.wid.quotes.values_mut() {
                    f.asked = None;
                }
                self.widget_changed();
            }
            "servicerefresh" if w.kind == "ai" => self.ai_click(&w, Part::Tool(2)),
            "btpower" => self.wid.bluetooth.ask(bluetooth::Do::Radio(self.wid.bluetooth.now.power != bluetooth::Power::On)),
            "btadd" => data::open_file(std::path::Path::new("ms-settings:bluetooth")),
            "servicerefresh" if w.kind == "github" => self.github_click(&w, Part::Tool(0)),
            "clearclipboard" if w.kind == "clipboard" => self.clip_click(id, Part::Tool(0)),
            s if s.starts_with("clip.") => self.clip_show_picked(id, &s[5..]),
            "next" => self.photos_step(id, 1),
            "open" => {
                if let Some((p, _)) = self.wid.photos.get(&(self.cur, id)).and_then(|s| s.cur.as_ref()) {
                    data::open_file(p);
                }
            }
            "folder" => self.widget_pick_folder(id),
            "editnote" => self.note_edit(id),
            "copynote" => self.note_copy(id),
            "addtask" => self.todo_add(id),
            "deltask" => self.todo_remove(id),
            s if s.starts_with("remind.") => self.todo_remind(id, &s[7..]),
            s if s.starts_with("repeat.") => self.todo_repeat(id, &s[7..]),
            "taskup" => self.todo_step(id, true),
            "taskdown" => self.todo_step(id, false),
            "cleardone" => self.todo_clear_done(id),
            "hidedone" => {
                let v = if on(&w, "hidedone", false) { "" } else { "1" };
                self.widget_set_opt(id, "hidedone", v);
            }
            "taskmgr" => system::task_manager(),
            "mtoggle" => self.media_click(Part::Play),
            "mnext" => self.media_click(Part::Next),
            "mprev" => self.media_click(Part::Prev),
            s if s.starts_with("size.") => self.widget_resize(id, &s[5..]),
            s if s.starts_with("topage.") => {
                if let Ok(to) = s[7..].parse::<u32>() {
                    self.change_layout(|l, g| {
                        pg::move_widget_to_page(l, id, to, g);
                    });
                    self.widget_changed();
                }
            }
            _ => {}
        }
    }

    // ---------------------------------------------------------------- time and data

    /// Something about the widgets changed: what is due, and everything drawn.
    pub fn widget_tick(&mut self) {
        self.widget_due_all(true);
        self.invalidate();
    }

    /// At the start of a fade or slide the widgets coming into view still count as hidden.
    /// Check once at the end, even if the last visible clock stopped the per-second timer.
    pub fn widgets_after_motion(&self, seconds: f32) {
        unsafe {
            windows::Win32::UI::WindowsAndMessaging::SetTimer(Some(self.msg_hwnd), T_WIDGET_VISIBILITY, (seconds * 1000.0) as u32 + 20, None);
        }
    }

    /// Windows came or went over the desktop: what moves is seen now, or not any more.
    pub fn widgets_look(&mut self) {
        if self.widgets_live() || !self.wid.unseen.is_empty() {
            self.widget_timer(true);
        }
    }

    /// Whether a widget that always moves (a sky, a slow zoom) can be seen.
    pub fn widgets_live(&self) -> bool {
        !self.wid.live_frames.is_empty()
    }

    /// `T_WIDGET`: what is due; only the widgets the time moved on for are drawn again.
    pub fn widget_timer(&mut self, visibility_changed: bool) {
        self.widget_due_all(visibility_changed);
        if !self.wid.damage.is_empty() {
            crate::anim::request_widgets();
        }
    }

    /// Fetch what is due, show the next pictures, note what the time moved on (`damage`); again
    /// when the next of those is due (the next second or minute at most). `all`: something
    /// changed, not just the time (between two seconds, only moving pictures go on otherwise).
    fn widget_due_all(&mut self, all: bool) {
        let n = data::now_in("");
        // (Another time, not a later one: Windows' clock can be set back.)
        let at = n.day() * 86_400 + (n.h * 3600 + n.mi * 60 + n.s) as i64;
        let (minute, second) = (at.div_euclid(60) != self.wid.drawn_at.div_euclid(60), at != self.wid.drawn_at);
        self.wid.drawn_at = at;
        let now = crate::beat::now();
        // (The song's seconds, not the PC's: its time was drawn up to one late.)
        let song = self.media_second().map(|s| s.0);
        let song_second = std::mem::replace(&mut self.wid.media.second, song) != song;
        // Service demand includes off-page widgets and is identical for every screen.
        let mut services = WidgetServices::default();
        for w in self.layout.widgets.iter().chain(&self.layout.sidebar.widgets).chain(self.layout.parked.values().flat_map(|p| &p.widgets)) {
            services.add(w);
        }
        let (mut any, mut secs, mut media, mut sings) = (false, false, false, false);
        let mut photo_due: Option<Instant> = None;
        let mut live_frames = std::collections::HashSet::new();
        let mut visit = |a: &mut App| {
            if all || second || a.photos_next().is_some_and(|t| now >= t) {
                a.widget_due();
                a.forget_gone_widgets();
            }
            any |= a.shown_widgets().next().is_some();
            media |= a.shown_widgets().any(|w| w.kind == "media");
            let drawn: std::collections::HashSet<u32> = a.drawn_widgets().map(|w| w.id).collect();
            // Keep time and services current while covered, but do not repaint hidden
            // seconds, system meters or playback progress. Visibility changes dirty them below.
            let running = a.media_running();
            let each: Vec<u32> = a.shown_widgets().filter(|w| drawn.contains(&w.id)).filter(|w| {
                (w.kind == "clock" && on(w, "seconds", analog(w))) || w.kind == "system" || (running && w.kind == "media" && on(w, "progress", true))
            }).map(|w| w.id).collect();
            // Whether they, and a clock moving with each second, can be seen: each second.
            if all || second {
                // (What always moves: a sky, a photo that zooms slowly.)
                let lives: Vec<_> = a.shown_widgets().filter(|w| a.weather_lives(w) || w.kind == "photos" && w.opt("transition") == "kenburns" && a.moves(w)).map(|w| w.id).collect();
                secs |= !lives.is_empty();
                let look: Vec<(u32, Rect)> = a
                    .shown_widgets()
                    .filter(|w| drawn.contains(&w.id) && (lives.contains(&w.id) || each.contains(&w.id)))
                    .map(|w| (w.id, a.widget_rect(w)))
                    .collect();
                let unseen = a.unseen_of(&look);
                if a.surf.is_some() {
                    live_frames.extend(lives.into_iter().filter(|id| drawn.contains(id) && !unseen.contains(id)).map(|id| (a.cur, id)));
                }
                let cur = a.cur;
                let mut prev_unseen: std::collections::HashSet<u32> = std::collections::HashSet::new();
                a.wid.unseen.retain(|&(s, id)| {
                    if s == cur {
                        prev_unseen.insert(id);
                        unseen.contains(&id)
                    } else {
                        true
                    }
                });
                for &id in &unseen {
                    a.wid.unseen.insert((cur, id));
                }
                for (id, _) in look {
                    if prev_unseen.contains(&id) != unseen.contains(&id) {
                        a.wid.damage.insert(id);
                    }
                }
            }
            let cur = a.cur;
            // (How busy the PC is is noted whether it is drawn or not.)
            let playing: Vec<u32> = a.shown_widgets().filter(|w| w.kind == "media" && each.contains(&w.id)).map(|w| w.id).collect();
            sings |= !playing.is_empty();
            secs |= each.len() > playing.len() || a.shown_widgets().any(|w| w.kind == "system");
            let turned = |id: &u32| if playing.contains(id) { song_second } else { second };
            let due: Vec<u32> = each.into_iter().filter(|id| turned(id) && !a.wid.unseen.contains(&(cur, *id))).collect();
            a.wid.damage.extend(due);
            if minute {
                let timed: Vec<_> = a.shown_widgets().filter(|w| minute_dependent(w)).map(|w| w.id).collect();
                a.wid.damage.extend(timed);
            }
            photo_due = [photo_due, a.photos_next()].into_iter().flatten().min();
        };
        if self.multi_screen() {
            self.for_each_screen(&mut visit);
        } else {
            visit(self);
        }
        if all || second {
            for &(_, id) in self.wid.live_frames.symmetric_difference(&live_frames) {
                self.wid.damage.insert(id);
            }
            self.wid.live_frames = live_frames;
        }
        secs |= self.widgets_live() || !self.wid.unseen.is_empty();
        secs |= media::watch(media);
        let service_due = [self.widget_services(services, now), self.todo_reminders(), self.lyrics_tick(now)].into_iter().flatten().min();
        self.wid.anims.borrow_mut().retain(|_, a| a.running(now));
        if self.wid.edit_exit.as_ref().is_some_and(|e| self.anim_t(e.id, "edit_exit") >= 1.0) {
            self.wid.edit_exit = None;
        }
        self.media_release_previous();
        self.release_faded_photos(now);
        self.wid.flash.retain(|_, (t0, _)| t0.gone() < FLASH_S);
        // (The desktop behind the boxes above windows: its clocks go on by the minute.)
        if minute && self.is_above() {
            self.redraw_still();
        }
        if !any && service_due.is_none() {
            self.wid.damage.clear();
            // (Left running, it would come at the last widget's pace for good.)
            unsafe {
                let _ = windows::Win32::UI::WindowsAndMessaging::KillTimer(Some(self.msg_hwnd), T_WIDGET);
            }
            return;
        }
        // The next tick: the next second (a clock with seconds), else the next minute; a
        // picture due sooner sooner.
        let mut ms = if secs || n.s >= 60 { 1000 - n.ms as u64 + 5 } else { (60 - n.s as u64) * 1000 - n.ms as u64 + 20 };
        if let Some(t) = photo_due {
            ms = ms.min(t.saturating_duration_since(now).as_millis() as u64 + 10);
        }
        if let Some((_, left)) = self.media_second().filter(|_| sings) {
            ms = ms.min(left + 5);
        }
        if let Some(t) = service_due {
            ms = ms.min(t.saturating_duration_since(now).as_millis() as u64 + 10);
        }
        unsafe {
            windows::Win32::UI::WindowsAndMessaging::SetTimer(Some(self.msg_hwnd), T_WIDGET, ms.clamp(30, 60_000) as u32, None);
        }
    }

    /// Which of this screen's widgets (and where they are) nobody can see.
    fn unseen_of(&self, at: &[(u32, Rect)]) -> std::collections::HashSet<u32> {
        if at.is_empty() || self.args.watched {
            return Default::default();
        }
        if crate::seen::unseen(self.hwnd) {
            return at.iter().map(|(id, _)| *id).collect();
        }
        // (Boxes above windows: nothing covers them.)
        let covers = if self.is_above() { vec![] } else { crate::seen::covers(self.hwnd) };
        let px = |r: &Rect| {
            let ((l, t), (r, b)) = (self.to_screen(Pt { x: r.x, y: r.y }), self.to_screen(Pt { x: r.right(), y: r.bottom() }));
            windows::Win32::Foundation::RECT { left: l, top: t, right: r, bottom: b }
        };
        at.iter().filter(|(_, r)| crate::seen::hidden(px(r), &covers)).map(|(id, _)| *id).collect()
    }

    /// The graphics device is gone: pictures and command lists made with it go (the pictures are
    /// read again).
    pub fn widgets_forget_device(&mut self) {
        let s = &mut self.wid;
        s.shadows.get_mut().clear();
        *s.shapes.get_mut() = None;
        *s.weather_clouds.get_mut() = Default::default();
        *s.weather_exposure.get_mut() = Default::default();
        *s.weather_snow.get_mut() = Default::default();
        *s.weather_moon.get_mut() = None;
        s.weather_icons.get_mut().clear();
        s.ai_logos.get_mut().clear();
        if let Some(Some(a)) = s.weather_art.get() {
            a.forget_pictures();
        }
        *s.weather_drops.get_mut() = Default::default();
        *s.weather_rivulets.get_mut() = Default::default();
        *s.weather_wet_panes.get_mut() = Default::default();
        *s.weather_rain_layers.get_mut() = Default::default();
        *s.weather_letters.get_mut() = Default::default();
        s.failed.get_mut().clear();
        for p in s.photos.values_mut() {
            p.cur = None;
            p.prev = None;
            p.next_at = None;
        }
        self.media_forget_device();
        self.wid.clip.forget_device();
        self.wid.screentime.forget_device();
        self.panes_forget_device();
    }

    /// What is kept for widgets that are gone (removed, or on a screen that is) goes too.
    fn forget_gone_widgets(&mut self) {
        // (Once for all screens.)
        if self.cur != 0 {
            return;
        }
        let l = &self.layout;
        let widgets = l.widgets.iter().chain(&l.sidebar.widgets).chain(l.parked.values().flat_map(|p| &p.widgets));
        let has_weather = widgets.clone().any(|w| w.kind == "weather");
        let has_media = widgets.clone().any(|w| w.kind == "media");
        let ids: std::collections::HashSet<u32> = widgets.map(|w| w.id).collect();
        let screens = self.screens.len().max(1);
        let s = &mut self.wid;
        if !has_media {
            s.media = Default::default();
        }
        if !has_weather {
            *s.weather_clouds.get_mut() = Default::default();
            *s.weather_snow.get_mut() = Default::default();
            *s.weather_moon.get_mut() = None;
            s.weather_icons.get_mut().clear();
            *s.weather_drops.get_mut() = Default::default();
            *s.weather_rivulets.get_mut() = Default::default();
            *s.weather_wet_panes.get_mut() = Default::default();
            *s.weather_rain_layers.get_mut() = Default::default();
            *s.weather_letters.get_mut() = Default::default();
        }
        s.photos.retain(|(k, id), _| *k < screens && ids.contains(id));

        s.shadows.get_mut().retain(|(k, id), _| *k < screens && ids.contains(id));
        s.weather_exposure.get_mut().retain(|id, _| ids.contains(id));
        s.note_lays.get_mut().retain(|id, _| ids.contains(id));
        s.shown.get_mut().retain(|id, _| ids.contains(&(id & !clock::TAIL)));
        s.cal.retain(|id, _| ids.contains(id));
        s.cal_pick.retain(|id, _| ids.contains(id));
        s.cal_row.retain(|id, _| ids.contains(id));
        s.cal_anim.retain(|id, _| ids.contains(id));
        s.scroll.retain(|id, _| ids.contains(id));
        s.feedback.retain(|id, _| ids.contains(id));
        s.unseen.retain(|(k, id)| *k < screens && ids.contains(id));
    }

    /// Called after drawing and on timer ticks (including while the desktop is covered).
    pub(crate) fn release_faded_photos(&mut self, now: Instant) {
        for p in self.wid.photos.values_mut() {
            if p.prev.is_some() && p.shown_at.is_some_and(|t| now.saturating_duration_since(t).as_secs_f32() >= photos::FADE_S) {
                p.prev = None;
            }
        }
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
            self.invalidate();
        }
        self.system_due();
        let widgets: Vec<Widget> = self.shown_widgets().filter(|w| matches!(w.kind.as_str(), "weather" | "stocks" | "photos")).cloned().collect();
        if widgets.iter().any(|w| matches!(w.kind.as_str(), "weather" | "stocks")) {
            data::watch_network();
        }
        let now = crate::beat::now();
        for w in &widgets {
            match w.kind.as_str() {
                "weather" => {
                    let Some((key, lat, lon, f)) = self.weather_key(w) else { continue };
                    let src = &self.settings.sources;
                    let (from, ok_every) = (sources::WeatherFrom::of(src), sources::WeatherFrom::every(src));
                    match from {
                        Err(msg) => {
                            let e = self.wid.weather.entry(key).or_default();
                            e.busy = false;
                            e.err = Some(msg);
                            e.asked = Some(now);
                        }
                        Ok(from) => {
                            let need = {
                                let e = self.wid.weather.entry(key.clone()).or_default();
                                // Every 20 minutes (MET Norway's 30; 5 after a failure).
                                let every = if e.got.is_some() && e.err.is_none() { ok_every } else { 5 * 60 };
                                !e.busy && e.asked.map(|t| now.duration_since(t).as_secs() >= every).unwrap_or(true)
                            };
                            if need {
                                self.wid.fetch_gen += 1;
                                let gen = self.wid.fetch_gen;
                                let e = self.wid.weather.entry(key.clone()).or_default();
                                e.busy = true;
                                e.asked = Some(now);
                                e.gen = gen;
                                data::fetch_weather(key, gen, from, lat, lon, f, w.opt("tz").to_string(), self.lang.code());
                            }
                        }
                    }
                }
                "stocks" => {
                    // (No source chosen, or its key not given: nothing is asked.)
                    let from = sources::StocksFrom::of(&self.settings.sources);
                    let syms = stocks::symbols(w, &self.settings.sources);
                    if syms.is_empty() || !from.ready() {
                        continue;
                    }
                    let key = self.quotes_key(w);
                    let need = {
                        let e = self.wid.quotes.entry(key.clone()).or_default();
                        let live = e.got.as_ref().map(|q| q.iter().any(|x| x.live)).unwrap_or(false);
                        // (A key turned away: asked again only when it changes.)
                        let refused = e.err.as_deref().map(sources::key_refused).unwrap_or(false);
                        let every = if e.err.is_some() && !refused { 5 * 60 } else { from.every(live) };
                        !e.busy && !refused && e.asked.map(|t| now.duration_since(t).as_secs() >= every).unwrap_or(true)
                    };
                    if need {
                        self.wid.fetch_gen += 1;
                        let gen = self.wid.fetch_gen;
                        let e = self.wid.quotes.entry(key.clone()).or_default();
                        e.busy = true;
                        e.asked = Some(now);
                        e.gen = gen;
                        data::fetch_quotes(key, gen, from, syms);
                    }
                }
                "photos" => self.photos_due(w),
                _ => {}
            }
        }
    }

    pub fn widget_got(&mut self, g: Got) {
        let changed = match g {
            Got::Online => {
                // (Only what failed: what was fetched keeps its own pace.)
                let mut any = false;
                for e in self.wid.weather.values_mut().filter(|e| e.err.is_some() && !e.busy) {
                    e.asked = None;
                    any = true;
                }
                for e in self.wid.quotes.values_mut().filter(|e| e.err.as_deref().is_some_and(|x| !sources::key_refused(x)) && !e.busy) {
                    e.asked = None;
                    any = true;
                }
                if any {
                    log::info!("online again: widgets asked again");
                    self.widget_due_all(true);
                }
                return;
            }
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
            Got::Weather { key, gen, res } => {
                let Some(e) = self.wid.weather.get_mut(&key).filter(|e| e.gen == gen) else { return };
                e.busy = false;
                match res {
                    Ok(w) => {
                        e.got = Some(w);
                        e.at = sources::now_ms() as u64;
                        e.err = None;
                        // (New weather: the forecast comes in again, on any screen.)
                        let ids: Vec<u32> = self
                            .layout
                            .widgets
                            .iter()
                            .chain(self.layout.sidebar.widgets.iter())
                            .chain(self.layout.parked.values().flat_map(|p| p.widgets.iter()))
                            .filter(|w| w.kind == "weather" && self.moves(w) && self.weather_key(w).map(|k| k.0).as_deref() == Some(key.as_str()))
                            .map(|w| w.id)
                            .collect();
                        for id in ids {
                            self.reply_animation(id, "forecast", crate::pace::SCREEN);
                        }
                        self.widget_due_all(true);
                    }
                    Err(x) => e.err = Some(x),
                }
                WidgetUpdate::Forecast(key)
            }
            Got::Quotes { key, gen, partial, res } => {
                let Some(e) = self.wid.quotes.get_mut(&key).filter(|e| e.gen == gen) else { return };
                if !partial {
                    e.busy = false;
                }
                let first = e.got.is_none();
                match res {
                    Ok(q) => {
                        let now = crate::beat::now();
                        for n in &q {
                            if let Some(o) = e.got.as_ref().and_then(|v| v.iter().find(|o| o.symbol == n.symbol)).filter(|o| (o.price - n.price).abs() > 1e-9) {
                                self.wid.flash.insert(n.symbol.clone(), (now, n.price > o.price));
                            }
                        }
                        e.got = Some(q);
                        e.at = sources::now_ms() as u64;
                        e.err = None;
                        if first {
                            let ids: Vec<u32> = self
                                .layout
                                .widgets
                                .iter()
                                .chain(self.layout.sidebar.widgets.iter())
                                .chain(self.layout.parked.values().flat_map(|p| p.widgets.iter()))
                                .filter(|w| w.kind == "stocks" && self.moves(w) && self.quotes_key(w) == key)
                                .map(|w| w.id)
                                .collect();
                            for id in ids {
                                self.reply_animation(id, "chart", stocks::DRAW_S);
                            }
                        }
                        self.widget_due_all(true);
                    }
                    Err(x) => e.err = Some(x),
                }
                // Quote flashes are shared by symbol across different watch lists.
                WidgetUpdate::Kind("stocks")
            }
            Got::PhotoList { id, gen, files } => {
                self.photos_listed(id, gen, files);
                WidgetUpdate::Photo(id)
            }
            Got::Photo { id, gen, path, px, fill, img } => {
                self.photo_decoded(id, gen, path, px, fill, img);
                WidgetUpdate::Photo(id)
            }
            Got::Media { now, art } => {
                self.media_got(now, art);
                WidgetUpdate::Kind("media")
            }
            Got::Lyrics(key, words, all) => {
                self.lyrics_got(key, words, all);
                WidgetUpdate::Kind("media")
            }
            Got::Ai(result) => {
                let found = self.wid.ai.found();
                self.wid.ai.got(result);
                if found != self.wid.ai.found() {
                    self.widget_changed();
                    return;
                }
                self.widget_due_all(false);
                WidgetUpdate::Kind("ai")
            }
            Got::Controls(gen, snapshot) => {
                let was = self.wid.controls.percents();
                if !self.wid.controls.got(gen, snapshot) { return; }
                self.controls_follow(was);
                WidgetUpdate::Kind("controls")
            }
            Got::Clipboard(gen, snapshot) => {
                let copied = self.wid.clip.copied();
                let ids: Vec<u32> = if crate::pages::windows_animates() { self.shown_widgets().filter(|w| w.kind == "clipboard").map(|w| w.id).collect() } else { vec![] };
                let was: Vec<_> = ids.into_iter().map(|id| (id, self.clip_rows_now(id))).collect();
                let order = |a: &App| a.wid.clip.order();
                let before = order(self);
                if !self.wid.clip.got(gen, snapshot) { return; }
                // (One came, went or was pinned: the others move, as they do while searching.)
                if !before.is_empty() && order(self) != before {
                    for (id, from) in was {
                        self.clip_rows_from(id, from);
                    }
                }
                if self.wid.clip.copied() > copied {
                    self.clip_copied();
                }
                self.quick_changed();
                WidgetUpdate::Kind("clipboard")
            }
            Got::Screentime(gen, snapshot) => {
                if !self.wid.screentime.got(gen, snapshot) { return; }
                WidgetUpdate::Kind("screentime")
            }
            Got::Github(gen, snapshot) => {
                self.wid.github.got(gen, snapshot);
                self.widget_due_all(false);
                WidgetUpdate::Kind("github")
            }
            Got::GithubToken(gen, token) => return self.github_token_got(gen, token),
            Got::Bluetooth(gen, s) => {
                if !self.bluetooth_got(gen, s) { return; }
                WidgetUpdate::Kind("bluetooth")
            }
        };
        self.damage_reply(changed);
    }

    fn damage_reply(&mut self, changed: WidgetUpdate) {
        // Invalidate cached drawings on parked pages too, without waking a hidden page.
        // Widget IDs are unique across screens. A slide or drag already requests a full frame.
        let mut damage = std::collections::BTreeSet::new();
        let mut shadows = self.wid.shadows.borrow_mut();
        visit_widget_pages(&self.layout, self.multi_screen(), |w, shown| {
            let affected = match &changed {
                WidgetUpdate::Kind(kind) => w.kind == *kind,
                WidgetUpdate::Photo(id) => w.id == *id,
                WidgetUpdate::Forecast(key) => w.kind == "weather" && self.weather_key(w).is_some_and(|k| k.0 == *key),
            };
            if affected {
                for screen in 0..self.screens.len().max(1) { shadows.remove(&(screen, w.id)); }
                if shown { damage.insert(w.id); }
            }
        });
        self.wid.damage.extend(damage);
        // Rescheduling a service can also have advanced an unrelated clock or animation.
        if !self.wid.damage.is_empty() { crate::anim::request_widgets(); }
    }

    // ---------------------------------------------------------------- Settings

    pub fn widgets_sig(&self) -> String {
        serde_json::to_string(&(&self.layout.widgets, &self.layout.sidebar, &self.settings.widget_icons, self.settings.widget_accent_glass, self.settings.widget_match_boxes, &self.settings.calendar, &self.settings.sources, &self.settings.quick_paste, !self.settings.github_token.is_empty(), self.wid.github.token_failed, self.wid.ai.found(), self.sys_cards_sig(), self.wid.bluetooth.now.devices.iter().map(|d| (&d.id, &d.name)).collect::<std::collections::BTreeSet<_>>())).unwrap_or_default()
    }

    /// The graphics cards a System monitor can show, for Settings.
    fn sys_cards_sig(&self) -> Option<Vec<system::gpu::Card>> {
        self.layout.widgets.iter().chain(&self.layout.sidebar.widgets).any(|w| w.kind == "system").then(|| self.wid.sys.cards())
    }

    /// The widgets page's data: the page's widgets with what they show now.
    pub fn widgets_json(&mut self) -> Value {
        let list: Vec<Value> = self
            .layout
            .widgets
            .iter()
            .chain(self.layout.sidebar.widgets.iter())
            .map(|w| {
                // (Until changed here, its glass is the shared widget default.)
                let style = match bg_of(w) {
                    Bg::Glass => json!({ "color": w.opt("color"), "opacity": w.opt("opacity").parse::<f32>().unwrap_or(0.6), "blur": w.opt("blur").parse::<f32>().unwrap_or(60.0) }),
                    _ => {
                        let st = self.settings.widget_style();
                        json!({ "color": hex_of(st), "opacity": st.opacity, "blur": st.blur })
                    }
                };
                let (left, has_done) = notes::task_summary(w);
                // A scheme can replace a sidebar widget's glass with a solid panel,
                // or use dark lettering that has no floating text shadow.
                let sidebar = self.in_sidebar(w.id).then(|| self.look(w));
                let folder = if w.opt("folder").is_empty() { data::pictures_dir().display().to_string() } else { w.opt("folder").to_string() };
                let glass = surface_of(w, &self.settings);
                let clear = if bg_of(w) == Bg::Glass { own_clear(w) } else { self.settings.widget_style().clear };
                json!({
                    "material": glass.name(),
                    "clear": clear.unwrap_or(glass.usual_clear()), "clearDef": glass.usual_clear(), "clearSet": clear.is_some(),
                    "id": w.id, "kind": w.kind, "size": size_of(w), "locked": w.locked, "background": bg_of(w) != Bg::None,
                    "customBackground": bg_of(w) == Bg::Glass || notes::paper(w).is_some(),
                    "inSidebar": sidebar.is_some(),
                    "canBlur": sidebar.as_ref().is_none_or(|look| look.panel.is_none()),
                    "onSide": sidebar.as_ref().is_some_and(|look| look.ground == Ground::Card),
                    "canShadow": sidebar.as_ref().is_none_or(|look| look.bg != Bg::None || !look.light || w.kind == "photos"),
                    "opts": w.opts,
                    "aiClaude": ai::Service::Claude.wanted(w),
                    "aiCodex": ai::Service::Codex.wanted(w),
                    "aiAntigravity": ai::Service::Antigravity.wanted(w),
                    "aiClaudeFound": self.wid.ai.found()[0],
                    "aiCodexFound": self.wid.ai.found()[1],
                    "aiAntigravityFound": self.wid.ai.found()[2],
                    "btDevices": if w.kind == "bluetooth" { self.wid.bluetooth.now.devices.iter().map(|d| json!({ "id": d.id, "name": d.name })).collect() } else { vec![] },
                    "githubTokenSet": !self.settings.github_token.is_empty(),
                    "githubTokenFailed": self.wid.github.token_failed,
                    "contributions": if w.kind == "github" { github::settings(w, self.scale) } else { Value::Null },
                    "face": if analog(w) { "analog" } else { "digital" },
                    "seconds": on(w, "seconds", analog(w)),
                    "date": on(w, "date", true),
                    "numbers": on(w, "numbers", false),
                    "sky": weather::colors(w),
                    "art": w.kind == "weather" && self.weather_art().is_some(),
                    "detail": weather::detail(w),
                    "shuffle": on(w, "shuffle", true),
                    "sub": on(w, "sub", true),
                    "caption": on(w, "caption", false),
                    "shadow": on(w, "shadow", true),
                    "anim": on(w, "anim", true),
                    "effects": on(w, "effects", true),
                    "weeks": on(w, "weeks", false),
                    "redDays": on(w, "red", false),
                    "sys": self.sys_json(w),
                    "art": on(w, "art", true),
                    "progress": on(w, "progress", true),
                    "hidedone": on(w, "hidedone", false),
                    "stamp": on(w, "stamp", false),
                    "notePlain": notefmt::plain(w.opt("note")),
                    "count": on(w, "count", true),
                    "appname": on(w, "appname", true),
                    "artradius": media::cover_radius(w),
                    "artradiusDef": media::cover_radius_auto(w),
                    "artist": on(w, "artist", true),
                    "timestamps": media::show_times(w),
                    "lyrics": on(w, "lyrics", false),
                    "lyricswords": media::lyrics::by_word(w),
                    "artaccent": on(w, "artaccent", true),
                    "artblur": media::num_blur(w),
                    "artblurDef": media::BLUR,
                    "artstrength": media::strength(w),
                    "artstrengthDef": media::STRENGTH,
                    "buttonscale": media::button_scale(w),
                    "buttonscaleDef": media::BUTTON_SCALE,
                    "fsize": notes::note_size(w),
                    "fsizeDef": notes::note_base_size(w),
                    "left": left, "hasDone": has_done,
                    "units": weather::units(w),
                    "folder": folder,
                    "symbols": stocks::symbols(w, &self.settings.sources).join(", "),
                    "style": style,
                })
            })
            .collect();
        let events: Vec<Value> = self.settings.calendar.events.iter().map(|e| json!({ "date": e.date, "time": e.time, "title": e.title, "yearly": e.yearly, "repeat": e.repeat })).collect();
        json!({
            "list": list,
            "sidebar": self.side_json(),
            "accentGlass": self.settings.widget_accent_glass,
            "matchBoxes": self.settings.widget_match_boxes,
            "iconColor": self.settings.widget_icons,
            "material": self.settings.widget_surface().name(),
            "clear": self.settings.widget_style().clear.unwrap_or(self.settings.widget_surface().usual_clear()), "clearDef": self.settings.widget_surface().usual_clear(), "clearSet": self.settings.widget_style().clear.is_some(),
            "radius": self.settings.widget_radius(),
            "default": { "color": hex_of(self.settings.widget_style()), "opacity": self.settings.widget_style().opacity, "blur": self.settings.widget_style().blur },
            "focus": self.wid.focus.take(),
            "eventDate": self.wid.event_date.take(),
            "focusSources": std::mem::take(&mut self.wid.focus_sources),
            "calendar": { "holidays": self.settings.calendar.holidays, "region": data::country(), "events": events },
            "sources": self.sources_json(),
            "quickPaste": self.settings.quick_paste,
            "quickPasteOk": self.quick_hotkey_ok,
            "clipKeep": self.settings.clip_keep,
        })
    }

    pub fn apply_widget_secret(&mut self, key: &str, id: u32, val: &Value) {
        if key == "githubToken" && self.widget_by_id(id).is_some_and(|w| w.kind == "github") {
            if let Some(token) = val.as_str().map(str::trim).filter(|s| !s.is_empty()) {
                self.github_set_token(token);
            }
        }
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
            "iconColor" => {
                self.settings.widget_icons = s;
                self.save_settings_soon();
                self.widget_redraw();
            }
            "theme" => self.widget_own_style(id, &s),
            "wxstyle" => self.weather_own_style(id, &s),
            "matchBoxes" => {
                self.settings.widget_match_boxes = s == "1";
                crate::app::set_look_metrics(&self.settings);
                self.save_settings_soon();
                self.widget_redraw();
                if self.multi_screen() {
                    self.for_each_screen(|a| a.ensure_backdrops());
                } else {
                    self.ensure_backdrops();
                }
                self.send_settings(false, None);
            }
            // Every widget without glass of its own.
            "defaultMaterial" | "defaultClear" => {
                let made = self.settings.widget_surface();
                let Some(d) = self.settings.widget_defaults.as_mut() else { return };
                if key == "defaultClear" {
                    d.style.clear = made.chosen_clear(val.as_f64());
                } else {
                    // (The numbers stay as they are, for when it is their turn again.)
                    let Some(to) = Surface::named(&s) else { return };
                    d.surface = to.name().into();
                    d.style.clear = None;
                }
                self.save_settings_soon();
                self.widget_redraw();
                if self.multi_screen() {
                    self.for_each_screen(|a| a.ensure_backdrops());
                } else {
                    self.ensure_backdrops();
                }
                self.send_settings(false, None);
            }
            "accentGlass" => {
                self.settings.widget_accent_glass = s == "1";
                self.save_settings_soon();
                self.widget_redraw();
                self.send_settings(false, None);
            }
            "quickPaste" => {
                self.settings.quick_paste = s;
                self.register_quick_hotkey();
                self.save_settings_soon();
                self.widget_tick();
                self.send_settings(false, None);
            }
            "clipKeep" => {
                self.settings.clip_keep = s;
                self.save_settings_soon();
                self.widget_tick();
                self.send_settings(false, None);
            }
            "add" => self.add_widget(&s, None),
            "remove" => self.remove_widget(id),
            "size" => self.widget_resize(id, &s),
            "toSidebar" => self.widget_to_sidebar(id, s == "1"),
            k if k.starts_with("sidebar.") => self.apply_side_setting(&k[8..], val),
            "locked" => {
                let to = s == "1";
                self.change_layout(|l, _| {
                    if let Some(w) = l.widget_mut(id) {
                        w.locked = to;
                    }
                });
                self.widget_changed();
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
                let (lat, lon) = (format!("{:.4}", p.lat), format!("{:.4}", p.lon));
                self.widget_set_opts(id, &[("place", &p.name), ("lat", &lat), ("lon", &lon), ("tz", &p.tz)]);
            }
            "clearPlace" => {
                self.widget_set_opts(id, &[("place", ""), ("lat", ""), ("lon", ""), ("tz", "")]);
            }
            "folder" => self.widget_pick_folder(id),
            "clearDone" => {
                let items = |a: &Self| a.widget_by_id(id).map(|w| w.opt("items").to_string());
                let before = items(self);
                self.todo_clear_done(id);
                if let Some(b) = before.filter(|b| items(self).as_ref() != Some(b)) {
                    self.offer_settings_undo(crate::app::SettingsUndo::Todo(id, b));
                }
            }
            "opt.aiClaude" | "opt.aiCodex" | "opt.aiAntigravity" if self.widget_by_id(id).is_some_and(|w| w.kind == "ai") => {
                self.widget_set_opt(id, &key["opt.".len()..], if s == "1" { "" } else { "0" });
            }
            "clearClipboard" if self.widget_by_id(id).is_some_and(|w| w.kind == "clipboard") => self.clip_clear(),
            "clearGithubToken" if self.widget_by_id(id).is_some_and(|w| w.kind == "github") => self.github_set_token(""),
            // (A note from Settings' many-line box: its line breaks as "\n".)
            "opt.note" => {
                let t = val.as_str().unwrap_or("").replace("\r\n", "\n").replace('\r', "\n");
                self.widget_set_opt(id, "note", t.trim_end());
            }
            "symbols" => {
                let v: Vec<String> = s.split([',', ' ', ';']).map(|x| x.trim().to_uppercase()).filter(|x| !x.is_empty()).take(8).collect();
                self.widget_set_opt(id, "symbols", &v.join(","));
            }
            // On: its own glass again if it had one, else the widget defaults.
            "background" => {
                let own = self.widget_by_id(id).map(|w| ["color", "opacity", "blur"].iter().any(|k| !w.opt(k).is_empty())).unwrap_or(false);
                self.widget_set_opt(id, "bg", if s != "1" { "none" } else if own { "glass" } else { "boxes" });
            }
            "material" => {
                let Some(to) = Surface::named(&s) else { return };
                // (Its color and its numbers stay: its own, or those of the shared glass.)
                let st = self.settings.widget_style();
                let (color, opacity, blur) = (hex_of(st), st.opacity.to_string(), st.blur.to_string());
                match self.widget_by_id(id) {
                    Some(w) if bg_of(w) == Bg::Glass => self.widget_set_opts(id, &[("material", to.name()), ("clear", "")]),
                    _ => self.widget_set_opts(id, &[("bg", "glass"), ("material", to.name()), ("color", &color), ("opacity", &opacity), ("blur", &blur)]),
                }
            }
            // Start with the effective defaults when customizing a widget.
            "color" | "clear" | "opacity" | "blur" => {
                let Some(w) = self.widget_by_id(id) else { return };
                if bg_of(w) != Bg::Glass {
                    let st = self.settings.widget_style();
                    // (Its transparency or blur moved: glass of its own numbers.)
                    let made = if matches!(key, "color" | "clear") { surface_of(w, &self.settings) } else { Surface::Custom };
                    let own = [("color", hex_of(st)), ("opacity", st.opacity.to_string()), ("blur", st.blur.to_string()), ("clear", st.clear.map(|c| c.to_string()).unwrap_or_default()), ("material", made.name().to_string()), ("bg", "glass".to_string())];
                    let all: Vec<(&str, &str)> = own.iter().map(|(k, v)| (*k, if *k == key { s.as_str() } else { v.as_str() })).collect();
                    self.widget_set_opts(id, &all);
                } else if matches!(key, "color" | "clear") {
                    self.widget_set_opt(id, key, &s);
                } else {
                    self.widget_set_opts(id, &[(key, &s), ("material", Surface::Custom.name())]);
                }
            }
            // (Each weather picked from what all of them had.)
            "opt.look" if s == "each" => {
                let was = self.widget_by_id(id).map(|w| (w.opt("look") == "real", weather::REAL.iter().any(|k| !w.opt(k).is_empty())));
                let mut set = vec![("look", "each")];
                if was == Some((true, false)) {
                    set.extend(weather::REAL.map(|k| (k, "real")));
                }
                self.widget_set_opts(id, &set);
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
                c.events.push(CalEvent { date: cal::fmt_date(y, m, d), time, title, yearly: val["repeat"] == "year", repeat: val["repeat"].as_str().filter(|r| matches!(*r, "week" | "month")).unwrap_or("").to_string() });
                c.events.sort_by(|a, b| (&a.date, &a.time).cmp(&(&b.date, &b.time)));
            }
            "removeEvent" => {
                let i = val.as_u64().unwrap_or(u64::MAX) as usize;
                if i < c.events.len() {
                    let e = c.events.remove(i);
                    self.offer_settings_undo(crate::app::SettingsUndo::Event(i, e));
                }
            }
            _ => return,
        }
        self.save_settings_soon();
        self.widget_changed();
    }

    /// Stock keys typed before they were kept encrypted: encrypted now.
    pub fn seal_source_keys(&mut self) {
        let s = &mut self.settings.sources;
        let (a, b) = (sources::seal_key(&s.twelvedata_key), sources::seal_key(&s.finnhub_key));
        if a != s.twelvedata_key || b != s.finnhub_key {
            s.twelvedata_key = a;
            s.finnhub_key = b;
            log::info!("data sources: stock keys encrypted for this Windows user");
            self.save_settings_soon();
        }
    }

    /// Settings › Widgets › Data sources: what is chosen, and whether there is a key for the stock source
    /// (never the key itself).
    fn sources_json(&self) -> Value {
        let s = &self.settings.sources;
        json!({
            "weather": s.weather, "weatherUrl": s.weather_url,
            "weatherUrlOk": s.weather != "custom" || sources::custom_base(&s.weather_url).is_ok(),
            "stocks": s.stocks, "keySet": !s.stocks_key().is_empty(),
        })
    }

    /// A change on Settings › Widgets › Data sources (no key is written to the log).
    pub fn apply_sources_setting(&mut self, key: &str, val: &Value) {
        let v = val.as_str().unwrap_or("").trim().to_string();
        let s = &mut self.settings.sources;
        match key {
            "weather" if matches!(v.as_str(), "" | "openmeteo" | "metno" | "custom") => s.weather = v,
            "weatherUrl" => s.weather_url = v,
            "stocks" if matches!(v.as_str(), "" | "twelvedata" | "finnhub" | "yahoo") => s.stocks = v,
            // (The key of the stock source chosen.)
            "key" => {
                let v = sources::seal_key(&sources::clean_key(&v));
                match s.stocks.as_str() {
                    "twelvedata" => s.twelvedata_key = v,
                    "finnhub" => s.finnhub_key = v,
                    _ => return,
                }
            }
            _ => return,
        }
        let custom_host = if s.weather == "custom" { format!(" at {}", sources::host_of(&s.weather_url).unwrap_or("(invalid)")) } else { String::new() };
        log::info!("data sources: weather {:?}{custom_host}, stocks {:?} (key {})", s.weather, s.stocks, if s.stocks_key().is_empty() { "none" } else { "given" });
        // (What was got from the source before is not shown as this one's.)
        self.wid.fetch_gen += 1;
        self.wid.weather.clear();
        self.wid.quotes.clear();
        self.save_settings_soon();
        self.widget_changed();
    }

    /// Settings › Widgets with its "add an event" on day `date`.
    fn calendar_add_event(&mut self, id: u32, date: &str) {
        self.wid.event_date = Some(date.to_string());
        self.widget_customize(id);
    }
}

#[derive(Default)]
struct WidgetServices {
    ai: bool,
    ai_enabled: [bool; ai::Service::ALL.len()],
    controls: bool,
    clipboard: bool,
    screentime: bool,
    github: bool,
    bluetooth: bool,
}

impl WidgetServices {
    fn add(&mut self, w: &Widget) {
        match w.kind.as_str() {
            "ai" => {
                self.ai = true;
                for service in ai::Service::ALL {
                    self.ai_enabled[service as usize] |= service.wanted(w);
                }
            }
            "controls" => self.controls = true,
            "clipboard" => self.clipboard = true,
            "screentime" => self.screentime = true,
            "github" => self.github = true,
            "bluetooth" => self.bluetooth = true,
            _ => {}
        }
    }
}

impl App {
    fn widget_services(&mut self, present: WidgetServices, now: Instant) -> Option<Instant> {
        self.wid.controls.watch(present.controls);
        self.wid.bluetooth.watch(present.bluetooth);
        let used = present.clipboard || !self.settings.quick_paste.is_empty();
        self.wid.clip.watch(used && !self.wid.clip.ending, self.clip_paused(), &self.settings.clip_keep, &self.paths.snapshot.with_file_name("clipboard"));
        self.wid.screentime.watch(present.screentime, &self.paths.snapshot);
        let ai = self.wid.ai.due(present.ai, present.ai_enabled, now);
        let github = self.wid.github.due(present.github, &self.settings.github_token, now);
        [ai, github].into_iter().flatten().min()
    }

    pub fn stop_widget_services(&mut self) {
        self.wid.clip.ending = true;
        self.widget_services(WidgetServices::default(), crate::beat::now());
        self.wid.clip.ending = false;
        self.wid.screentime.wait_written(std::time::Duration::from_millis(800));
        self.wid.clip.wait_written(std::time::Duration::from_millis(1500));
    }

    fn widget_label(&self, key: &str) -> &'static str {
        deskboxes_i18n::widget_text(self.lang, key)
    }

    /// The button that asks for new data. One turn acknowledges it, independent of network latency.
    fn widget_refresh(&self, dc: &Dc, id: u32, at: Rect, hot: f32, look: &Look) -> r::R<()> {
        let t = self.anim_t(id, "refresh");
        if t >= 1.0 {
            return if look.glass { self.win_sign(dc, (id, if self.widget_by_id(id).is_some_and(|w| w.kind == "ai") { Part::Tool(2) } else { Part::Tool(0) }), at, &icons::REFRESH, win::Sign::Bare, look) } else { self.win_button(dc, at, &icons::REFRESH, hot, false, look) };
        }
        if !look.glass {
            self.win_row(dc, at, hot, false, look)?;
        }
        let (x, y) = (at.x + at.w / 2.0, at.y + at.h / 2.0);
        let (s, c) = (std::f32::consts::TAU * ease_in_out(t)).sin_cos();
        dc.moved(&windows_numerics::Matrix3x2 {
            M11: c, M12: s, M21: -s, M22: c,
            M31: x - c * x + s * y, M32: y - s * x - c * y,
        }, || if look.glass { self.icon_sized(dc, &icons::REFRESH, win::SIGN, x, y, look.fg) } else { self.icon(dc, &icons::REFRESH, x, y, look.fg) })
    }

    /// Nothing to show: what is so (`widget_text`), in the middle under the header.
    fn widget_empty(&self, dc: &Dc, icon: &icons::Icon, key: &str, rc: Rect, look: &Look) -> r::R<()> {
        self.win_empty(dc, win::under_header(rc), icon, self.widget_label(key), "", look)
    }
}

#[cfg(all(debug_assertions, feature = "settings-art"))]
#[path = "../../../../tools/art/widgets.rs"]
mod art;
