//! The core's UI thread: windows, state, input, menus, boxes, persistence (ARCHITECTURE §2–§10).

use crate::beat::Gone;
use crate::moving::Moved;
use crate::events::{self, Ev, WM_APP_DRAW, WM_APP_EVENTS, WM_APP_REFOCUS, WM_APP_RENAME_END};
use crate::textedit::TextEdit;
use crate::worker::{self, Req};
use crate::{Args, Paths};
use deskboxes_core::layout::{self, FileOp, FileStep, History, Step};
use deskboxes_core::persist;
use deskboxes_core::selection::Selection;
use deskboxes_core::snapshot::IconImage;
use deskboxes_core::fast::{FastMap, FastSet};
use deskboxes_core::*;
use deskboxes_i18n::{category_name, color_name, settings_strings, t, t as t_, Lang, BOX_COLORS, S};
use deskboxes_render::{Bitmap, Gpu, Surface, TextLayout};
use deskboxes_shell::{autostart, hide, items, nilesoft, reg, turnon, wallpaper};
use serde_json::{json, Value};
use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap, HashSet};

/// What a box-drag preview was made for (see `App::preview_footprint`): each box's covered
/// columns and rows, the grid, and the page, icons' generation and loose / pushed-aside counts.
pub type PreviewKey = (Vec<(i32, i32, i32, i32)>, (i32, i32, u32, u32, u32, u32), (u32, u64, usize, usize));
use std::path::PathBuf;
use std::time::Instant;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::{EM_GETLINECOUNT, EM_GETSEL, EM_HIDEBALLOONTIP, EM_REPLACESEL, EM_SETMARGINS, EM_SETSEL, EM_UNDO};
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

const T_SAVE: usize = 2;
const T_FS: usize = 3;
const T_EXIT: usize = 4;
const T_HOST_RETRY: usize = 5;
/// Prefetch the selection's menu shortly after the selection settles (Menu key, Shift+F10).
const T_PREFETCH: usize = 6;
/// Prefetch the menu of an unselected item the pointer rests on (a right-click selects it).
const T_HOVER: usize = 7;
/// Caret blink while a box title is edited in place.
pub const T_CARET: usize = 8;
/// Open a rolled-up box after the pointer rested on it (delay mode, or while dragging icons).
const T_REVEAL: usize = 10;
/// While boxes are open on hover: roll them up again once the pointer has left.
const T_ROLLCHECK: usize = 11;
/// Pointing at a tab (or dragging icons over it) for a moment opens it.
const T_TABHOVER: usize = 12;
/// The pointer left a box title (the + button goes).
const T_HDRCHECK: usize = 13;
/// Dragged icons rested between two others for a moment: those make room.
const T_ROOM: usize = 17;
/// A box scrolled under a drag: Windows asks the drop target again (see `drag_nudge`).
const T_DRAGNUDGE: usize = 18;
/// The pointer rested on an icon: show its tooltip.
const T_TIP: usize = 14;
/// The pointer rested on a title button (search, +): its tooltip.
const T_BTNTIP: usize = 15;
/// Boxes above windows: the screen corner and whether another app came to the front.
pub const T_ABOVE: usize = 16;
/// Boxes above windows: a drag under way (the region follows the boxes; its end is noticed).
pub const T_ABOVE_DRAG: usize = 19;
/// A menu asked of the shell host has not shown in time: the host is stuck, start a new one.
const T_MENU_WAIT: usize = 20;
/// How long a menu may take to show before the shell host counts as stuck, ms (a cold menu with
/// slow shell extensions on a slow PC takes a few seconds; a stuck host never shows one).
/// The stages of a menu's wait (`menu_wait_due`): the host's reader has it ("got"), its UI thread
/// is building it ("building"), then shown. Each its own limit, so a slow PC is not taken for a
/// stuck host (a host taken for stuck is replaced, and the menu shown again once only).
const MENU_GOT_MS: u32 = 5000;
const MENU_START_MS: u32 = 20000;
const MENU_BUILD_MS: u32 = 30000;
/// Labels of icons out of view are made while idle.
pub const T_PREP: usize = 40;
/// Settings changed from the settings window are written a moment later (sliders send many).
const T_SAVE_SETTINGS: usize = 41;
/// The wallpaper changed: load it again once the changes settle.
const T_WALLPAPER: usize = 42;
/// The taskbar check again, after Explorer has settled its window order.
const T_TASKBAR: usize = 43;
/// Whether Explorer took the keyboard back (`keys_soon`).
const T_KEYS: usize = 76;
/// Explorer's desktop view was not there to hide its icons (at sign-in): asked again.
const T_HIDE_RETRY: usize = 44;
/// The desktop as it is now is kept as a picture (`still.rs`).
/// Our windows stay over Explorer's icon view (it came up after us).
pub const T_OVER_ICONS: usize = 46;
/// Is a live wallpaper there, and are our windows over it and Explorer's icons (`live.rs`)?
pub const T_LIVE: usize = 47;
/// The compositor was asked to say when the live glass shows, and has not yet (`glass_up`).
pub const T_GLASS: usize = 48;
/// What was shown in front of the desktop is on it again (`App::front_let_go`).
pub const T_FRONT: usize = 75;
/// Does anybody see the Glass over a live wallpaper (`watch_wallpaper`)?
pub const T_WATCH: usize = 74;
/// At start over a live wallpaper: the picture still being read (`wallpaper_pending`).
pub const T_WALL_PRE: usize = 49;
/// How much smaller than the screen the wallpaper is blurred for the glass over it.
pub const BACKDROP_DOWN: u32 = 4;

/// A small copy of what is behind the boxes: blurred by this much (DIPs), or made a material.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Behind {
    Blur(i32),
    Made(deskboxes_render::Material),
}

/// Whether Windows shows plain colors in place of its materials: its transparency effects are off
/// (Settings › Personalization › Colors), or Energy saver is on.
fn plain_glass() -> bool {
    // (Tests: as if so, while this file is there.)
    #[cfg(debug_assertions)]
    if let Some(f) = std::env::var_os("DBX_PLAIN_GLASS") {
        return std::path::Path::new(&f).exists();
    }
    let mut ps = windows::Win32::System::Power::SYSTEM_POWER_STATUS::default();
    let saving = unsafe { windows::Win32::System::Power::GetSystemPowerStatus(&mut ps) }.is_ok() && ps.SystemStatusFlag == 1;
    saving || reg::get_dword(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize", "EnableTransparency") == Some(0)
}
/// What Settings was sent is refreshed after changes made in it.
const T_SETTINGS_SYNC: usize = 64;
/// Started at sign-in at above-normal priority; drop back to normal once up.
const T_PRIORITY: usize = 66;
/// File types changed a moment ago (`WM_APP_TYPES`).
const T_TYPES: usize = 68;
/// Something that went wrong unseen, said once Deskboxes is up (one dialog at a time).
pub enum Notice {
    /// The layout couldn't be read: started without boxes; the file kept as this.
    LayoutLost(Option<std::path::PathBuf>),
    /// Running as administrator: Windows blocks drags from File Explorer.
    Elevated,
}

/// What Settings' Undo bar puts back: the last thing removed or reset there.
pub enum SettingsUndo {
    /// The search field put back: where it was, and as wide.
    Search(Box<deskboxes_core::model::SearchSettings>),
    /// The default look applied to every box.
    AllLooks,
    /// The desktop style: the settings from before (`deskstyle.rs`).
    Style(Box<Settings>),
    /// A sorting rule (the layout's own undo, while it is the next one).
    Rule,
    /// Box looks: the settings from before.
    Looks(Box<Settings>),
    /// Menu looks.
    Menu(Box<deskboxes_core::menulook::MenuLook>),
    /// A calendar event, at its place in the list.
    Event(usize, CalEvent),
    /// A saved layout's file.
    Saved(std::path::PathBuf, Vec<u8>),
    /// A to-do list's items before completed ones were cleared.
    Todo(u32, String),
}

/// A named change: what the undo bar says, and the menu's Undo and Redo for it.
pub fn undo_names(what: &str) -> Option<(S, S, S)> {
    Some(match what {
        "sorting" => (S::UndoBarSorting, S::UndoSorting, S::RedoSorting),
        "layout" => (S::UndoBarLayout, S::UndoLayout, S::RedoLayout),
        "box" => (S::UndoBarBox, S::UndoRemoveBox, S::RedoRemoveBox),
        "widget" => (S::UndoBarWidget, S::UndoRemoveWidget, S::RedoRemoveWidget),
        "tab" => (S::UndoBarTab, S::UndoRemoveTab, S::RedoRemoveTab),
        "rule" => (S::UndoBarRule, S::UndoRemoveRule, S::RedoRemoveRule),
        "looks" => (S::UndoBarLooks, S::UndoLooks, S::RedoLooks),
        crate::deskstyle::STEP => (S::UndoBarStyle, S::UndoStyle, S::RedoStyle),
        "page" => (S::UndoBarPage, S::UndoDeletePage, S::RedoDeletePage),
        "done" => (S::UndoBarDone, S::UndoClearDone, S::RedoClearDone),
        _ => return None,
    })
}

/// The layout file's name: one for every screen setup.
pub const LAYOUT_NAME: &str = "desktop";
/// Hover highlights fading in, s.
pub const HOVER_FADE_S: f32 = deskboxes_core::select::FADE_IN_S;
/// A box gliding to where it was scrolled, s.
pub const SCROLL_S: f32 = crate::pace::NORMAL;
/// A title's tabs making room for its buttons (and taking it back), s.
pub(crate) const HDR_ROOM_S: f32 = crate::pace::NORMAL;
/// A new tab growing in, s.
const TAB_GROW_S: f32 = crate::pace::NORMAL;
/// Tooltip fade-in, s. (WinUI's quarter of a second felt slow, after the wait.)
pub const TIP_FADE_S: f32 = crate::pace::NORMAL;
pub const TIP_OUT_S: f32 = crate::pace::NORMAL;
/// How long the pointer rests before a tooltip comes (ms; as long as over the taskbar, measured), and the
/// next one while one is or was just there.
const TIP_WAIT_MS: u32 = 800;
const TIP_NEXT_MS: u32 = 100;
/// The private shapes settle over 225 ms. Real content is gone after 90 ms.
const PRIVACY_S: f32 = crate::pace::LARGE;
const PRIVATE_AT: f32 = 0.36;

struct PrivacyFade {
    phase: f32,
    last: Instant,
}

impl PrivacyFade {
    fn step(&mut self, now: Instant, on: bool) -> bool {
        let dt = now.duration_since(self.last).as_secs_f32() / PRIVACY_S;
        self.last = now;
        self.phase = (self.phase + if on { dt } else { -dt }).clamp(0.0, 1.0);
        self.phase != u8::from(on) as f32
    }
}

/// Opacity of the original and its mask, crossfading: the mask comes in as the original goes (the
/// desktop never blinks empty), the original gone early (real names barely readable in a fade).
/// Widgets crossfade with these too (`paint_widget`).
pub(crate) fn privacy_weights(phase: f32) -> (f32, f32) {
    let t = (phase / PRIVATE_AT).min(1.0);
    (1.0 - t * t * (3.0 - 2.0 * t), ease_out(phase))
}

/// TrackMouseEvent's notification (winuser.h).
const WM_MOUSELEAVE: u32 = 0x02A3;
/// Icons stepping aside for a box (and back), s.
pub const GLIDE_S: f32 = crate::pace::NORMAL;
/// A deleted icon shrinking and fading out, s.
pub const VANISH_S: f32 = crate::pace::NORMAL;
/// A new icon (a file made, a delete undone) growing and fading in, s.
pub const APPEAR_S: f32 = crate::pace::NORMAL;
/// A resized box (or widget) gliding to its next size, s.
pub const SIZE_GLIDE_S: f32 = crate::pace::NORMAL;

/// An icon that has just disappeared from the desktop (deleted, moved away), drawn fading out.
pub struct Vanish {
    pub icon: Option<deskboxes_render::Bitmap>,
    pub label: Option<(deskboxes_render::TextLayout, Option<deskboxes_render::Shadow>)>,
    pub icon_rect: Rect,
    pub label_at: Pt,
    pub in_box: Option<u32>,
    pub t0: Instant,
}
/// Back to front, without sorting or changing the saved layout. A newly revealed
/// box sits above others that may still be sliding closed.
fn roll_stack<'a>(boxes: &'a [BoxModel], newest: Option<u32>, lifted: impl Fn(&BoxModel) -> bool + Copy + 'a) -> impl DoubleEndedIterator<Item = &'a BoxModel> {
    let front = newest.and_then(|id| boxes.iter().find(|b| b.id == id && lifted(b)));
    let rest = boxes.iter().filter(move |b| Some(b.id) != front.map(|f| f.id));
    rest.clone().filter(move |b| !lifted(b)).chain(rest.filter(move |b| lifted(b))).chain(front)
}

/// Height of the box from the title through the rows revealed so far.
fn roll_height(title: f32, height: f32, open: f32) -> f32 {
    title + (height - title).max(0.0) * open
}

/// Cells are laid out relative to the original top even when the box opens upward.
/// The painter moves them with the title. Prepare one extra row before it enters the clip.
fn roll_prep_bottom(title: f32, bounds: Rect, height: f32, open: f32, row_h: f32) -> f32 {
    (bounds.y + roll_height(title, height, open) + row_h).min(bounds.bottom())
}

/// A tab opening: its icons fade in, and the line under it grows, s.
pub const TAB_ANIM_S: f32 = crate::pace::NORMAL;
/// A hover prefetch: once the pointer has stood on an item this long (ms), or been on it so long at
/// all. (One only passing over builds nothing: each is a tenth of a second of the shell's work.)
const HOVER_STILL_MS: u32 = 40;
const HOVER_PREFETCH_MS: u64 = 150;
/// Moved less than this (px) between two looks, it stands.
const HOVER_STILL_PX: i32 = 6;

fn cursor_pos() -> POINT {
    let mut p = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut p);
    }
    p
}

static HEADER_BITS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0x4220_0000); // 40.0
static TITLE_BITS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0x4140_0000); // 12.0
static COMPACT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static RADIUS_BITS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0x4100_0000); // 8.0
/// A box's title bar height (follows the title text size).
pub fn header_h() -> f32 {
    f32::from_bits(HEADER_BITS.load(std::sync::atomic::Ordering::Relaxed))
}
/// All boxes' title text size, and whether their title bars are the lower ones.
pub fn title_basis() -> (f32, bool) {
    use std::sync::atomic::Ordering::Relaxed;
    (f32::from_bits(TITLE_BITS.load(Relaxed)), COMPACT.load(Relaxed))
}
/// `header_h` of box `b`, which can have a title size or height of its own.
pub fn header_of(b: &BoxModel) -> f32 {
    b.look.title_h(header_h(), title_basis())
}
/// The corner radius of box `b`.
pub fn radius_of(b: &BoxModel) -> f32 {
    b.look.radius.unwrap_or_else(radius).clamp(0.0, deskboxes_core::model::BOX_RADIUS_MAX)
}
/// All boxes' corner radius.
pub fn radius() -> f32 {
    f32::from_bits(RADIUS_BITS.load(std::sync::atomic::Ordering::Relaxed))
}
// A box's title, with WinUI's measures (its TabView, SelectorBar and buttons).
/// From the box's side to its first tab, and to what is in the title without tabs.
const TITLE_LEFT: f32 = 8.0;
/// A button in a box's title, and what is typed into there: how high (a button is a square of it), and
/// how far from the box's side, as far as from its top.
pub fn title_btn(b: &BoxModel) -> (f32, f32) {
    if header_of(b) < 36.0 { (24.0, 4.0) } else { (28.0, 6.0) }
}
/// The corners of what is pressed or typed into (Windows' controls), and of a tab at its top:
/// square on a box with square corners.
pub fn control_radius(b: &BoxModel) -> f32 {
    radius_of(b).min(4.0)
}
pub fn tab_radius(b: &BoxModel) -> f32 {
    radius_of(b).min(8.0)
}
/// How far the open tab is a part of the page under it (0: a pill of its own, on a rolled-up box).
pub const TAB_JOINS: f32 = 0.35;
static ACCENT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// The Windows accent color (Settings › Personalization › Colors), read once and again after a
/// settings change; the classic highlight color if there is none.
/// The accent color of the gallery's pictures (tools/art/widgets.rs).
#[cfg(all(debug_assertions, feature = "settings-art"))]
pub fn set_art_accent(c: u32) {
    reset_accent();
    ACCENT.store(0x0100_0000 | c, std::sync::atomic::Ordering::Relaxed);
    ACCENT_ON.iter().for_each(|a| a.store(0, std::sync::atomic::Ordering::Relaxed));
    share_accent();
}

pub fn accent() -> (u8, u8, u8) {
    let v = ACCENT.load(std::sync::atomic::Ordering::Relaxed);
    if v != 0 {
        return ((v >> 16) as u8, (v >> 8) as u8, v as u8);
    }
    let c = match reg::get_dword(r"Software\Microsoft\Windows\CurrentVersion\Explorer\Accent", "AccentColorMenu") {
        // 0xAABBGGRR
        Some(x) => (x as u8, (x >> 8) as u8, (x >> 16) as u8),
        None => {
            let x = unsafe { GetSysColor(COLOR_HIGHLIGHT) };
            ((x & 0xff) as u8, ((x >> 8) & 0xff) as u8, ((x >> 16) & 0xff) as u8)
        }
    };
    ACCENT.store(0x0100_0000 | (c.0 as u32) << 16 | (c.1 as u32) << 8 | c.2 as u32, std::sync::atomic::Ordering::Relaxed);
    c
}

/// The accent color as Windows' own controls show it: a lighter one on dark, a darker one on light
/// (WinUI's `AccentFillColorDefault`: the second lighter and the first darker of the seven shades
/// Windows makes of it).
pub fn accent_on(light: bool) -> (u8, u8, u8) {
    let of = |v: u32| ((v >> 16) as u8, (v >> 8) as u8, v as u8);
    let kept = &ACCENT_ON[usize::from(light)];
    let v = kept.load(std::sync::atomic::Ordering::Relaxed);
    if v != 0 {
        return of(v);
    }
    let base = accent();
    let shade = reg::get_binary(r"Software\Microsoft\Windows\CurrentVersion\Explorer\Accent", "AccentPalette").and_then(|p| {
        let at = |i: usize| p.get(i * 4..i * 4 + 3).map(|c| (c[0], c[1], c[2]));
        // (Of another accent than the one in use: not its shades. The same one can be written a step
        // or two apart in the two places.)
        let same = |c: &(u8, u8, u8)| [(c.0, base.0), (c.1, base.1), (c.2, base.2)].iter().all(|(a, b)| a.abs_diff(*b) <= 6);
        at(3).filter(same).and_then(|_| at(if light { 4 } else { 1 }))
    });
    let c = shade.unwrap_or_else(|| {
        let toward = |x: u8| if light { (f32::from(x) * 0.88) as u8 } else { (f32::from(x) + (255.0 - f32::from(x)) * 0.38) as u8 };
        (toward(base.0), toward(base.1), toward(base.2))
    });
    kept.store(0x0100_0000 | (c.0 as u32) << 16 | (c.1 as u32) << 8 | c.2 as u32, std::sync::atomic::Ordering::Relaxed);
    c
}

/// Tests: where the last mouse message was, in place of the real mouse (`plain_drag`).
static TEST_POINTER: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);

/// Tests (DBX_PLAIN_DRAG, Debug builds): icons are dragged by us alone, as Windows' drag follows the real mouse.
fn plain_drag() -> bool {
    cfg!(debug_assertions) && std::env::var_os("DBX_PLAIN_DRAG").is_some()
}

static ACCENT_ON: [std::sync::atomic::AtomicU32; 2] = [std::sync::atomic::AtomicU32::new(0), std::sync::atomic::AtomicU32::new(0)];

fn reset_accent() {
    ACCENT.store(0, std::sync::atomic::Ordering::Relaxed);
    ACCENT_ON.iter().for_each(|a| a.store(0, std::sync::atomic::Ordering::Relaxed));
    share_accent();
}

/// For the palettes of the menus, search, the sidebar and Settings that are to have Windows' accent.
fn share_accent() {
    deskboxes_core::menulook::set_windows_accent(accent_on(false), accent_on(true));
}

static WIDGET_RADIUS_BITS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0x4100_0000);

pub(crate) fn widget_default_radius() -> f32 {
    f32::from_bits(WIDGET_RADIUS_BITS.load(std::sync::atomic::Ordering::Relaxed))
}

static WIDGET_GLASS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

static WIDGET_TONE: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);
/// The look of all widgets of the style Glass (`widgets::Tone`).
pub(crate) fn widgets_tone() -> crate::widgets::Tone {
    use crate::widgets::Tone::*;
    [Clear, Dark, Light, Auto][usize::from(WIDGET_TONE.load(std::sync::atomic::Ordering::Relaxed)).min(3)]
}

/// Whether the widgets that have no style of their own have the style "Glass".
pub(crate) fn widgets_glass() -> bool {
    WIDGET_GLASS.load(std::sync::atomic::Ordering::Relaxed)
}

pub(crate) fn set_look_metrics(settings: &Settings) {
    WIDGET_GLASS.store(settings.widget_theme == "glass", std::sync::atomic::Ordering::Relaxed);
    WIDGET_TONE.store(crate::widgets::Tone::named(&settings.widget_tone) as u8, std::sync::atomic::Ordering::Relaxed);
    WIDGET_RADIUS_BITS.store(settings.widget_radius().clamp(0.0, 40.0).to_bits(), std::sync::atomic::Ordering::Relaxed);
    let l = &settings.look;
    let h = deskboxes_core::model::title_height(l.title_size, l.compact);
    TITLE_BITS.store(l.title_size.to_bits(), std::sync::atomic::Ordering::Relaxed);
    COMPACT.store(l.compact, std::sync::atomic::Ordering::Relaxed);
    HEADER_BITS.store(h.to_bits(), std::sync::atomic::Ordering::Relaxed);
    RADIUS_BITS.store(l.radius.clamp(0.0, deskboxes_core::model::BOX_RADIUS_MAX).to_bits(), std::sync::atomic::Ordering::Relaxed);
}
pub const PAD: f32 = 6.0;
pub const EDGE: f32 = 10.0;


/// An icon's name laid out, and how high it is (asked for with every icon drawn).
pub struct Label {
    pub l: TextLayout,
    pub h: f32,
}

/// What is animating on a screen.
#[derive(Clone, Debug, Default)]
pub struct Motion {
    /// Anything but the widgets below: the whole screen is drawn each frame.
    pub other: bool,
    /// Widgets moving each by itself: only they are drawn.
    pub widgets: Vec<u32>,
    /// The undo bar, by itself as well.
    pub undo_bar: bool,
    /// Icons' marks fading, icons coming in: only those icons are drawn.
    pub marks: bool,
}

impl Motion {
    pub fn any(&self) -> bool {
        self.other || self.undo_bar || self.marks || !self.widgets.is_empty()
    }

    /// All that is animating in this or in `o`.
    pub fn and(mut self, o: Motion) -> Motion {
        self.other |= o.other;
        self.undo_bar |= o.undo_bar;
        self.marks |= o.marks;
        self.widgets.extend(o.widgets.into_iter().filter(|w| !self.widgets.contains(w)).collect::<Vec<_>>());
        self
    }
}

/// One target per right-button press. A menu opened immediately leaves nothing for button-up.
enum RightMenu {
    Search,
    Sidebar,
    Pages,
    Widget(u32),
    Surface(Hit),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Hit {
    Item {
        key: ItemKey,
        in_box: Option<u32>,
    },
    /// A box title: `tab` = the tab under the pointer (boxes with tabs), `add` = the + button.
    Header {
        id: u32,
        tab: Option<usize>,
        add: bool,
    },
    Edge {
        id: u32,
        l: bool,
        t: bool,
        r: bool,
        b: bool,
    },
    BoxBody {
        id: u32,
    },
    Empty,
}

#[derive(Clone, Debug)]
pub enum Drag {
    None,
    Pending {
        start: Pt,
        hit: Hit,
        ctrl: bool,
        shift: bool,
        was_selected: bool,
    },
    Rubber {
        start: Pt,
        cur: Pt,
        base: BTreeSet<ItemKey>,
        ctrl: bool,
        /// Where it started: a box (selects only that box's icons) or the desktop (only loose
        /// icons).
        scope: Option<u32>,
    },
    Items {
        keys: Vec<ItemKey>,
        start: Pt,
        cur: Pt,
    },
    MoveBox {
        id: u32,
        start: Pt,
        orig: Rect,
        cur: Pt,
    },
    Resize {
        id: u32,
        start: Pt,
        orig: Rect,
        l: bool,
        t: bool,
        r: bool,
        b: bool,
    },
    RightRubber {
        start: Pt,
        cur: Pt,
        /// Where it started: a box (selects only that box's icons) or the desktop.
        scope: Option<u32>,
    },
    /// The right button pressed on an icon: let go there, its menu; moved, Windows' drag (as
    /// with the left button), which ends in the drop menu (`show_drop_menu`).
    RightPending {
        start: Pt,
    },
    /// Dragging along a box's A–Z index.
    Scrub {
        id: u32,
    },
    /// A scroll bar's thumb held, `grab` below its top.
    Bar {
        bar: crate::scrollbar::Bar,
        grab: f32,
        /// An arrow held instead (-1 up, 1 down), pressed `at`.
        step: f32,
        at: Pt,
    },
    /// Search pill placement (end 0) or resize (end -1 left, 1 right).
    Pill {
        start: Pt,
        orig: Rect,
        end: i8,
        preview: Option<Rect>,
    },
    /// A tab dragged by its title: reordered in its box, moved to another box, or torn off.
    Tab {
        id: u32,
        tab: usize,
        start: Pt,
        cur: Pt,
    },
}

/// Where things are in a box title: one rect per tab (a single tab: its centered title) and
/// the + (add a tab) button.
pub struct HeaderLayout {
    pub tabs: Vec<Rect>,
    pub add: Rect,
}

/// The room around a tab's title that goes before the title is cut (of `TAB_PAD`).
const TAB_SPARE: f32 = 10.0;
/// The room around a tab's title, and around one with a line under it (WinUI's).
const TAB_PAD: f32 = 17.0;
const LINE_TAB_PAD: f32 = 24.0;

fn fit_tab_widths(widths: &mut [f32], available: f32) {
    let count = widths.len() as f32;
    let total: f32 = widths.iter().sum();
    let snug = total - TAB_SPARE * count;
    let min = 28.0_f32.min(available / count);
    for w in widths {
        if available >= snug {
            *w += (available - total) / count;
        } else {
            *w = min + (*w - TAB_SPARE - min) * (available - count * min) / (snug - count * min);
        }
    }
}

#[cfg(test)]
#[test]
fn tabs_share_only_the_space_left_of_the_buttons() {
    for room in 1..=600 {
        let mut widths = [180.0, 48.0, 48.0, 90.0];
        fit_tab_widths(&mut widths, room as f32);
        assert!(widths.iter().all(|w| *w > 0.0));
        assert!((widths.iter().sum::<f32>() - room as f32).abs() < 0.001);
    }
    // Titles 37, 44 and 41 wide: whole as long as there is room for them and a little around them.
    let titles = [37.0, 44.0, 41.0];
    for room in 143..=200 {
        let mut widths = titles.map(|t: f32| t + TAB_PAD);
        fit_tab_widths(&mut widths, room as f32);
        assert!(widths.iter().zip(titles).all(|(w, t)| *w >= t + 5.9), "{room}: {widths:?}");
    }
}

#[derive(Clone, Debug)]
pub struct MenuCtx {
    pub at: Pt,
    pub hit: Hit,
    pub new_rect: Option<Rect>,
}

/// The place left of a title button.
/// A context menu as asked for (`App::show_menu`'s arguments).
#[derive(Clone, Debug)]
pub struct MenuAsk {
    pub hit: Hit,
    pub at: Pt,
    pub keyboard: bool,
    pub new_rect: Option<Rect>,
    pub screen: usize,
}

/// Screen edges a box touches.
#[derive(Clone, Copy, Debug, Default)]
pub struct Dock {
    pub top: bool,
    pub bottom: bool,
    pub left: bool,
    pub right: bool,
}

/// A box (tab) title being edited in place in its header, drawn by us.
pub struct BoxEdit {
    pub id: u32,
    pub tab: usize,
    /// When the field appeared (it fades in).
    pub ed: TextEdit,
    pub caret_on: bool,
    /// Mouse button held in the field: drag selects.
    pub selecting: bool,
    /// First half of a surrogate pair typed (WM_CHAR delivers them one at a time).
    pub hi: Option<u16>,
}

/// An icon's name being edited: Windows' own text box under the icon (as Explorer's desktop
/// has it: the name wraps onto more lines, the field grows with it, the I-beam, arrows,
/// selecting with the mouse, Ctrl+Z, the clipboard all work).
pub struct ItemRename {
    /// The field's frame (rounded, Fluent: see rename_frame_proc) and the text box in it.
    pub frame: HWND,
    pub edit: HWND,
    pub key: ItemKey,
    pub since: Instant,
    font: HFONT,
    brush: HBRUSH,
    /// The screen's window it is on, and its place there (`rename_spot`).
    owner: HWND,
    spot: RenameSpot,
}

/// A name field's left, top and width (screen pixels), and whether its icon is in a row view.
type RenameSpot = ((i32, i32, i32), bool);


#[derive(Clone, Debug)]
pub enum RenameTarget {
    Item(ItemKey),
    Box { id: u32, tab: usize },
}

#[derive(Default, serde::Serialize)]
pub struct Stats {
    pub first_paint_ms: f64,
    pub snapshot_items: usize,
    pub hide_ms: f64,
    pub reconcile_ms: f64,
    pub scan_ms: f64,
    pub items: usize,
    pub host_ready_ms: f64,
    pub working_set_mb: f64,
    pub private_mb: f64,
    pub draw_ms_last: f64,
    pub draw_count: usize,
    /// How many of them were of parts of the screen only, and how many found nothing to draw.
    pub part_draws: usize,
    pub still_draws: usize,
    /// Frames whose list was made whole (the others: only what moved in them).
    pub whole_lists: usize,
    /// `--check-frames`: frames compared with all of them drawn anew, those that differed, and the
    /// worst difference (of 255) of a color.
    pub checked: (u32, u32, u32),
    pub draw_ms_p50: f64,
    pub draw_ms_p95: f64,
    pub draw_ms_max: f64,
    /// Entries the last scan had to resolve through the shell (the rest came from the cache).
    pub scan_resolved: usize,
    /// Frames drawn while a rubber band or an item drag was in progress.
    pub drag_frames: usize,
    pub drag_draw_ms_p50: f64,
    pub drag_draw_ms_p95: f64,
    pub drag_draw_ms_max: f64,
    /// Time between consecutive frames of one drag (input-driven: bounded below by the input rate).
    pub drag_interval_ms_p50: f64,
    pub drag_interval_ms_p95: f64,
    pub drag_interval_ms_max: f64,
    /// Screens drawn (one per monitor in use).
    pub screens: usize,
    /// Whole frames (every screen drawn, the accessibility copy): CPU time on the UI thread.
    pub frame_count: usize,
    pub frame_ms_p50: f64,
    pub frame_ms_p95: f64,
    pub frame_ms_p99: f64,
    pub frame_ms_max: f64,
    /// From an input message (pointer, button, key, wheel) reaching the window to the end of the
    /// frame that showed it (handed to the compositor; presenting is not in it).
    pub input_count: usize,
    pub input_ms_p50: f64,
    pub input_ms_p95: f64,
    pub input_ms_p99: f64,
    pub input_ms_max: f64,
}

pub struct App {
    pub args: Args,
    pub paths: Paths,
    pub settings: Settings,
    pub lang: Lang,
    pub t0: Instant,
    pub msg_hwnd: HWND,
    pub hwnd: HWND,
    pub desktop_mode: bool,
    pub gpu: Gpu,
    pub device: crate::device::DeviceState,
    /// Checks of `over_icons` left to do.
    pub over_icons_checks: u32,
    /// Windows' icon cache is being made again (`rebuild_icon_cache`): the step, for Settings
    /// ("" when not; "reading" until the icons are read again).
    pub icons_rebuilding: &'static str,
    /// Being told when file types change (`icons::watch_types`).
    pub types_watch: u32,
    /// Privacy mode as a widget's contents are drawn while it fades (`privacy_on`): both ways at
    /// once, crossfading.
    pub privacy_as: std::cell::Cell<Option<bool>>,
    pub surf: Option<Surface>,
    pub scale: f32,
    /// Monitor rect in screen px and the surface's screen origin in px.
    pub mon: RECT,
    pub origin_px: POINT,
    /// Size of the surface in DIPs, and the work area in surface DIPs.
    pub size_dip: (f32, f32),
    pub work: Rect,
    pub grid: Grid,
    pub cell_px: (u32, u32),
    pub icon_dip: f32,
    pub icon_px: u32,
    pub items: FastMap<ItemKey, Item>,
    /// Inventory and metadata changes, excluding thumbnail arrivals.
    pub items_gen: u64,
    /// Bumped whenever layout boxes/loose items change (`layout_changed`).
    pub layout_gen: u64,
    /// Folder boxes' items, grouped by folder (lowercase) and sorted, for `items_gen` (see
    /// `fill_folder_boxes`).
    pub folder_sorted: (u64, HashMap<String, Vec<ItemKey>>),
    /// `items_gen` all labels were made for (`prep_more`).
    pub prep_gen: u64,
    /// What the rolled-up boxes' first screenfuls were made ready for (`prepare`): items, layout.
    pub ahead_for: (u64, u64, bool),
    /// The labels `prep_more` still has to make, for `prep_queue_gen`, and how far it got.
    pub prep_queue: Vec<(ItemKey, Rect, Option<u32>)>,
    pub prep_queue_gen: u64,
    pub prep_pos: usize,
    /// Settings changed and not yet written (`save_settings_soon`).
    pub settings_dirty: bool,
    /// Setup's answer about Nilesoft Shell is still in the registry: deleted once the settings,
    /// which have it, are written.
    pub setup_answer: bool,
    /// Each tab's shown order (A–Z sorted), cached: see `az::Shown`.
    pub shown_cache: RefCell<HashMap<u32, crate::az::Shown>>,
    /// While a frame is painted (nothing changes meanwhile): each tab's display order once,
    /// without checking its fingerprint again (hashing every item) on each use.
    pub paint_memo: RefCell<Option<HashMap<u32, (std::rc::Rc<Vec<ItemKey>>, std::rc::Rc<Vec<(char, usize)>>)>>>,
    pub bitmaps: FastMap<u32, Bitmap>,
    /// Snapshot icons not on the GPU yet: a start uploads those in view before the first frame
    /// (`upload_in_view`), the rest a slice at a time while idle (`prep_more`).
    pub uploads: BTreeSet<u32>,
    pub upload_retries: crate::draw::UploadRetries,
    /// The worker is making pictures after a scan (`Ev::PicturesPending`), and what was last
    /// asked of it to make first (a hash of the items in view).
    pub pictures_pending: bool,
    pub pictures_asked: u64,
    /// (Shared with a snapshot being written: never copied for it.)
    pub icon_imgs: HashMap<u32, std::sync::Arc<IconImage>>,
    pub layout: MonitorLayout,
    pub hist: History,
    /// The layout file's name ("desktop": one for every screen setup).
    pub topology: String,
    /// The per-main-screen file name used until 0.1.3 (older backups and saved layouts).
    pub legacy_topology: String,
    /// Every screen's own state; the one in use (`cur`) has it in the fields above (`screens.rs`).
    pub screens: Vec<crate::screens::ScreenRt>,
    pub cur: usize,
    /// A screen not in use is being drawn (no pointer feedback, search or tooltips on it).
    pub paint_inactive: bool,
    /// Changes on disk waiting for `T_FS`: everything to list again, or these folders
    /// (`worker::dir_key`).
    pub fs_dirty: (bool, HashSet<String>),
    /// The screens not in use need drawing again (something changed that may show there; set by
    /// `invalidate`, not by `invalidate_local`).
    pub others_dirty: bool,
    /// Something on a screen not in use animated in its last frame (it is drawn again).
    pub others_anim: bool,
    /// Something but widgets moving by themselves animated on them.
    pub others_other: bool,
    /// The monitors of the other screens where something moves.
    pub others_on: Vec<isize>,
    /// The screens as last found (a display change that keeps them changes nothing).
    pub screens_sig: String,
    pub expected_screens: usize,
    /// How often in a row not every screen could be made (`App::rebuild_screens`).
    pub screens_tries: u32,
    /// Fixture screens (`--screens`), as test windows.
    pub fixture_screens: String,
    pub sel: Selection,
    pub hover: Option<ItemKey>,
    /// Since when it is the one pointed at, and where the pointer was when last looked at.
    hover_since: (Instant, POINT),
    pub drag: Drag,
    pub scroll: HashMap<u32, f32>,
    pub labels: FastMap<(ItemKey, bool, i32), Label>,
    /// The label widths each icon has layouts for, used longest ago first (`remember_label`).
    pub label_widths: FastMap<ItemKey, Vec<i32>>,
    /// Our icons being dragged through OLE (out of our window and maybe back): keys and start.
    pub own_drag: Option<(Vec<ItemKey>, Pt)>,
    /// Desktop labels pre-rendered with their shadow (same keys as `labels`).
    pub label_bmps: crate::draw::ShadowCache,
    pub items_drawn: std::cell::RefCell<crate::draw::ItemsDrawn>,
    /// What a screen reader is told (`uia.rs`) is older than what is shown.
    pub uia_due: bool,
    /// Labels whose shadow is to be made (`make_shadows`), and their keys.
    pub shadow_queue: Vec<((ItemKey, bool, i32), deskboxes_render::TextLayout, f32, f32)>,
    pub shadow_queued: FastSet<(ItemKey, bool, i32)>,
    /// Boxes' own views: icons at other sizes, type names, Details texts.
    pub views: crate::views::ViewState,
    pub label_tf: windows::Win32::Graphics::DirectWrite::IDWriteTextFormat,
    /// The same in Glass boxes, if their font is there.
    pub label_tf_glass: Option<windows::Win32::Graphics::DirectWrite::IDWriteTextFormat>,
    pub title_tf: windows::Win32::Graphics::DirectWrite::IDWriteTextFormat,
    pub title_tf_bold: windows::Win32::Graphics::DirectWrite::IDWriteTextFormat,
    pub font: (String, f32),
    pub line_h: f32,
    /// Line height of box titles (their text size follows the settings).
    pub title_line_h: f32,
    /// The formats of boxes whose titles are not as all boxes' (`title_fonts`).
    #[allow(clippy::type_complexity)]
    pub title_fonts_own: std::cell::RefCell<std::collections::HashMap<(String, u32, i32), (windows::Win32::Graphics::DirectWrite::IDWriteTextFormat, windows::Win32::Graphics::DirectWrite::IDWriteTextFormat)>>,
    pub wall: Option<Bitmap>,
    pub backdrops: HashMap<Behind, Bitmap>,
    pub backdrop_down: u32,
    /// Glass (`liquid.rs`).
    pub liquid: crate::liquid::Liquid,
    pub watching: crate::front::Watching,
    /// Its glass is drawn from the live wallpaper; one that was, until the next frame is there.
    pub front: Option<crate::front::Front>,
    pub front_gone: Option<(Option<deskboxes_render::Copied>, crate::front::Window)>,
    /// How much smaller than on the screen the wallpaper kept is (`wall_src`).
    pub wall_kept: u32,
    /// Explorer's wallpaper shows through the windows: not drawn here (`wall` stays empty).
    pub over_wallpaper: bool,
    /// The wallpaper is something we cannot read (a video).
    pub wall_unread: bool,
    /// A live wallpaper is on this screen.
    pub wall_live: bool,
    /// The compositor's blur over a live wallpaper is on screen. Until it is (the compositor puts
    /// it there when the thread's messages are handled, which a start puts off), the glass is the
    /// wallpaper's blurred copy over the hole, not the wallpaper sharp through it (`frost`).
    pub glass_up: bool,
    /// Windows shows plain colors in place of its materials (`plain_glass`).
    pub glass_plain: bool,
    /// How often it is still looked whether Explorer has the keyboard (`keys_due`).
    keys_tries: u16,
    /// To be told when it is (`draw_screen_only`).
    pub glass_asked: bool,
    /// How many times the compositor was asked about the glass without an answer (`glass_late`).
    pub glass_late_n: u32,
    /// At start over a live wallpaper, the first frame was drawn before the wallpaper was read
    /// (the compositor blurs it): read when it is ready (`T_WALL_PRE`).
    pub wall_pending: Option<Instant>,
    /// Live wallpapers (`live.rs`).
    pub live: crate::live::Live,
    /// The decoded wallpaper as laid out: (image and its original size, background color,
    /// position, monitor w, h), kept for making blur levels.
    pub wall_src: WallSrc,
    pub wall_sig: String,
    /// The wallpaper drawn: (file, position, color) for this monitor.
    pub wall_used: (String, i32, u32),
    /// A small blurred copy of the wallpaper as pixels: w, h, BGRA, monitor px per sample (the
    /// color behind a blending icon).
    /// Made the first time an icon blends in (`wall_color_at`), not with every wallpaper: None
    /// not made yet, Some(None) could not be made.
    pub wall_grid: RefCell<Option<WallGrid>>,
    /// Recolored icons (tint, blending), keyed by icon, color and kind: see `iconfx`.
    pub fx_cache: RefCell<crate::iconfx::FxCache>,
    /// Icons pointed at and selected, fading: see `highlight`.
    pub highlights: crate::highlight::Highlights,
    pub light: bool,
    pub worker: worker::WorkerTx,
    pub host: Option<deskboxes_ipc::HostClient>,
    pub host_child: Option<std::process::Child>,
    pub host_starts: Vec<Instant>,
    pub menu: Option<(u32, MenuCtx)>,
    /// A menu asked of the shell host and not shown (or closed) yet: its id, and how to ask again.
    pub menu_wait: Option<(u32, MenuAsk)>,
    /// A menu to ask again once a new shell host is ready (the old one never showed it), since.
    pub menu_replay: Option<(Instant, MenuAsk)>,
    /// The last menu asked for, and how to ask again (a host that opened it on no screen).
    pub menu_last_ask: Option<(u32, MenuAsk)>,
    /// A menu handed to Explorer (Settings › Use Windows' classic menus), until it has closed;
    /// ours instead if it could not show it. With the page's / widget's own entries, if those.
    pub nilesoft_ask: Option<(MenuAsk, Option<Vec<Value>>)>,
    /// The last menu Explorer showed: what its picks are for (they come while it is open).
    pub nilesoft_last: Option<MenuAsk>,
    /// A menu asked for while Explorer's was open (a right-click elsewhere closed it): shown
    /// once that one is done.
    pub nilesoft_next: Option<(MenuAsk, Option<Vec<Value>>)>,
    /// Ours is shown instead of Explorer's (it could not show that one).
    pub nilesoft_fallback: bool,
    /// An icon created from the "New" menu: sorted by the rules once its name is given.
    pub sort_after_rename: Option<ItemKey>,
    /// An icon's name being edited (Windows' text box).
    pub rename: Option<ItemRename>,
    /// Boxes above windows: where its window is from the surface's top-left (px), the wallpaper
    /// backdrops put aside meanwhile, and what is behind the boxes then (sharp).
    pub above_off: (i32, i32),
    /// A folder picker asked for (folder boxes).
    pub pick_req: Option<crate::folderbox::PickReq>,
    pub saved_backdrops: Option<HashMap<Behind, Bitmap>>,
    /// Windows' drag and drop over our surface: where, the icon that would take it, the box slot.
    pub drop_at: Option<Pt>,
    pub drop_hl: Option<ItemKey>,
    drop_slot: Option<(u32, usize)>,
    /// Windows' drag and drop could not start for this drag: ours, on the surface.
    pub ole_fallback: bool,
    /// Icons an undo is bringing back, and where they go (until they show up, 10 s at most).
    returning: Option<(Instant, Vec<(u32, ItemKey, Place, usize)>)>,
    /// Edit this icon's name once the layout is redrawn (it was just created).
    pub pending_rename: Option<ItemKey>,
    /// "New" chosen in a menu: when, where (point, box), and the icons there were before.
    pub pending_new: Option<(Instant, Pt, Option<u32>, BTreeSet<ItemKey>, u32)>,
    pub box_edit: Option<BoxEdit>,
    /// What the settings window last got (boxes, styles, default style, language): resent when
    /// the layout changes it, so an open window stays current.
    pub settings_open_request: Option<u32>,
    /// The last time Settings was asked for, and how (its box, its page): asked again of the next
    /// host when there was none, or it ended, at that moment.
    pub settings_asked: Option<(Instant, Option<u32>, Option<String>)>,
    /// The page an open Settings shows, and when it was last opened again after its host ended.
    settings_shown: Option<String>,
    settings_again: Option<Instant>,
    pub settings_sent: String,
    /// `settings_view_sig` as last sent (Home's map and counts).
    settings_view_sent: u64,
    /// A value from Settings is being applied that the window need not hear back at once.
    settings_hold: bool,
    /// The language the host has Settings' fixed texts in (strings, color and category names,
    /// known folders): later refreshes leave them out (None: send them with the next one).
    settings_static_sent: Option<Lang>,
    /// Saved layouts' and backups' box counts, by file, with the file's time and size they were
    /// read at (see `saved::box_count`).
    pub saved_meta: RefCell<HashMap<std::path::PathBuf, ((Option<std::time::SystemTime>, u64), Option<crate::saved::SavedInfo>)>>,
    /// The update status in the data last sent to the settings window (JSON).
    pub update_sent: String,
    /// Rolled-up boxes opened because the pointer is on them.
    pub revealed: Vec<u32>,
    /// A bottom title can slide away between the two clicks of a double-click.
    pressed_roll_header: Option<u32>,
    /// How far open each box is drawn, 0 (title only) .. 1 (animated toward its target).
    pub open_t: HashMap<u32, crate::pace::Spring>,
    pub anim_last: Option<Instant>,
    pub pending_reveal: Option<u32>,
    /// A box rolled up by a double-click on its title: it stays rolled up while the pointer is
    /// still on it (so the roll-up shows), and opens on hover again once the pointer has left.
    pub no_reveal: Option<u32>,
    /// Boxes gliding to a new scroll position: where they were drawn, since.
    pub scroll_from: HashMap<u32, (f32, Instant)>,
    /// The scroll bar pointed at.
    pub bars: crate::scrollbar::BarState,
    /// The title button under the pointer: box, 1 = search, 2 = +, since.
    pub hdr_btn: Option<(u32, u8, Instant)>,
    /// The search button closing again: box, how far open it was, since.
    /// When the pointer last moved onto another part of a title (hover highlights fade in).
    pub hdr_hover_t0: Instant,
    /// A tab just added, growing in: box, tab, since.
    pub tab_grow: Option<(u32, usize, Instant)>,
    /// A title button's tooltip: text, where, since.
    pub btn_tip: Option<(String, crate::tip::Spot, Instant)>,
    /// The tooltip fading out: its two texts, its place, how much of it had shown, since when.
    pub tip_out: Option<(String, String, crate::tip::Spot, f32, Instant)>,
    /// Tabs on their way to other places in box `.0`'s title: where each (by its id) was, since when.
    tab_slide: Option<(u32, Vec<(u32, f32)>, Instant)>,
    pub vanishing: Vec<Vanish>,
    /// Boxes fading out (as they were), and those fading in, since when.
    pub box_gone: Vec<(BoxModel, Instant)>,
    pub box_new: Vec<(u32, Instant)>,
    /// Icons that have just appeared (see `APPEAR_S`), since when.
    pub appearing: FastMap<ItemKey, Instant>,
    /// What is dragged over the desktop, how it eases onto lines, and the lines it is on.
    pub moving: crate::moving::Moving,
    /// A box being resized gliding to its new (snapped) size: box, the rect it was drawn at
    /// when the size changed, since.
    pub size_glide: Option<(u32, Rect, Instant)>,
    /// The box title under the pointer: (box, tab, on the + button).
    /// Set with `set_hover_hdr`.
    pub hover_hdr: Option<(u32, Option<usize>, bool)>,
    /// Titles whose tabs make room for the buttons (the pointer came on it), or take it back
    /// (it left): which way, how far it had got, since.
    hdr_rooms: HashMap<u32, (bool, f32, Instant)>,
    /// A tab that opens if the pointer stays on it.
    pub pending_tab: Option<(u32, usize)>,
    /// Page the settings window opens on next ("rules", "boxes", ...).
    pub settings_page: Option<String>,
    /// The tab whose Box settings are to open.
    settings_tab: Option<u32>,
    pub pending_drop: Option<(Instant, Pt, Option<u32>)>,
    right_menu: Option<RightMenu>,
    /// The drag Windows runs for our icons now was started with the right button.
    pub right_drag: bool,
    /// Our icons right-dragged and let go on the surface: (keys, start, where), for the drop menu
    /// shown once Windows' drag has ended, and then for the entry picked in it.
    pub right_drop: Option<(Vec<ItemKey>, Pt, Pt)>,
    pub known_before_drop: BTreeSet<ItemKey>,
    pub stats: Stats,
    pub scanned_once: bool,
    /// The last scan listed every desktop folder (`Ev::Scanned`).
    pub desktop_whole: bool,
    pub quitting: bool,
    /// Leave Explorer's icons hidden on the way out: Deskboxes comes straight back (the session
    /// ends with the autostart intact, or an update installs and starts it again).
    pub keep_hidden: bool,
    /// Tries left to hide Explorer's icons (`T_HIDE_RETRY`).
    pub hide_tries: u32,
    /// No snapshot to show yet (first run): keep Explorer's icons until the first scan is drawn,
    /// so the desktop is never empty while the cold scan runs.
    pub hide_after_scan: bool,
    /// The icon snapshot is out of date (items or icons changed since it was written).
    pub snapshot_dirty: bool,
    /// At most one bounded shell-spacing read is queued or running.
    pub grid_metrics_pending: bool,
    /// The snapshot being written (waited for on the way out).
    /// The page a drop or paste waiting for its files was made on.
    pub pending_drop_page: Option<u32>,
    /// The names of its files, those known (`drop_stem`).
    pub pending_drop_names: Vec<String>,
    /// The menu being shown is a replay of one a stuck shell host never showed (and the one
    /// waited for is: `menu_wait_replay`).
    pub replaying_menu: bool,
    pub menu_wait_replay: bool,
    /// How far the menu waited for got (`menu_progress`).
    pub menu_stage: &'static str,
    /// Shell hosts started (for unique pipe names), and when one may be started again after
    /// several failed in a row (`start_host`).
    pub host_count: u32,
    /// One is being started (`Ev::HostStarted` ends it).
    pub host_starting: bool,
    pub host_backoff: Option<Instant>,
    /// The box of the icon last clicked (None: a loose one): which folder box a folder in it
    /// opens in, when the same folder shows in two.
    pub item_box: Option<u32>,
    /// The last frame was drawn and committed (Explorer's icons are only hidden behind one).
    pub frame_ok: bool,
    /// What was moving on this screen when its last frame was drawn.
    pub moved: Motion,
    /// Setup after the first scan (a fresh install): it asks before anything is sorted (and the
    /// default boxes come at once only with `--first-run-template`, for tests).
    pub template_pending: bool,
    /// Said once the host is there (`next_notice`).
    pub notices: Vec<Notice>,
    pub layout_access: crate::saver::LayoutAccess,
    /// What Settings' Undo bar would put back.
    pub settings_undo: Option<SettingsUndo>,
    /// The folder box whose title the pointer is on (its path shows as a tooltip).
    pub folder_title_hover: Option<u32>,
    /// The undo bar at the bottom of the screen: the named change it offers to undo, since.
    pub undo_bar: Option<crate::undobar::UndoBar>,
    pub undo_fonts: Option<crate::undobar::Fonts>,
    /// Every frame's draw time (ms), for the stats and the diagnostics overlay.
    pub draw_times: Vec<f32>,
    pub frame_marks: std::collections::VecDeque<Instant>,
    pub diag: bool,
    pub drag_draw_times: Vec<f32>,
    pub drag_intervals: Vec<f32>,
    /// Whole frames' CPU times (`Stats::frame_ms_*`).
    pub frame_times: Vec<f32>,
    /// Input to the end of its frame (`Stats::input_ms_*`), and the first input not drawn yet
    /// (with `anim::requests()` then: one that asked for no frame is not timed).
    pub input_times: Vec<f32>,
    pub input_at: Option<(Instant, u64)>,
    pub last_drag_frame: Option<Instant>,
    pub taskbar_created: u32,
    /// Loose icons as they would settle with the box being moved or resized where it is now
    /// (they step aside live, and back).
    pub preview_loose: Option<std::collections::BTreeMap<ItemKey, Cell>>,
    /// The last box-drag preview and what it was made for (`update_preview`); any change of the
    /// layout drops it.
    pub preview_cache: Option<(PreviewKey, std::collections::BTreeMap<ItemKey, Cell>)>,
    /// Our icons dragged in between two loose ones: the dragged icons, where they would go in
    /// and which way the icons there move to make room (shown in `preview_loose`).
    pub room: Option<(Vec<ItemKey>, Cell, (i32, i32))>,
    /// Our icons dragged inside their folder box: the box, the dragged icons and its order with
    /// them where they would go (the cell under the pointer); shown once the pointer rests
    /// (`box_room`), the others gliding aside as on the desktop.
    pub(crate) box_want: Option<(u32, Vec<ItemKey>, std::rc::Rc<Vec<ItemKey>>)>,
    /// The slot `box_want` was made for (`box_room_slot`): pointer moves inside it reuse it.
    box_want_slot: Option<(u32, usize, u64, usize, u32)>,
    pub box_room: Option<(u32, Vec<ItemKey>, std::rc::Rc<Vec<ItemKey>>)>,
    /// Boxes whose icons glide when their order changes (one icons are being dragged in), and
    /// for each icon where it was in the box's content (unscrolled) and its glide.
    glide_boxes: BTreeSet<u32>,
    box_glide_at: FastMap<ItemKey, Pt>,
    box_glide: FastMap<ItemKey, (Pt, Instant)>,
    /// Loose icons gliding to a new cell: (where it started, when).
    pub glide: FastMap<ItemKey, (Pt, Instant)>,
    /// Each loose icon's cell position as last drawn (a change starts a glide).
    pub glide_at: FastMap<ItemKey, Pt>,
    /// Icons placed by the user's own drop: no glide (they go exactly where dropped).
    pub no_glide: FastSet<ItemKey>,
    /// A tab just opened (box, start of the transition).
    pub tab_anim: Option<(u32, Instant)>,
    pub tab_lens: Option<crate::lens::TabLens>,
    /// The tab that was open before (`glasstabs.rs`).
    pub tab_from: usize,
    /// The outgoing color and material, before switching to the new tab's settings.
    pub tab_background: (Option<Rgba>, Option<deskboxes_render::Material>),
    /// Visible icons of the outgoing tab, in the box's layout coordinates.
    pub tab_departing: Vec<(ItemKey, Rect, f32)>,
    pub pressed: Vec<crate::flex::Press>,
    pub thumbs: Vec<crate::flex::Thumb>,
    /// The settings before and after the last change of the desktop style, for its step in the undo history.
    pub style_steps: Option<(Box<Settings>, Box<Settings>)>,
    /// A roll animation is running.
    pub anim_roll: bool,
    /// The tooltip of the icon under the pointer: (icon, full name, Explorer's text, where, since).
    pub tip: Option<(ItemKey, String, String, crate::tip::Spot, Instant)>,
    /// The window they are in.
    pub tip_win: Option<crate::tip::TipWin>,
    pub tip_tf: windows::Win32::Graphics::DirectWrite::IDWriteTextFormat,
    /// Segoe Fluent Icons, for small glyphs drawn in box titles (the lock).
    pub glyph_tf: windows::Win32::Graphics::DirectWrite::IDWriteTextFormat,
    /// The search pill / box search field.
    pub search: crate::search::Search,
    /// The accent picker follows a stable box identifier across tab switches.
    color_pick: Option<(u32, Option<Rgba>)>,
    color_pick_pending: Option<(Instant, u32)>,
    /// The letter an A–Z box is at (the last one jumped or scrolled to): box, letter.
    pub az_at: Option<(u32, char)>,
    pub blend_motion: crate::iconfx::BlendMotion,
    /// The box whose blended (true) or normal look is being painted: on its way it is both.
    pub blend_look: std::cell::Cell<Option<(u32, bool)>>,
    /// Double-click visibility and the time it last changed.
    pub tucked: (bool, Instant),
    /// Sampled once for all screens in a frame.
    privacy_anim: Option<PrivacyFade>,
    /// Boxes above windows: the window showing them, the desktop surface window, since.
    pub above: Option<(HWND, HWND, Instant)>,
    /// Our window had the front while the boxes were up (so another app taking it puts them back).
    pub above_had_front: bool,
    /// A drag (ours, or from an app) under way while the boxes are up, since: the windows behind
    /// take drops outside the boxes (see `above::above_drag_begin`).
    pub above_drag: Option<Instant>,
    /// The dim fading out for a drag (true) or back in after it (false), since.
    pub above_undim: Option<(bool, Instant)>,
    /// The boxes-above window's region now (px rects; empty: the whole window).
    pub above_rgn: Vec<(i32, i32, i32, i32)>,
    /// Hit-testing for the desktop window under the boxes-above window (its loose icons count).
    pub hit_desk: bool,
    /// Desktop pages: the slide between them, the page's name, gestures (`pages.rs`).
    pub pages: crate::pages::PageState,
    /// Windows gave us the shortcut.
    pub above_hotkey_ok: bool,
    /// The quick paste window, and whether Windows gave us its shortcut.
    pub quick: Option<crate::quickpaste::QuickPaste>,
    pub quick_hotkey_ok: bool,
    /// The Space preview, and the last number a file was read for it with.
    pub peek: Option<crate::peek::Peek>,
    pub peek_gen: u64,
    /// The pointer has been resting in the hot corner since.
    pub corner_since: Option<Instant>,
    /// The folders folder boxes show, as last sent to the worker.
    pub folders_sent: Vec<String>,
    /// The widgets' state: what is pointed at or dragged, their data (`widgets`).
    pub wid: crate::widgets::WidState,
    /// The desktop's own folders (a folder box never shows one).
    pub desk_dirs: Vec<String>,
    /// The folder box whose back arrow the pointer is on.
    pub folder_back_hover: Option<u32>,
    /// The title button the pointer is on: box, 0 roll / 1 menu.
    pub title_btn_hover: Option<(u32, u8)>,
    /// "Copy box style": the style to paste onto another box.
    /// A box's look, copied to paste onto other boxes: style, icon tint, blending.
    pub style_clip: Option<(BoxStyle, String, (String, Option<f32>), deskboxes_core::model::BoxLook)>,
    /// The letter bar's accent line gliding to another letter: box, where it was, since.
    pub az_ind: Option<(u32, f32, Instant)>,
    pub az_tf: windows::Win32::Graphics::DirectWrite::IDWriteTextFormat,
    pub az_bar_tf: windows::Win32::Graphics::DirectWrite::IDWriteTextFormat,
    pub az_bar_on_tf: windows::Win32::Graphics::DirectWrite::IDWriteTextFormat,
    pub search_tf: windows::Win32::Graphics::DirectWrite::IDWriteTextFormat,
    /// The search field's words when it is small or large (Appearance › Search bar › Size).
    pub search_tf_small: windows::Win32::Graphics::DirectWrite::IDWriteTextFormat,
    pub search_tf_large: windows::Win32::Graphics::DirectWrite::IDWriteTextFormat,
    /// The same on glass: small, medium and large, as it is until it is typed into, and then.
    pub search_tf_glass: [windows::Win32::Graphics::DirectWrite::IDWriteTextFormat; 6],
    /// The pointer leaving our window is being tracked (WM_MOUSELEAVE).
    pub tracking_leave: bool,
    /// Selection (and focus) the last selection prefetch was scheduled for.
    pub prefetched_sel: (BTreeSet<ItemKey>, Option<ItemKey>),
    /// (items, shift) of the prefetch the host holds, as far as we know: a show uses it up.
    pub host_prefetch: Option<(Vec<String>, bool)>,
    /// The worker reuses the snapshot's items and icon ids.
    pub seeded: bool,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

/// Work to run after the App borrow is released (modal loops re-enter the window procedure).
pub enum After {
    None,
    /// Paths, and the drag image (see `ghost_pixels`).
    OleDrag(Vec<String>, Option<(u32, u32, Vec<u8>, (i32, i32))>),
}

pub fn with<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    // (None as well once the thread is on its way out.)
    let (result, target) = APP.try_with(|a| {
        let mut slot = a.try_borrow_mut().ok()?;
        let app = slot.as_mut()?;
        Some((f(app), app.msg_hwnd))
    }).ok()??;
    events::resume(target);
    Some(result)
}

thread_local! {
    static DRAG_WHEEL: std::cell::Cell<isize> = const { std::cell::Cell::new(0) };
}

/// While something is dragged over us: a low-level mouse hook that hands the wheel to
/// `App::drag_wheel` (Windows' drag and drop holds the mouse, so the wheel never reaches our
/// window). Off again when the drag leaves or ends.
pub fn drag_wheel_hook(on: bool) {
    unsafe extern "system" fn proc(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
        if code == HC_ACTION as i32 && w.0 as u32 == WM_MOUSEWHEEL {
            let m = &*(l.0 as *const MSLLHOOKSTRUCT);
            let delta = ((m.mouseData >> 16) & 0xffff) as i16;
            // Only a look here (all input waits while the hook runs): the box scrolls when the
            // message comes.
            if let Some(Some(h)) = with(|app| app.drag_wheel_over(m.pt.x, m.pt.y).then_some(app.msg_hwnd)) {
                let xy = (m.pt.x as u32 as u64) | ((m.pt.y as u32 as u64) << 32);
                let _ = PostMessageW(Some(h), crate::events::WM_APP_DRAGWHEEL, WPARAM(delta as u16 as usize), LPARAM(xy as isize));
                return LRESULT(1);
            }
        }
        CallNextHookEx(None, code, w, l)
    }
    DRAG_WHEEL.with(|h| unsafe {
        if on && h.get() == 0 {
            let module = GetModuleHandleW(None).ok().map(|m| HINSTANCE(m.0));
            match SetWindowsHookExW(WH_MOUSE_LL, Some(proc), module, 0) {
                Ok(hk) => h.set(hk.0 as isize),
                Err(e) => log::warn!("drag wheel hook: {e}"),
            }
        } else if !on && h.get() != 0 {
            let _ = UnhookWindowsHookEx(HHOOK(h.get() as *mut _));
            h.set(0);
        }
    });
}

fn lparam_pt(l: LPARAM) -> (i32, i32) {
    ((l.0 & 0xffff) as i16 as i32, ((l.0 >> 16) & 0xffff) as i16 as i32)
}

/// Ease-out cubic.
pub fn ease_out(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(3)
}

/// The rect `t` of the way from `a` to `b`.
pub fn lerp_rect(a: Rect, b: Rect, t: f32) -> Rect {
    let f = |x: f32, y: f32| x + (y - x) * t;
    Rect::new(f(a.x, b.x), f(a.y, b.y), f(a.w, b.w), f(a.h, b.h))
}

/// Where a gliding icon is at `now` on its way to `to` (no glide: at `to`).
fn glide_pos(g: Option<&(Pt, Instant)>, to: Pt, now: Instant) -> Pt {
    match g {
        Some((from, t0)) => {
            let t = ease_out(now.duration_since(*t0).as_secs_f32() / GLIDE_S);
            Pt {
                x: from.x + (to.x - from.x) * t,
                y: from.y + (to.y - from.y) * t,
            }
        }
        None => to,
    }
}

/// DirectWrite weight for a title weight name.
pub fn title_weight(w: &str) -> i32 {
    match w {
        "light" => 300,
        "normal" => 400,
        "bold" => 700,
        _ => 600,
    }
}

pub fn key_down(vk: VIRTUAL_KEY) -> bool {
    unsafe { GetKeyState(vk.0 as i32) < 0 }
}

/// Ctrl held for a shortcut. Right Alt comes as Ctrl+Alt and types letters (ą, ć, ź, ż): taken for
/// Ctrl, it selected all, copied, cut or undid something as they were typed.
pub fn ctrl_down() -> bool {
    key_down(VK_CONTROL) && !key_down(VK_MENU)
}

pub fn exe_dir() -> PathBuf {
    std::env::current_exe().ok().and_then(|p| p.parent().map(|p| p.to_path_buf())).unwrap_or_default()
}

fn find_host(a: &Args) -> Option<PathBuf> {
    if let Some(h) = &a.host {
        return Some(h.clone());
    }
    let d = exe_dir();
    let mut cands = vec![d.join("deskboxes-shellhost.exe")];
    // Development layout: target\<profile>\deskboxes.exe and out\<Config>\shellhost\.
    if let Some(root) = d.parent().and_then(|p| p.parent()) {
        let cfg = if d.ends_with("release") { "Release" } else { "Debug" };
        cands.push(root.join("out").join(cfg).join("shellhost").join("deskboxes-shellhost.exe"));
    }
    cands.into_iter().find(|p| p.exists())
}

fn icon_title_font() -> (String, f32) {
    unsafe {
        let mut lf = LOGFONTW::default();
        if SystemParametersInfoForDpi(SPI_GETICONTITLELOGFONT.0, std::mem::size_of::<LOGFONTW>() as u32, Some(&mut lf as *mut _ as _), 0, 96).is_ok() {
            let n = lf.lfFaceName.iter().position(|&c| c == 0).unwrap_or(32);
            let face = String::from_utf16_lossy(&lf.lfFaceName[..n]);
            return (face, (lf.lfHeight.abs() as f32).max(8.0));
        }
        log::warn!("SPI_GETICONTITLELOGFONT failed; using Segoe UI 12 DIP");
        ("Segoe UI".into(), 12.0)
    }
}

pub(crate) unsafe fn primary_monitor() -> (RECT, RECT) {
    let hm = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
    let mut mi = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let _ = GetMonitorInfoW(hm, &mut mi);
    (mi.rcMonitor, mi.rcWork)
}

fn class_name(desktop: bool) -> PCWSTR {
    if desktop {
        w!("DeskboxesSurface")
    } else {
        w!("DeskboxesTestWindow")
    }
}

unsafe fn register_classes() {
    let hinst = GetModuleHandleW(None).unwrap_or_default();
    for (name, style) in [(w!("DeskboxesSurface"), CS_DBLCLKS), (w!("DeskboxesTestWindow"), CS_DBLCLKS), (w!("DeskboxesAbove"), CS_DBLCLKS), (w!("DeskboxesCore"), WNDCLASS_STYLES(0))] {
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style,
            lpfnWndProc: Some(wndproc),
            hInstance: hinst.into(),
            lpszClassName: name,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            ..Default::default()
        };
        RegisterClassExW(&wc);
    }
    let wc = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(rename_frame_proc),
        hInstance: hinst.into(),
        lpszClassName: w!("DeskboxesRenameFrame"),
        hCursor: LoadCursorW(None, IDC_IBEAM).unwrap_or_default(),
        ..Default::default()
    };
    RegisterClassExW(&wc);
}

/// The surface window for monitor `mon` (desktop mode: over it, in the window Explorer's icon view
/// is in); in window mode a test window, at `test` (else the default size near the main monitor's
/// corner).
///
/// On the desktop it is a layered window: what lies behind one that is not (the wallpaper) is not
/// drawn under it, and shows black through what is see-through in it (seen on 26300). Its own pixels
/// are the compositor's, each with its own opacity; the layer's is full.
/// (Tests: `DBX_OVER` = a window that stands for Explorer's desktop, whose picture may move. tools/checks/moving.py)
pub(crate) fn test_desktop() -> Option<HWND> {
    #[cfg(debug_assertions)]
    return std::env::var("DBX_OVER").ok().and_then(|v| v.parse::<isize>().ok()).map(|h| HWND(h as _));
    #[cfg(not(debug_assertions))]
    None
}

pub(crate) unsafe fn create_surface_window(desktop: bool, mon: RECT, test: Option<RECT>) -> windows::core::Result<(HWND, POINT)> {
    let hinst = GetModuleHandleW(None)?;
    if desktop {
        let host = hide::host();
        let mut pt = POINT { x: mon.left, y: mon.top };
        let _ = ScreenToClient(host, &mut pt);
        let h = CreateWindowExW(
            WS_EX_NOREDIRECTIONBITMAP | WS_EX_LAYERED,
            class_name(true),
            w!("Deskboxes"),
            WS_CHILD | WS_CLIPSIBLINGS,
            pt.x,
            pt.y,
            mon.right - mon.left,
            mon.bottom - mon.top,
            Some(host),
            None,
            Some(hinst.into()),
            None,
        )?;
        let _ = SetLayeredWindowAttributes(h, COLORREF(0), 255, LWA_ALPHA);
        let _ = SetWindowPos(h, Some(HWND_TOP), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        Ok((h, POINT { x: mon.left, y: mon.top }))
    } else {
        let r = test.unwrap_or(RECT { left: mon.left + 80, top: mon.top + 60, right: mon.left + 80 + 1600, bottom: mon.top + 60 + 1000 });
        if let Some(over) = test_desktop() {
            // (As above, in a window that stands for Explorer's.)
            let h = CreateWindowExW(WS_EX_NOREDIRECTIONBITMAP | WS_EX_LAYERED, class_name(true), w!("Deskboxes (fixture)"), WS_CHILD | WS_CLIPSIBLINGS, 0, 0, r.right - r.left, r.bottom - r.top, Some(over), None, Some(hinst.into()), None)?;
            let _ = SetLayeredWindowAttributes(h, COLORREF(0), 255, LWA_ALPHA);
            let mut pt = POINT::default();
            let _ = ClientToScreen(h, &mut pt);
            return Ok((h, pt));
        }
        // The harness brings it to the foreground before screenshots and input. Not topmost:
        // the shell host's menus must open above it, as they do above the desktop.
        let hw = CreateWindowExW(
            WS_EX_NOREDIRECTIONBITMAP,
            class_name(false),
            w!("Deskboxes (fixture)"),
            WS_POPUP | WS_BORDER,
            r.left,
            r.top,
            r.right - r.left,
            r.bottom - r.top,
            None,
            None,
            Some(hinst.into()),
            None,
        )?;
        let mut pt = POINT::default();
        let _ = ClientToScreen(hw, &mut pt);
        Ok((hw, pt))
    }
}

/// The wallpaper read (from the registry) and decoded on a thread of its own, started first thing
/// (`start_wallpaper_prefetch`); the first `load_wallpaper` takes it.
struct WallPrefetch {
    path: String,
    pos: i32,
    color: u32,
    img: Option<(IconImage, (u32, u32))>,
    ms: f64,
    /// How much smaller than on the screen `img` is.
    down: u32,
    /// Read from `wallcache` (not decoded).
    cached: bool,
}

static WALL_PREFETCH: std::sync::Mutex<Option<std::thread::JoinHandle<WallPrefetch>>> = std::sync::Mutex::new(None);

/// A small blurred copy of the wallpaper as pixels: w, h, BGRA, monitor px per sample.
pub type WallGrid = Option<(u32, u32, Vec<u8>, f32)>;

/// A wallpaper: its picture and how large that is, the color around it, how it is laid out, the screen's size (px).
pub type WallSrc = Option<(Option<(Bitmap, (u32, u32))>, deskboxes_render::Color, i32, u32, u32)>;

/// A changed wallpaper being decoded off the UI thread (`start_wallpaper_change`), per monitor
/// (its left, top): the change's number (a newer one replaces it), the signature it is for, and
/// the result when it is ready (`wallpaper_ready` shows it; until then the old one stays).
struct WallChange {
    at: (i32, i32),
    n: u64,
    sig: String,
    done: Option<WallPrefetch>,
}

static WALL_CHANGES: std::sync::Mutex<Vec<WallChange>> = std::sync::Mutex::new(Vec::new());

/// How much of a wallpaper's own size (`iw` x `ih`) it has on a `mw` x `mh` monitor, `down` times
/// smaller than that.
fn wallpaper_scale(pos: i32, iw: u32, ih: u32, mw: f32, mh: f32, down: u32) -> f32 {
    let r = deskboxes_render::wallpaper_rect(pos, iw as f32, ih as f32, mw, mh);
    ((r.right - r.left) / iw as f32).max((r.bottom - r.top) / ih as f32) / down as f32
}

/// The decode of a wallpaper (at its on-screen size on a `mw` x `mh` monitor, never larger, or
/// `down` times smaller). COM is needed.
pub fn decode_wallpaper(path: &str, pos: i32, mw: f32, mh: f32, down: u32) -> Option<(IconImage, (u32, u32))> {
    if path.is_empty() {
        return None;
    }
    deskboxes_render::decode_image_cpu(path, |iw, ih| wallpaper_scale(pos, iw, ih, mw, mh, down))
    .map_err(|e| log::warn!("wallpaper {path}: {e}"))
    .ok()
}

pub fn start_wallpaper_prefetch(cache: std::path::PathBuf, down: u32) {
    let mon = unsafe { primary_monitor() }.0;
    let (mw, mh) = ((mon.right - mon.left) as f32, (mon.bottom - mon.top) as f32);
    let h = std::thread::spawn(move || {
        let t = Instant::now();
        let (mut path, mut pos, color) = wallpaper::from_registry();
        if let Ok(p) = std::env::var("DESKBOXES_WALLPAPER") {
            path = p;
            pos = 4;
        }
        // (Tests: a slow read, as at sign-in with the disk busy.)
        if let Some(ms) = std::env::var("DBX_TEST_WALL_DELAY_MS").ok().and_then(|v| v.parse::<u64>().ok()) {
            std::thread::sleep(std::time::Duration::from_millis(ms.min(60_000)));
        }
        // As decoded at the last start, if the picture and the screen are the same.
        let key = if path.is_empty() { None } else { crate::wallcache::key(&path, pos, mw, mh, down) };
        if let Some(img) = key.as_deref().and_then(|k| crate::wallcache::read(&cache, k)) {
            return WallPrefetch { path, pos, color, img: Some(img), down, ms: t.elapsed().as_secs_f64() * 1000.0, cached: true };
        }
        let init = unsafe { windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED) };
        let img = decode_wallpaper(&path, pos, mw, mh, down);
        if init.is_ok() {
            unsafe { windows::Win32::System::Com::CoUninitialize() };
        }
        if let (Some(k), Some((im, orig))) = (key, &img) {
            crate::wallcache::write_later(cache, k, im.clone(), *orig);
        }
        WallPrefetch { path, pos, color, img, down, ms: t.elapsed().as_secs_f64() * 1000.0, cached: false }
    });
    if let Ok(mut g) = WALL_PREFETCH.lock() {
        *g = Some(h);
    }
}

/// Started before Explorer's desktop is there (a fast sign-in, Explorer restarting): waited for,
/// rather than failing and showing its icons. And then for its taskbar, whose room the layout must
/// not be fitted into (the picture of the last time is on screen meanwhile: `still.rs`). Returns
/// whether it was waited for.
unsafe fn wait_for_explorer() -> bool {
    let t = Instant::now();
    let tray = || FindWindowW(w!("Shell_TrayWnd"), None).is_ok();
    let wait = |ms: u128, there: &dyn Fn() -> bool| {
        let t = Instant::now();
        while !there() && t.elapsed().as_millis() < ms {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    };
    if !hide::progman().is_invalid() && tray() {
        return false;
    }
    wait(30_000, &|| !hide::progman().is_invalid());
    let desktop = t.elapsed();
    wait(10_000, &|| !hide::defview().is_invalid());
    wait(3_000, &tray);
    // (One that hides itself takes no room: not waited for long.)
    wait(500, &|| {
        let (all, work) = primary_monitor();
        all != work
    });
    log::info!("waited for Explorer: its desktop {:.1} s, its icons and taskbar {:.1} s", desktop.as_secs_f64(), t.elapsed().as_secs_f64());
    true
}

/// How long ago this user signed in to Windows, s (for a start at sign-in: how long it took).
fn seconds_since_sign_in() -> Option<f64> {
    unsafe {
        use windows::Win32::System::RemoteDesktop::*;
        let mut buf = windows::core::PWSTR::null();
        let mut n = 0u32;
        WTSQuerySessionInformationW(Some(WTS_CURRENT_SERVER_HANDLE), WTS_CURRENT_SESSION, WTSSessionInfo, &mut buf, &mut n).ok()?;
        if buf.is_null() {
            return None;
        }
        if (n as usize) < std::mem::size_of::<WTSINFOW>() {
            WTSFreeMemory(buf.0 as _);
            return None;
        }
        let logon = (*(buf.0 as *const WTSINFOW)).LogonTime;
        WTSFreeMemory(buf.0 as _);
        let now = windows::Win32::System::SystemInformation::GetSystemTimeAsFileTime();
        let now = ((now.dwHighDateTime as i64) << 32) | now.dwLowDateTime as i64;
        (logon > 0 && now > logon).then(|| (now - logon) as f64 / 1e7)
    }
}

/// (private bytes, working set) of this process in MB.
pub fn mem_mb() -> (f64, f64) {
    unsafe {
        use windows::Win32::System::ProcessStatus::*;
        let mut pmc = PROCESS_MEMORY_COUNTERS_EX::default();
        if GetProcessMemoryInfo(
            windows::Win32::System::Threading::GetCurrentProcess(),
            &mut pmc as *mut _ as _,
            std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
        )
        .is_ok()
        {
            return (pmc.PrivateUsage as f64 / 1048576.0, pmc.WorkingSetSize as f64 / 1048576.0);
        }
    }
    (0.0, 0.0)
}

pub fn run(args: Args, paths: Paths, t0: Instant, ahead: crate::ahead::Ahead) -> i32 {
    unsafe { run_inner(args, paths, t0, ahead) }
}

unsafe fn run_inner(args: Args, paths: Paths, t0: Instant, ahead: crate::ahead::Ahead) -> i32 {
    let crate::ahead::Ahead { device: pending_device, settings, update, layout: layout_read, snapshot } = ahead;
    let (written, mut settings) = settings.join().expect("settings");
    // A fresh install (no settings written yet): the first scan sorts the desktop into boxes.
    let fresh_install = !written;
    // Capture inherited widget glass before the first change to box appearance.
    settings.init_widget_defaults();
    // Setup's answer about Nilesoft Shell. Setup leaves the settings file alone (no file means a
    // fresh install), so the answer stays in the registry until the settings are written.
    let mut setup_answer = false;
    if let Some(v) = reg::get_dword(nilesoft::SETUP_VALUE.0, nilesoft::SETUP_VALUE.1).filter(|_| args.desktop_dir.is_none()) {
        settings.explorer_menus = v != 0;
        settings.explorer_menus_asked = true;
        if !fresh_install && persist::save_settings(&paths.settings, &settings).is_ok() {
            reg::delete_value(nilesoft::SETUP_VALUE.0, nilesoft::SETUP_VALUE.1);
        } else {
            setup_answer = true;
        }
    }
    // Setup's answer about the usage ping, taken over the same way.
    if args.desktop_dir.is_none() && crate::telemetry::take_setup_answer(&mut settings.telemetry) {
        if !fresh_install && persist::save_settings(&paths.settings, &settings).is_ok() {
            crate::telemetry::forget_setup_answer();
        } else {
            setup_answer = true;
        }
    }
    crate::az::set_bar(settings.az.letter_bar);
    if args.enable && !args.watchdog_recovery && !settings.enabled {
        // Started by the user on purpose (Start menu, setup): on again.
        log::info!("--enable: Deskboxes was disabled; turning it back on");
        settings.enabled = true;
        let _ = persist::save_settings(&paths.settings, &settings);
    }
    // A downloaded update installs now, before anything is shown; the installer starts
    // Deskboxes again (unless it is turned off). With Update automatically off it waits for
    // Settings › Updates › Restart now.
    crate::update::set_channel(settings.update.beta);
    if update.join().unwrap_or(true) && settings.update.auto && crate::update::install_pending(&paths.update, settings.enabled && args.desktop_dir.is_none() && !args.window) {
        // (The installer looks after Explorer's icons.)
        autostart::note_came_up();
        // (Not to end while the driver is loading.)
        pending_device.wait();
        return 0;
    }
    let real_desktop = args.desktop_dir.is_none() && !args.window;
    if !settings.enabled {
        log::info!("Deskboxes is disabled in settings: exiting");
        if real_desktop {
            let _ = windows::Win32::System::Ole::OleInitialize(None);
            hide::restore();
            add_turn_on_verb(&settings);
        }
        pending_device.wait();
        return 0;
    }
    if args.with_watchdog {
        crate::guard::start();
    }
    let _ = windows::Win32::System::Ole::OleInitialize(None);
    // The UI thread (this one) a step above the rest: on a busy PC (startup apps, a slower CPU)
    // the selection rectangle and drags kept up badly behind other work (round 11, i5 + 1060).
    // It is idle unless you use the desktop; scans and icons stay on normal worker threads.
    unsafe {
        use windows::Win32::System::Threading::*;
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_ABOVE_NORMAL);
    }
    let desktop_mode = !args.window;
    let fixture = args.desktop_dir.clone();
    let lang = Lang::pick(&settings.language, windows::Win32::Globalization::GetUserDefaultUILanguage());
    register_classes();
    let hinst = GetModuleHandleW(None).unwrap_or_default();
    let msg_hwnd = CreateWindowExW(WS_EX_TOOLWINDOW, w!("DeskboxesCore"), w!("Deskboxes core"), WS_POPUP, 0, 0, 0, 0, None, None, Some(hinst.into()), None).expect("message window");
    events::set_target(msg_hwnd);
    events::watch_wallpaper(msg_hwnd);
    events::watch_foreground(msg_hwnd);
    crate::seen::watch_display(msg_hwnd);
    nilesoft::allow_picks(msg_hwnd);
    crate::anim::start(msg_hwnd);

    // 1. Snapshot: one read (begun with the process), no shell calls before the first frame.
    let snap = snapshot.join().unwrap_or(None);
    let source_id = match &fixture {
        Some(d) => format!("fixture:{}", d.display()),
        None => "desktop".to_string(),
    };
    let snap = snap.filter(|s| s.source_id == source_id);

    let early = desktop_mode && wait_for_explorer();
    // The screens: the main one is made now, the others once it is on screen.
    let mut monitors = crate::screens::monitors();
    if args.one_screen {
        monitors.truncate(1);
    }
    let fixture_screens = args.screens.clone().unwrap_or_default();
    let (mon_full, work_px) = match monitors.first() {
        Some(m) if desktop_mode => (m.rect, m.work),
        _ => primary_monitor(),
    };
    if !desktop_mode {
        let main = monitors.first().cloned().unwrap_or(crate::screens::Monitor { id: "fixture".into(), name: String::new(), n: 1, rect: mon_full, work: work_px, dpi: 96 });
        monitors = if fixture_screens.is_empty() {
            // The one test window, as always.
            let r = RECT { left: mon_full.left + 80, top: mon_full.top + 60, right: mon_full.left + 80 + 1600, bottom: mon_full.top + 60 + 1000 };
            vec![crate::screens::Monitor { id: "fixture-1".into(), name: String::new(), n: 1, rect: r, work: r, dpi: main.dpi }]
        } else {
            crate::screens::fixture_monitors(&fixture_screens, &main)
        };
    }
    if monitors.is_empty() {
        monitors.push(crate::screens::Monitor { id: "main".into(), name: String::new(), n: 1, rect: mon_full, work: work_px, dpi: 96 });
    }
    let test_rect = (!desktop_mode).then(|| monitors[0].rect);
    let over_wallpaper = args.over_wallpaper();
    let (hwnd, origin_px) = match create_surface_window(desktop_mode, mon_full, test_rect) {
        Ok(x) => x,
        Err(e) => {
            log::error!("cannot create the surface window: {e}");
            if desktop_mode && !args.no_hide {
                hide::restore();
            }
            return 3;
        }
    };
    // 2. The devices (made meanwhile: `pending_device`) and the surface.
    // (At sign-in the graphics driver can come late: tried again for a while before Explorer's
    // icons are shown, which are hidden still from the last session.)
    let gpu = {
        let tg = Instant::now();
        let limit = if real_desktop { 20.0 } else { 0.0 };
        let mut pending = Some(pending_device);
        loop {
            match pending.take().map(Gpu::from_pending).unwrap_or_else(Gpu::new) {
                Ok(g) => {
                    if tg.elapsed().as_secs_f64() > 0.5 {
                        log::info!("graphics device after {:.1} s", tg.elapsed().as_secs_f64());
                    }
                    break g;
                }
                Err(e) if tg.elapsed().as_secs_f64() < limit => {
                    log::warn!("no graphics device yet: {e}; trying again");
                    std::thread::sleep(std::time::Duration::from_millis(500));
                }
                Err(e) => {
                    log::error!("no graphics device: {e}; native icons stay visible");
                    if desktop_mode && !args.no_hide {
                        hide::restore();
                    }
                    return 3;
                }
            }
        }
    };
    log::info!("MEM after graphics devices: private/working set {:.1?} MB", mem_mb());
    let t_devices = t0.elapsed().as_secs_f64() * 1000.0;
    let dpi = GetDpiForWindow(hwnd).max(96);
    // (Another scale, to photograph it: tools/checks/widgets.py.)
    #[cfg(debug_assertions)]
    let dpi = std::env::var("DBX_DPI").ok().and_then(|v| v.parse().ok()).unwrap_or(dpi);
    let scale = dpi as f32 / 96.0;
    let mut cr = RECT::default();
    let _ = GetClientRect(hwnd, &mut cr);
    let (wpx, hpx) = ((cr.right - cr.left) as u32, (cr.bottom - cr.top) as u32);
    let surf = Surface::new(&gpu, hwnd, wpx, hpx, over_wallpaper).ok();
    let t_window = t0.elapsed().as_secs_f64() * 1000.0;
    let size_dip = (wpx as f32 / scale, hpx as f32 / scale);
    let work = if desktop_mode {
        Rect::new(
            (work_px.left - mon_full.left) as f32 / scale,
            (work_px.top - mon_full.top) as f32 / scale,
            (work_px.right - work_px.left) as f32 / scale,
            (work_px.bottom - work_px.top) as f32 / scale,
        )
    } else {
        Rect::new(0.0, 0.0, size_dip.0, size_dip.1)
    };
    let icon_dip = reg::desktop_icon_size() as f32;
    let icon_px = (icon_dip * scale).round() as u32;
    let cell_px = snap
        .as_ref()
        .filter(|s| s.cell_w > 0)
        .map(|s| (s.cell_w, s.cell_h))
        .unwrap_or(((icon_dip * 1.6 * scale) as u32, (icon_dip * 2.1 * scale) as u32));
    let grid = Grid::new(work, cell_px.0 as f32 / scale, cell_px.1 as f32 / scale);
    let font = icon_title_font();
    let label_tf = gpu.text_format(&font.0, font.1, false).expect("text format");
    // (In Glass boxes the names are in the font of their titles, a little stronger: they have less of a shadow there.)
    let label_tf_glass = crate::widgets::gfx::glass_fonts().then(|| gpu.text_format_weight("SF Pro Text", font.1, 500).ok()).flatten();
    // Explorer's label lines are 1.25 em apart (15 px for the 12 px default font).
    for tf in [Some(&label_tf), label_tf_glass.as_ref()].into_iter().flatten() {
        use windows::Win32::Graphics::DirectWrite::DWRITE_LINE_SPACING_METHOD_UNIFORM;
        let sp = (font.1 * 1.25 * scale).round() / scale;
        let _ = unsafe { tf.SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM, sp, sp * 0.8) };
    }
    set_look_metrics(&settings);
    let title_fam = if settings.look.title_font.is_empty() { font.0.clone() } else { settings.look.title_font.clone() };
    let tw = title_weight(&settings.look.title_weight);
    let title_tf = gpu.text_format_weight(&title_fam, settings.look.title_size, if tw >= 600 { 400 } else { (tw - 100).max(300) }).expect("text format");
    let title_tf_bold = gpu.text_format_weight(&title_fam, settings.look.title_size, tw).expect("text format");
    let title_line_h = (settings.look.title_size * 1.4).ceil();
    let tip_tf = gpu.text_format("Segoe UI Variable Small", 12.0, false).expect("text format");
    let search_tf = gpu.text_format("Segoe UI Variable Text", 14.0, false).expect("text format");
    let search_tf_small = gpu.text_format("Segoe UI Variable Small", 12.0, false).expect("text format");
    let search_tf_large = gpu.text_format("Segoe UI Variable Text", 16.0, false).expect("text format");
    let search_tf_glass = [12.0_f32, 13.0, 15.0, 17.0, 20.0, 24.0].map(|size| {
        let family = match (crate::widgets::gfx::glass_fonts(), size > 16.0) {
            (true, false) => "SF Pro Text",
            (true, true) => "SF Pro Display",
            (_, false) => "Segoe UI Variable Text",
            _ => "Segoe UI Variable Display",
        };
        gpu.text_format(family, size, false).expect("text format")
    });
    let az_tf = gpu.text_format("Segoe UI", 10.5, true).expect("text format");
    let az_bar_tf = gpu.text_format("Segoe UI", 11.5, false).expect("text format");
    let az_bar_on_tf = gpu.text_format("Segoe UI", 11.5, true).expect("text format");
    let glyph_tf = gpu.text_format("Segoe Fluent Icons", 12.0, false).or_else(|_| gpu.text_format("Segoe MDL2 Assets", 12.0, false)).expect("text format");
    let line_h = gpu.label(&label_tf, "Ag", 200.0, 100.0, 1, true).map(|l| deskboxes_render::text_height(&l)).unwrap_or(font.1 * 1.33);
    let t_text = t0.elapsed().as_secs_f64() * 1000.0;
    // One layout file for every screen setup (its screens' pages inside: `screens.rs`). Until
    // 0.1.3 there was one per main-screen size: that one is read the first time.
    let topology = LAYOUT_NAME.to_string();
    let legacy_topology = format!("primary-{}x{}-{}", mon_full.right - mon_full.left, mon_full.bottom - mon_full.top, dpi);
    let from_legacy = matches!(persist::layout_path(&paths.layouts, &topology).try_exists(), Ok(false)) && persist::layout_path(&paths.layouts, &legacy_topology).exists();
    let read_name = if from_legacy { legacy_topology.clone() } else { topology.clone() };
    if from_legacy {
        log::info!("layout: reading {legacy_topology} (from now on kept as {topology})");
        crate::saved::copy_legacy_saved(&paths, &legacy_topology, &topology);
    }
    let read = match layout_read.join() {
        Ok(r) if !from_legacy => r,
        _ => persist::load_layout_checked(&paths.layouts, &read_name),
    };
    let mut notices = Vec::new();
    let (mut lay, layout_access) = crate::saver::LayoutAccess::from_read(&persist::layout_path(&paths.layouts, &read_name), read);
    if let crate::saver::LayoutAccess::Fallback(kept) = &layout_access {
        notices.push(Notice::LayoutLost(kept.clone()));
    }
    crate::widgets::fit_sizes(&mut lay);
    if args.desktop_dir.is_none() && crate::token_elevated() {
        notices.push(Notice::Elevated);
    }
    let first_run = matches!(persist::layout_path(&paths.layouts, &read_name).try_exists(), Ok(false));
    let template_pending = args.first_run_template || (fresh_install && first_run && args.desktop_dir.is_none());
    if fresh_install && first_run && args.desktop_dir.is_none() {
        // A new install: setup asked about the usage ping (a quiet one didn't: it stays off).
        settings.telemetry.asked = true;
    }
    let seed: Vec<Item> = snap.as_ref().filter(|s| s.icon_px == icon_px).map(|s| s.items.clone()).unwrap_or_default();
    let first_icon_id = snap.as_ref().map(|s| s.icons.len() as u32).unwrap_or(0);
    let seeded = !seed.is_empty();
    let mut dirs = items::desktop_dirs(fixture.as_deref());
    if let (Some(_), Some(p)) = (&fixture, &args.public_dir) {
        dirs.push(items::DirSpec {
            path: p.clone(),
            source: Source::Public,
        });
    }
    let worker = worker::start(worker::Config {
        dirs: dirs.clone(),
        virtual_items: fixture.is_none(),
        icon_px,
        owner: hwnd.0 as isize,
        import_positions: first_run && fixture.is_none(),
        no_ui: args.no_ui_ops,
        seed,
        first_icon_id,
        types: paths.snapshot.with_file_name("icon-types.json"),
    });
    let light = reg::apps_use_light_theme();
    share_accent();
    let mut app = App {
        args,
        paths,
        settings,
        lang,
        t0,
        device: Default::default(),
        over_icons_checks: 0,
        icons_rebuilding: "",
        types_watch: 0,
        privacy_as: std::cell::Cell::new(None),
        msg_hwnd,
        hwnd,
        desktop_mode,
        gpu,
        surf,
        scale,
        mon: mon_full,
        origin_px,
        size_dip,
        work,
        grid,
        cell_px,
        icon_dip,
        icon_px,
        items: Default::default(),
        items_gen: 0,
        layout_gen: 0,
        prep_gen: u64::MAX,
        ahead_for: (u64::MAX, u64::MAX, false),
        folder_sorted: (u64::MAX, HashMap::new()),
        prep_queue: vec![],
        prep_queue_gen: u64::MAX,
        prep_pos: 0,
        settings_dirty: false,
        shown_cache: RefCell::new(HashMap::new()),
        paint_memo: RefCell::new(None),
        bitmaps: Default::default(),
        uploads: BTreeSet::new(),
        upload_retries: Default::default(),
        pictures_pending: false,
        pictures_asked: 0,
        icon_imgs: HashMap::new(),
        layout: lay,
        hist: History::default(),
        topology,
        legacy_topology,
        screens: vec![],
        cur: 0,
        paint_inactive: false,
        fs_dirty: (false, HashSet::new()),
        others_dirty: true,
        others_anim: false,
        others_other: false,
        others_on: vec![],
        screens_sig: crate::screens::signature(&monitors),
        expected_screens: monitors.len(),
        screens_tries: 0,
        fixture_screens,
        sel: Selection::default(),
        hover: None,
        hover_since: (Instant::now(), POINT::default()),
        drag: Drag::None,
        scroll: HashMap::new(),
        labels: Default::default(),
        label_widths: Default::default(),
        own_drag: None,
        label_bmps: Default::default(),
        items_drawn: Default::default(),
        uia_due: false,
        shadow_queue: Vec::new(),
        shadow_queued: Default::default(),
        views: Default::default(),
        label_tf,
        label_tf_glass,
        title_tf,
        title_tf_bold,
        font,
        line_h,
        title_line_h,
        title_fonts_own: Default::default(),
        wall: None,
        backdrops: HashMap::new(),
        glass_up: false,
        glass_plain: plain_glass(),
        keys_tries: 0,
        glass_asked: false,
        glass_late_n: 0,
        wall_pending: None,
        backdrop_down: BACKDROP_DOWN,
        liquid: Default::default(),
        watching: Default::default(),
        front: None,
        front_gone: None,
        wall_kept: 1,
        over_wallpaper,
        wall_unread: false,
        wall_live: false,
        live: Default::default(),
        wall_src: None,
        wall_sig: String::new(),
        wall_used: Default::default(),
        wall_grid: RefCell::new(None),
        fx_cache: RefCell::new(Default::default()),
        highlights: Default::default(),
        light,
        worker,
        host: None,
        host_child: None,
        host_starts: vec![],
        menu: None,
        menu_wait: None,
        menu_replay: None,
        menu_last_ask: None,
        nilesoft_ask: None,
        nilesoft_last: None,
        nilesoft_next: None,
        nilesoft_fallback: false,
        sort_after_rename: None,
        rename: None,
        returning: None,
        above_off: (0, 0),
        pick_req: None,
        saved_backdrops: None,
        drop_at: None,
        drop_hl: None,
        drop_slot: None,
        ole_fallback: false,
        pending_rename: None,
        pending_new: None,
        box_edit: None,
        settings_open_request: None,
        settings_asked: None,
        settings_shown: None,
        settings_again: None,
        settings_sent: String::new(),
        settings_view_sent: 0,
        settings_hold: false,
        settings_static_sent: None,
        saved_meta: RefCell::new(HashMap::new()),
        update_sent: String::new(),
        revealed: Vec::new(),
        pressed_roll_header: None,
        open_t: HashMap::new(),
        anim_last: None,
        pending_reveal: None,
        no_reveal: None,
        scroll_from: HashMap::new(),
        bars: Default::default(),
        hdr_btn: None,
        hdr_hover_t0: Instant::now(),
        tab_grow: None,
        btn_tip: None,
        tip_out: None,
        tip_win: None,
        tab_slide: None,
        vanishing: vec![],
        box_gone: vec![],
        box_new: vec![],
        appearing: Default::default(),
        moving: Default::default(),
        size_glide: None,
        hover_hdr: None,
        hdr_rooms: HashMap::new(),
        pending_tab: None,
        settings_page: None,
        settings_tab: None,
        pending_drop: None,
        right_menu: None,
        right_drag: false,
        right_drop: None,
        setup_answer,
        known_before_drop: BTreeSet::new(),
        stats: Stats::default(),
        scanned_once: false,
        desktop_whole: true,
        quitting: false,
        keep_hidden: false,
        hide_tries: 0,
        hide_after_scan: false,
        snapshot_dirty: false,
        grid_metrics_pending: false,
        pending_drop_page: None,
        pending_drop_names: vec![],
        replaying_menu: false,
        menu_wait_replay: false,
        menu_stage: "sent to",
        host_count: 0,
        host_starting: false,
        host_backoff: None,
        item_box: None,
        frame_ok: false,
        moved: Motion::default(),
        template_pending,
        undo_bar: None,
        undo_fonts: None,
        folder_title_hover: None,
        settings_undo: None,
        notices,
        layout_access,
        draw_times: Vec::new(),
        frame_marks: std::collections::VecDeque::new(),
        diag: false,
        drag_draw_times: Vec::new(),
        drag_intervals: Vec::new(),
        frame_times: Vec::new(),
        input_times: Vec::new(),
        input_at: None,
        last_drag_frame: None,
        taskbar_created: RegisterWindowMessageW(w!("TaskbarCreated")),
        preview_loose: None,
        preview_cache: None,
        room: None,
        box_want: None,
        box_want_slot: None,
        box_room: None,
        glide_boxes: BTreeSet::new(),
        box_glide_at: Default::default(),
        box_glide: Default::default(),
        glide: Default::default(),
        glide_at: Default::default(),
        no_glide: Default::default(),
        tab_anim: None,
        tab_lens: None,
        tab_from: 0,
        tab_background: (None, None),
        tab_departing: Vec::new(),
        pressed: vec![],
        thumbs: vec![],
        style_steps: None,
        anim_roll: false,
        tip: None,
        tip_tf,
        glyph_tf,
        search: Default::default(),
        color_pick: None,
        color_pick_pending: None,
        az_at: None,
        blend_motion: Default::default(),
        tucked: (false, Instant::now() - std::time::Duration::from_secs(5)),
        privacy_anim: None,
        above: None,
        above_had_front: false,
        above_drag: None,
        above_undim: None,
        above_rgn: vec![],
        hit_desk: false,
        pages: Default::default(),
        above_hotkey_ok: true,
        quick: None,
        quick_hotkey_ok: true,
        peek: None,
        peek_gen: 0,
        corner_since: None,
        folders_sent: vec![],
        wid: Default::default(),
        desk_dirs: dirs.iter().map(|d| d.path.display().to_string()).collect(),
        folder_back_hover: None,
        title_btn_hover: None,
        style_clip: None,
        blend_look: Default::default(),
        az_ind: None,
        az_tf,
        az_bar_tf,
        az_bar_on_tf,
        search_tf,
        search_tf_small,
        search_tf_large,
        search_tf_glass,
        tracking_leave: false,
        prefetched_sel: (BTreeSet::new(), None),
        host_prefetch: None,
        seeded,
    };
    let t_init = t0.elapsed().as_secs_f64() * 1000.0;
    if let Some(s) = snap {
        app.stats.snapshot_items = s.items.len();
        // Uploaded as they come into view (the first frame's before it is drawn), the rest
        // while idle: icons on other pages or scrolled away do not hold up the first frame.
        for (i, img) in s.icons.into_iter().enumerate() {
            app.uploads.insert(i as u32);
            app.icon_imgs.insert(i as u32, std::sync::Arc::new(img));
        }
        for it in s.items {
            app.items.insert(it.key.clone(), it);
            app.items_gen += 1;
        }
    }
    app.diag = app.args.diagnostics;
    let t_snapshot = t0.elapsed().as_secs_f64() * 1000.0;
    // The first scan asked for now, before the first frame: the worker takes it before that
    // frame's icons (sizes not in the snapshot), which at sign-in held it up for a second.
    app.folder_sync();
    let _ = app.worker.send(Req::Scan);
    // (A live wallpaper first: over one, the first frame need not wait for the picture.)
    app.live_start();
    app.watch_keys();
    app.start_wallpaper();
    let t_wall = t0.elapsed().as_secs_f64() * 1000.0;
    app.draw();
    // Shown only now, with its first frame: created visible, the empty surface covered the
    // desktop (gray) until the first frame, seconds at sign-in.
    // (Over Explorer's icon view, which may have come meanwhile.)
    if desktop_mode {
        let _ = SetWindowPos(app.hwnd, Some(HWND_TOP), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
    } else {
        let _ = ShowWindow(app.hwnd, SW_SHOW);
    }
    // Over a live wallpaper the glass shows a frame or two after the window: asked about again if
    // the compositor does not say so (`glass_late`).
    if app.glass_can() && !app.glass_up {
        let _ = SetTimer(Some(app.msg_hwnd), T_GLASS, 1500, None);
    }
    app.stats.first_paint_ms = t0.elapsed().as_secs_f64() * 1000.0;
    let since_sign_in = if real_desktop { seconds_since_sign_in().map(|s| s - t0.elapsed().as_secs_f64()) } else { None };
    log::info!(
        "PHASE startup_steps devices={t_devices:.0} window={t_window:.0} text={t_text:.0} init={t_init:.0} snapshot={t_snapshot:.0} wallpaper={t_wall:.0} shown={:.0} (ms since start){}",
        app.stats.first_paint_ms,
        since_sign_in.map(|s| format!("; started {s:.1} s after sign-in")).unwrap_or_default()
    );
    log::info!("MEM after first paint: private/working set {:.1?} MB", mem_mb());
    log::info!(
        "PHASE first_paint ms={:.1} snapshot_items={} desktop_mode={desktop_mode} dpi={dpi}",
        app.stats.first_paint_ms,
        app.stats.snapshot_items
    );

    app.screens = vec![crate::screens::ScreenRt::empty(monitors[0].clone())];
    app.add_other_screens(monitors);
    app.grid_metrics_soon(250);

    if desktop_mode && !app.args.no_hide && !app.all_frames_ready() && !IsWindowVisible(hide::listview()).as_bool() {
        hide::restore();
    }
    // 3. Hide native icons only after our first frame is on screen, and only if that frame shows
    //    the desktop's items (from the snapshot); otherwise after the first scan is drawn.
    if desktop_mode && !app.args.no_hide && app.stats.snapshot_items == 0 {
        app.hide_after_scan = true;
        log::info!("no snapshot: native icons stay until the first scan is drawn");
    } else if desktop_mode && !app.args.no_hide && !app.all_frames_ready() {
        app.hide_after_scan = true;
        log::warn!("the first frame was not drawn: native icons stay until a scan is drawn");
    } else if desktop_mode && !app.args.no_hide {
        let th = Instant::now();
        let s = hide::set_hidden(true);
        app.stats.hide_ms = th.elapsed().as_secs_f64() * 1000.0;
        log::info!("PHASE hide_icons ms={:.1} state={s:?}", app.stats.hide_ms);
        app.hide_again_if(&s);
    }
    if early {
        app.over_icons_checks = 30;
        SetTimer(Some(app.msg_hwnd), T_OVER_ICONS, 1000, None);
    }
    deskboxes_shell::watch::watch(dirs.iter().map(|d| d.path.clone()).collect(), |d| events::post(Ev::DirChanged(d.display().to_string())));
    // The shell host (menus, Settings), at below-normal priority, as soon as the first frame is
    // up and the first scan asked for. Always, Explorer's menus or not: started on demand,
    // Settings, the rename field and dialogs waited for it (the user turned that down, 2026-12-05).
    if !app.args.no_host {
        app.start_host();
    }
    crate::allow_dark_dialogs();
    if real_desktop {
        turnon::remove_verb();
        nilesoft::remove_old_verb();
        sync_explorer_menus(app.settings.explorer_menus, true);
        // Started at sign-in at above-normal priority (the logon task) so the desktop comes up
        // fast; back to normal once it is up (one-shot timer instead of a sleeping thread).
        SetTimer(Some(app.msg_hwnd), T_PRIORITY, 30_000, None);
    }
    let _ = windows::Win32::System::Ole::RegisterDragDrop(hwnd, &crate::droptarget::DropTarget::create(hwnd));
    app.types_watch = deskboxes_shell::icons::watch_types(app.msg_hwnd.0 as isize, crate::events::WM_APP_TYPES);
    app.watch_device();
    app.register_above_hotkey();
    app.register_quick_hotkey();
    app.above_poll();
    // (Beta versions turned on in a version before this one, with their warning: the ping too.)
    app.telemetry_for_beta();
    app.seal_source_keys();
    crate::update::start(app.paths.update.clone(), app.settings.update.auto, app.settings.update.beta);
    APP.with(|a| *a.borrow_mut() = Some(app));
    events::resume(msg_hwnd);

    let mut msg = MSG::default();
    'pump: while GetMessageW(&mut msg, None, 0, 0).as_bool() {
        if msg.message == WM_APP_DRAW || (msg.message == events::WM_APP_LIQUID && msg.wParam.0 == 0) {
            let handle = |m: &MSG| {
                let _ = TranslateMessage(m);
                DispatchMessageW(m);
            };
            if let Some(quit) = crate::anim::input_first(&msg, handle) {
                msg = quit;
                break 'pump;
            }
        }
        let _ = TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }
    let code = msg.wParam.0 as i32;
    APP.with(|a| {
        if let Some(app) = a.borrow_mut().as_mut() {
            app.shutdown();
        }
    });
    code
}

impl App {
    /// All context menu commands that open a settings editor use the same gear.
    pub(crate) const SETTINGS_GLYPH: &'static str = "\u{E713}";

    /// This monitor's entry in Explorer's list (`wallpaper::monitors`).
    fn monitor_of<'a>(&self, mons: &'a [wallpaper::MonitorWallpaper]) -> Option<&'a wallpaper::MonitorWallpaper> {
        mons.iter().find(|m| m.rect.left == self.mon.left && m.rect.top == self.mon.top).or(mons.first())
    }

    /// This monitor's wallpaper from Explorer's list (`IDesktopWallpaper`, read once for every
    /// screen): (file, position, color).
    fn monitor_wallpaper_in(&self, mons: &[wallpaper::MonitorWallpaper]) -> (String, i32, u32) {
        let m = self.monitor_of(mons).cloned();
        let (mut path, mut pos, color) = m.map(|m| (m.path, m.position, m.color)).unwrap_or_default();
        // DESKBOXES_WALLPAPER: a test copy on another picture (filled), for screenshots.
        if let Ok(p) = std::env::var("DESKBOXES_WALLPAPER") {
            path = p;
            pos = 4;
        }
        (path, pos, color)
    }

    /// How much smaller than on the screen the wallpaper is kept.
    fn wall_down(&self) -> u32 {
        if self.over_wallpaper {
            self.liquid_down().unwrap_or(self.backdrop_down)
        } else {
            1
        }
    }

    /// At start. Over a live wallpaper the compositor blurs what is behind the boxes: the first
    /// frame is not held up by reading the picture (seconds at sign-in, with the disk busy); it
    /// is read once it is ready, for the picture kept of the desktop.
    fn start_wallpaper(&mut self) {
        let busy = || WALL_PREFETCH.lock().ok().is_some_and(|g| g.as_ref().is_some_and(|h| !h.is_finished()));
        // (A still wallpaper: its blurred copy is the boxes' glass. Waited for a little; if it is
        // slower (not in the cache, the disk busy at sign-in), the first frame is drawn without it
        // and drawn again when it is there.)
        let t = Instant::now();
        while busy() && !(self.wall_live && !self.live.no_glass) && t.elapsed().as_millis() < 300 {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        if busy() {
            log::info!("wallpaper at start: the first frame does not wait for the wallpaper's picture (live: {})", self.wall_live);
            self.wall_pending = Some(crate::beat::now());
            unsafe {
                let _ = SetTimer(Some(self.msg_hwnd), T_WALL_PRE, 100, None);
            }
            return;
        }
        self.load_wallpaper();
    }

    /// `T_WALL_PRE` (killed at each tick, set again here while it is read): the picture read at
    /// start, once it is ready. Never waited for on this thread: after 15 s the reading is looked
    /// at once a second until it is done.
    pub fn wallpaper_pending(&mut self) {
        let Some(t) = self.wall_pending else { return };
        let busy = WALL_PREFETCH.lock().ok().is_some_and(|g| g.as_ref().is_some_and(|h| !h.is_finished()));
        if busy {
            let late = t.elapsed().as_secs() >= 15;
            unsafe {
                let _ = SetTimer(Some(self.msg_hwnd), T_WALL_PRE, if late { 1000 } else { 100 }, None);
            }
            return;
        }
        self.wall_pending = None;
        log::info!("wallpaper at start: its picture read {:.0} ms after the first frame", t.elapsed().as_secs_f64() * 1000.0);
        // (The main screen's: the picture read ahead is for it.)
        let cur = self.cur;
        self.use_screen(0);
        self.load_wallpaper();
        self.use_screen(cur);
        self.invalidate();
        self.draw();
    }

    pub fn load_wallpaper(&mut self) {
        // At start: what the prefetch thread read and decoded (see `start_wallpaper_prefetch`), for
        // the main screen only (it is that monitor's; another screen took it and waited for it).
        let pre = if self.cur == 0 && self.wall_pending.is_none() { WALL_PREFETCH.lock().ok().and_then(|mut g| g.take()).and_then(|h| h.join().ok()) } else { None };
        self.load_wallpaper_with(pre, None);
    }

    /// Show a wallpaper: `pre` read and decoded already (else here), `sig` its signature when
    /// known (`wallpaper_sig_in`).
    fn load_wallpaper_with(&mut self, pre: Option<WallPrefetch>, sig: Option<String>) {
        let (mw, mh) = ((self.mon.right - self.mon.left) as u32, (self.mon.bottom - self.mon.top) as u32);
        let t = Instant::now();
        let ms = |t: Instant| t.elapsed().as_secs_f64() * 1000.0;
        let prefetched = pre.is_some();
        let mut mons_read = None;
        let (path, pos, color, img, how) = match pre {
            Some(p) => {
                self.wall_kept = p.down;
                let img = p.img.and_then(|(im, o)| self.gpu.bitmap(&im).map_err(|e| log::warn!("wallpaper upload: {e}")).ok().map(|b| (b, o)));
                let how = format!("{} in {:.0} ms, waited {:.0} ms", if p.cached { "read from the cache" } else { "prefetched" }, p.ms, ms(t));
                (p.path, p.pos, p.color, img, how)
            }
            None => {
                let mons = wallpaper::monitors();
                let (path, pos, color) = self.monitor_wallpaper_in(&mons);
                mons_read = Some(mons);
                let t_info = ms(t);
                // Decoded at its on-screen size, never larger (or as small as the glass needs it).
                self.wall_kept = self.wall_down();
                let img = if path.is_empty() {
                    None
                } else {
                    let scale = self.gpu.image_size(&path).map(|(iw, ih)| wallpaper_scale(pos, iw, ih, mw as f32, mh as f32, self.wall_down())).unwrap_or(1.0).min(1.0);
                    self.gpu.load_image_scaled(&path, scale).map_err(|e| log::warn!("wallpaper {path}: {e}")).ok()
                };
                let how = format!("info {t_info:.0} ms, decoded {:.0} ms", ms(t) - t_info);
                (path, pos, color, img, how)
            }
        };
        let t_draw = Instant::now();
        let bg = deskboxes_render::rgba((color & 0xff) as u8, ((color >> 8) & 0xff) as u8, ((color >> 16) & 0xff) as u8, 1.0);
        // Explorer draws the wallpaper, and it shows through the desktop's windows. (A picture we
        // cannot read, a video say: what there is to see of it is blurred, as a live wallpaper's.)
        self.wall_unread = self.over_wallpaper && img.is_none() && !path.is_empty();
        self.wall = None;
        if !self.over_wallpaper {
            self.wall = self
                .gpu
                .offscreen(mw, mh, |dc| unsafe {
                    dc.d2d().Clear(Some(&bg));
                    if let Some((b, (ow, oh))) = &img {
                        let r = deskboxes_render::wallpaper_rect(pos, *ow as f32, *oh as f32, mw as f32, mh as f32);
                        deskboxes_render::draw_bitmap(dc, b, r, 1.0);
                    }
                    Ok(())
                })
                .map_err(|e| log::warn!("wallpaper surface: {e}"))
                .ok();
        }
        self.backdrops.clear();
        self.liquid.forget();
        *self.wall_grid.get_mut() = None;
        self.fx_cache.borrow_mut().clear();
        self.views.covers.fx.borrow_mut().clear();
        // The blurred copies are made from the small decoded picture. Where the wallpaper is drawn:
        // from it as drawn (`wall`: the picture laid out on the monitor at 1:1, over its color),
        // not from the decoded picture: that was a second full-screen bitmap kept only for them.
        // "Stretch" (2) lays `wall` out over the whole monitor, as it already is.
        self.wall_src = match (&self.wall, img) {
            (Some(w), Some(_)) => Some((Some((w.clone(), (mw, mh))), bg, 2, mw, mh)),
            (_, img) => Some((img, bg, pos, mw, mh)),
        };
        if let Some(s) = sig {
            self.wall_sig = s;
        } else if prefetched {
            // Read from the registry, not from Explorer: Explorer's answer is checked a little
            // later (`wallpaper_check`), when it is less busy and the desktop is on screen.
            self.wall_sig = String::new();
            unsafe {
                SetTimer(Some(self.msg_hwnd), T_WALLPAPER, 3000, None);
            }
        } else {
            let mons = mons_read.unwrap_or_else(wallpaper::monitors);
            self.wall_sig = self.wallpaper_sig_in(&mons);
        }
        let t_fx = ms(t_draw);
        // (Tests: a `--see-through` window's wallpaper taken for a live one, its glass the compositor's.)
        if self.over_wallpaper && !self.desktop_mode && (std::env::var_os("DESKBOXES_LIVE_GLASS").is_some() || test_desktop().is_some() && std::env::var_os("DBX_STILL").is_none()) {
            self.wall_live = true;
        }
        self.ensure_backdrops();
        log::info!(
            "wallpaper '{path}' pos={pos} backdrops={} ({how}; drawn and colors {t_fx:.0} ms, backdrops {:.0} ms); MEM private/working set {:.1?} MB",
            self.backdrops.len(),
            ms(t_draw) - t_fx,
            mem_mb()
        );
        self.wall_used = (path, pos, color);
        // (Home's map shows it.)
        self.settings_view_check();
    }

    /// Blurred copies of the wallpaper for the blur levels in use, made from the decoded
    /// wallpaper kept in memory (a blur slider used to read and decode the file per step).
    /// Levels no box uses any more are dropped.
    pub fn ensure_backdrops(&mut self) {
        // (Over a live wallpaper too, though the compositor blurs it once its glass shows: drawn
        // under the glass until then (`glass_up`), and in the picture of the desktop kept for the
        // next start (`still.rs`), which was otherwise never made again while Wallpaper Engine ran,
        // and a start showed one from days before. A few small copies: about 1 MB each.)
        // Only this screen's pages (every page on this monitor: the one beside slides in with its glass).
        let cur_scr = deskboxes_core::screens::current(&self.layout);
        let mut blurs = Vec::new();
        let mut blend = self.settings.icons.blend;
        for (page, b) in deskboxes_core::pages::all_boxes(&self.layout) {
            if self.multi_screen() && deskboxes_core::screens::screen_of(&self.layout, page) != cur_scr {
                continue;
            }
            if self.box_made(b).is_none() {
                blurs.push(b.style.blur as i32);
            }
            blend |= b.blending() == "on";
        }
        // A single, monitor-aligned blur shared by blended boxes and loose icon masks.
        if blend {
            blurs.push(crate::iconfx::BLEND_BLUR);
        }
        blurs.push(self.settings.default_style.blur as i32);
        blurs.extend(self.widget_blurs());
        let mut want: Vec<Behind> = blurs.into_iter().filter(|b| *b >= 1).map(Behind::Blur).collect();
        // (Glass is drawn piece by piece, from the wallpaper itself.)
        want.extend(self.widget_materials().chain(self.box_materials()).map(|m| self.made(m)).filter(|m| m.kind != deskboxes_render::Kind::Liquid).map(Behind::Made));
        self.ensure_liquid();
        self.backdrops.retain(|k, _| want.contains(k));
        let Some((img, bg, pos, mw, mh)) = self.wall_from() else { return };
        let mut seen = std::collections::HashSet::new();
        want.retain(|k| !self.backdrops.contains_key(k) && seen.insert(*k));
        let (mut made, mut failed) = (false, false);
        // (Each size of the wallpaper is made once.)
        let mut base: Option<(u32, Bitmap)> = None;
        want.sort_by_key(|k| self.behind_down(*k));
        for k in &want {
            match self.live_backdrop(*k) {
                Some(Ok(b)) => {
                    self.backdrops.insert(*k, b);
                    continue;
                }
                Some(Err(e)) => {
                    log::warn!("backdrop {k:?}: {e}");
                    failed = true;
                    continue;
                }
                None => {}
            }
            let down = self.behind_down(*k);
            if base.as_ref().is_none_or(|(d, _)| *d != down) {
                match self.gpu.wallpaper_base(img.as_ref().map(|(b, o)| (b, *o)), bg, pos, mw, mh, down) {
                    Ok(b) => base = Some((down, b)),
                    Err(e) => {
                        log::warn!("wallpaper base: {e}");
                        failed = true;
                        break;
                    }
                }
            }
            let Some((_, from)) = &base else { return };
            match self.make_behind(from, *k) {
                Ok(bm) => {
                    self.backdrops.insert(*k, bm);
                    made = true;
                }
                Err(e) => {
                    log::warn!("backdrop {k:?}: {e}");
                    failed = true;
                }
            }
        }
        drop(base);
        if made {
            self.gpu.trim();
        }
        if failed {
            self.draw_later();
        }
    }

    /// How much smaller than on the screen the copy `k` is. (Mica's shows no detail at all.)
    pub fn behind_down(&self, k: Behind) -> u32 {
        self.backdrop_down * if matches!(k, Behind::Made(m) if m.kind == deskboxes_render::Kind::Mica) { 4 } else { 1 }
    }

    /// The copy `k`, from what is behind as small as it is to be.
    pub fn make_behind(&self, base: &Bitmap, k: Behind) -> deskboxes_render::R<Bitmap> {
        let per = self.scale / self.behind_down(k) as f32;
        match k {
            Behind::Blur(b) => self.gpu.blurred_bitmap(base, b as f32 * per),
            Behind::Made(m) => self.gpu.material_copy(base, &m, m.blur() * per),
        }
    }

    /// What this monitor's wallpaper is now (file, its time and size, layout, color): a change
    /// means load it again. Windows does not always tell top-level windows (Settings ›
    /// Personalization). Another monitor's wallpaper changing does not change it.
    pub fn wallpaper_sig_in(&self, mons: &[wallpaper::MonitorWallpaper]) -> String {
        let Some(m) = self.monitor_of(mons) else { return "-".into() };
        let meta = std::fs::metadata(&m.path).ok();
        let t = meta.as_ref().and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_millis()).unwrap_or(0);
        let n = meta.map(|m| m.len()).unwrap_or(0);
        format!("{}|{t}|{n}|{}|{};", m.path, m.position, m.color)
    }

    /// The wallpaper may have changed (`mons`: Explorer's list, read once for every screen):
    /// decode it again off the UI thread if it did; the old one stays until it is ready.
    pub fn wallpaper_check(&mut self, mons: &[wallpaper::MonitorWallpaper]) {
        let sig = self.wallpaper_sig_in(mons);
        if sig == self.wall_sig {
            return;
        }
        // The first check after a start that drew the wallpaper the registry names: Explorer's
        // answer is the same one (the usual case), nothing to load again.
        let want = self.monitor_wallpaper_in(mons);
        if self.wall_sig.is_empty() && want == self.wall_used {
            self.wall_sig = sig;
            return;
        }
        log::info!("wallpaper changed");
        self.start_wallpaper_change(want, sig);
    }

    /// The same wallpaper read again, larger or smaller (`wall_down`).
    pub fn wallpaper_again(&mut self) {
        if !self.wall_used.0.is_empty() {
            self.start_wallpaper_change(self.wall_used.clone(), self.wall_sig.clone());
        }
    }

    /// Decode this monitor's new wallpaper on a thread of its own (`wallpaper_ready` shows it).
    fn start_wallpaper_change(&mut self, (path, pos, color): (String, i32, u32), sig: String) {
        static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let at = (self.mon.left, self.mon.top);
        let (mw, mh) = ((self.mon.right - self.mon.left) as f32, (self.mon.bottom - self.mon.top) as f32);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let down = self.wall_down();
        {
            let mut g = WALL_CHANGES.lock().unwrap_or_else(|p| p.into_inner());
            // (Already being decoded for this same change.)
            if g.iter().any(|c| c.at == at && c.sig == sig) {
                return;
            }
            g.retain(|c| c.at != at);
            g.push(WallChange { at, n, sig: sig.clone(), done: None });
        }
        let owner = self.msg_hwnd.0 as isize;
        let job = {
            let path = path.clone();
            move || {
                let t = Instant::now();
                let init = unsafe { windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED) };
                let img = decode_wallpaper(&path, pos, mw, mh, down);
                if init.is_ok() {
                    unsafe { windows::Win32::System::Com::CoUninitialize() };
                }
                let p = WallPrefetch { path, pos, color, img, down, ms: t.elapsed().as_secs_f64() * 1000.0, cached: false };
                let mut g = WALL_CHANGES.lock().unwrap_or_else(|p| p.into_inner());
                // (Dropped when a newer change for this monitor came meanwhile.)
                if let Some(c) = g.iter_mut().find(|c| c.at == at && c.n == n) {
                    c.done = Some(p);
                    drop(g);
                    unsafe {
                        let _ = PostMessageW(Some(HWND(owner as _)), crate::events::WM_APP_WALLPAPER, WPARAM(1), LPARAM(0));
                    }
                }
            }
        };
        if let Err(e) = std::thread::Builder::new().name("wallpaper".into()).spawn(job) {
            log::warn!("wallpaper: no thread ({e}): decoded here");
            WALL_CHANGES.lock().unwrap_or_else(|p| p.into_inner()).retain(|c| c.at != at);
            self.load_wallpaper_with(None, Some(sig));
            self.invalidate();
        }
    }

    /// Wallpapers decoded after a change (`start_wallpaper_change`): shown on their screens.
    pub fn wallpaper_ready(&mut self) {
        let mut done: Vec<((i32, i32), String, WallPrefetch)> = {
            let mut g = WALL_CHANGES.lock().unwrap_or_else(|p| p.into_inner());
            let (ready, waiting): (Vec<WallChange>, Vec<WallChange>) = std::mem::take(&mut *g).into_iter().partition(|c| c.done.is_some());
            *g = waiting;
            ready.into_iter().filter_map(|c| Some((c.at, c.sig, c.done?))).collect()
        };
        if done.is_empty() {
            return;
        }
        self.for_each_screen(|a| {
            if let Some(i) = done.iter().position(|d| d.0 == (a.mon.left, a.mon.top)) {
                let (_, sig, p) = done.remove(i);
                a.load_wallpaper_with(Some(p), Some(sig));
            }
        });
        self.invalidate();
    }

    /// The wallpaper's small blurred copy (`wall_grid`), made from the wallpaper kept.
    pub fn make_wall_grid(&self) -> WallGrid {
        const GRID: u32 = 16;
        let (img, bg, pos, mw, mh) = self.wall_from()?;
        self.gpu
            .blurred_wallpaper(img.as_ref().map(|(b, o)| (b, *o)), bg, pos, mw, mh, GRID, 40.0 * self.scale)
            .and_then(|b| self.gpu.pixels_of(&b))
            .map(|(w, h, px)| (w, h, px, GRID as f32))
            .map_err(|e| log::warn!("wallpaper colors: {e}"))
            .ok()
    }

    pub fn invalidate(&mut self) {
        self.others_dirty = true;
        crate::anim::request_frame();
    }

    /// A frame for a change only the screen in use shows (hover, a caret blink, a drag's
    /// feedback): the other screens are not drawn again for it.
    pub fn invalidate_local(&mut self) {
        crate::anim::request_frame();
    }

    // ---------------------------------------------------------------- geometry

    pub fn box_by_id(&self, id: u32) -> Option<&BoxModel> {
        self.layout.boxes.iter().find(|b| b.id == id)
    }

    /// Where a box's icons are: under its title (and an A–Z box's letter bar).
    pub fn content_rect(b: &BoxModel) -> Rect {
        let head = if b.view() == View::Details { crate::views::DETAILS_HEAD } else { 0.0 };
        let top = header_of(b) + crate::az::bar_h(b) + head;
        Rect::new(b.rect.x, b.rect.y + top, b.rect.w, (b.rect.h - top).max(0.0))
    }

    pub fn box_cols(&self, b: &BoxModel) -> usize {
        let m = self.metrics(Some(b));
        (((b.rect.w - 2.0 * PAD) / m.cell_w).floor() as usize).max(1)
    }

    /// Cell rects of the active tab's items of a box (scrolled; may extend past the content rect).
    pub fn box_item_cells(&self, b: &BoxModel) -> Vec<(ItemKey, Rect)> {
        self.box_cells_in(b, f32::MIN, f32::MAX).into_iter().map(|(_, k, r)| (k, r)).collect()
    }

    /// Like `box_item_cells`, only the rows reaching into `y0..y1` (what can be seen or hit):
    /// (index in the shown order, item, cell). A box of 800 icons shows about 50.
    pub fn box_cells_in(&self, b: &BoxModel, y0: f32, y1: f32) -> Vec<(usize, ItemKey, Rect)> {
        let Some(tab) = b.active() else { return vec![] };
        let m = self.metrics(Some(b));
        let cols = self.box_cols(b);
        let c = Self::content_rect(b);
        let used = cols as f32 * m.cell_w;
        let x0 = c.x + (c.w - used) / 2.0;
        let top = c.y + 2.0 - self.shown_scroll(b.id);
        // Icons dragged in their folder box: the order with them where they would go.
        let items = match &self.box_room {
            Some((id, _, order)) if *id == b.id => order.clone(),
            _ => self.shown_items(b, tab),
        };
        let ch = m.cell_h.max(1.0);
        // An A–Z box with letter dividers: each letter's icons from a row of their own.
        if let Some(secs) = self.az_sections(b) {
            let mut v = vec![];
            for s in secs {
                let sy = top + s.y + crate::az::DIV_H;
                let rows = (s.end - s.start).div_ceil(cols);
                if sy + rows as f32 * ch < y0 || sy > y1 {
                    continue;
                }
                let r0 = if y0 == f32::MIN { 0 } else { ((y0 - sy) / ch).floor().max(0.0) as usize };
                let r1 = if y1 == f32::MAX { rows } else { (((y1 - sy) / ch).floor().max(0.0) as usize + 1).min(rows) };
                for i in (s.start + r0 * cols).min(s.end)..(s.start + r1 * cols).min(s.end) {
                    let li = i - s.start;
                    if let Some(k) = items.get(i) {
                        v.push((i, k.clone(), Rect::new(x0 + (li % cols) as f32 * m.cell_w, sy + (li / cols) as f32 * m.cell_h, m.cell_w, m.cell_h)));
                    }
                }
            }
            return v;
        }
        let first_row = if y0 == f32::MIN { 0 } else { ((y0 - top) / ch).floor().max(0.0) as usize };
        let last_row = if y1 == f32::MAX { usize::MAX } else { ((y1 - top) / ch).floor().max(0.0) as usize };
        let start = first_row.saturating_mul(cols).min(items.len());
        let end = last_row.saturating_add(1).saturating_mul(cols).min(items.len());
        (start..end)
            .map(|i| {
                (
                    i,
                    items[i].clone(),
                    Rect::new(x0 + (i % cols) as f32 * m.cell_w, top + (i / cols) as f32 * m.cell_h, m.cell_w, m.cell_h),
                )
            })
            .collect()
    }

    /// Where items dropped at `p` go in a box: the insertion index among the shown items and
    /// the top-left of the slot (for the insertion marker).
    pub fn box_drop_slot(&self, b: &BoxModel, p: Pt) -> (usize, Pt) {
        let m = self.metrics(Some(b));
        let cols = self.box_cols(b);
        let c = Self::content_rect(b);
        let x0 = c.x + (c.w - cols as f32 * m.cell_w) / 2.0;
        let y0 = c.y + 2.0 - self.shown_scroll(b.id);
        let n = b.active().map(|t| t.items.iter().filter(|k| self.items.contains_key(*k)).count()).unwrap_or(0);
        // One column of rows: above or below a row (by its middle); else between two cells.
        let (row, col) = if m.row() && cols == 1 {
            (((p.y - y0) / m.cell_h).round().max(0.0) as usize, 0)
        } else {
            (((p.y - y0) / m.cell_h).floor().max(0.0) as usize, (((p.x - x0) / m.cell_w).round().max(0.0) as usize).min(cols))
        };
        let i = (row * cols + col).min(n);
        let (r, cc) = if i == row * cols + col { (row, col) } else { (i / cols, i % cols) };
        (
            i,
            Pt {
                x: x0 + cc as f32 * m.cell_w,
                y: y0 + r as f32 * m.cell_h,
            },
        )
    }

    /// An item the dragged items would be dropped *into* (a folder, a program, an archive): only
    /// while the pointer is on its icon, so dropping next to it in a box just places the items.
    pub fn drop_onto_item(&self, p: Pt, keys: &[ItemKey]) -> Option<ItemKey> {
        let key = self.onto_icon(p, keys)?;
        let it = self.items.get(&key)?;
        let ext = std::path::Path::new(&it.parsing_name).extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
        let accepts = it.is_folder() || matches!(ext.as_str(), "exe" | "lnk" | "zip" | "bat" | "cmd") || is_recycle_bin(&it.parsing_name);
        (accepts && !self.makes_way(&key, keys)).then_some(key)
    }

    /// Programs and folders dragged onto a program are being put in order, not opened with it: the
    /// program makes way for them as any other icon. (In boxes full of shortcuts hardly any did.)
    pub fn makes_way(&self, onto: &ItemKey, keys: &[ItemKey]) -> bool {
        let program = |i: &Item| matches!(i.ext.trim_start_matches('.').to_ascii_lowercase().as_str(), "exe" | "lnk" | "url" | "bat" | "cmd" | "appref-ms");
        let onto = self.items.get(onto).is_some_and(|i| !i.is_folder() && !is_recycle_bin(&i.parsing_name) && program(i));
        onto && keys.iter().all(|k| self.items.get(k).is_some_and(|i| i.is_folder() || i.kind == ItemKind::Virtual || program(i)))
    }

    /// The icon (not one of `keys`) whose own picture is under `p`: what a drop there goes onto
    /// (a folder, a program), not in next to.
    pub fn onto_icon(&self, p: Pt, keys: &[ItemKey]) -> Option<ItemKey> {
        let mut cell = None;
        let Hit::Item { key, in_box } = self.hit_test_with_cell(p, &mut cell) else { return None };
        if keys.contains(&key) {
            return None;
        }
        let cell = cell?;
        let m = self.metrics_of(in_box);
        let (icon, _) = self.item_parts(&key, cell, false, &m);
        // Only the icon itself takes the drop, not the room around it: the gap between two
        // icons is where they go in between (Explorer's insertion).
        let zone = if m.row() {
            Rect::new(cell.x, cell.y + cell.h * 0.25, cell.w, cell.h * 0.5)
        } else {
            let side = (cell.w * 0.2).max(10.0);
            let x0 = icon.x.max(cell.x + side);
            let x1 = icon.right().min(cell.right() - side);
            Rect::new(x0, icon.y, (x1 - x0).max(4.0), icon.h)
        };
        zone.contains(p).then_some(key)
    }

    /// A drop on the loose grid at `p` that goes in between icons: the cell under the pointer
    /// has another icon, so the dropped ones go before it or after it and the icons after move
    /// along their line (never to another one). In a row of icons (neighbours left or right,
    /// none above or below; the dragged icons count, where they were): left half before, right
    /// half after, and the row moves to the right. Otherwise in a column: upper half before,
    /// lower half after, and the column moves down. Returns the cell and whether it is a row.
    /// None: an ordinary move.
    pub fn grid_insert_at(&self, p: Pt, keys: &[ItemKey]) -> Option<(Cell, (i32, i32))> {
        if self.drop_box(p).is_some() {
            return None;
        }
        let g = &self.grid;
        let fx = (p.x - g.origin.x) / g.cell_w;
        let fy = (p.y - g.origin.y) / g.cell_h;
        let under = Cell { col: fx.floor() as i32, row: fy.floor() as i32 };
        if under.col < 0 || under.col >= g.cols || under.row < 0 || under.row >= g.rows {
            return None;
        }
        let others: std::collections::HashSet<Cell> = self.layout.loose.iter().filter(|(k, _)| !keys.contains(k) && self.items.contains_key(*k)).map(|(_, c)| *c).collect();
        if !others.contains(&under) {
            return None;
        }
        let all: std::collections::HashSet<Cell> = self.layout.loose.iter().filter(|(k, _)| self.items.contains_key(*k)).map(|(_, c)| *c).collect();
        let near = |dc: i32, dr: i32| all.contains(&Cell { col: under.col + dc, row: under.row + dr });
        // Along a row or down a column: moved within its own row, the row; within its own
        // column, the column (in a block of icons a move to the side pushed the column down,
        // round 13). From elsewhere: a row of icons or a column of them; in a block (or alone),
        // the nearer edge of the icon under the pointer, its sides or its top and bottom.
        let olds: Vec<Cell> = keys.iter().filter_map(|k| self.layout.loose.get(k)).copied().collect();
        let along = if olds.iter().any(|o| o.row == under.row) {
            true
        } else if olds.iter().any(|o| o.col == under.col) {
            false
        } else {
            match (near(-1, 0) || near(1, 0), near(0, -1) || near(0, 1)) {
                (true, false) => true,
                (false, true) => false,
                _ => (fx - fx.floor() - 0.5).abs() > (fy - fy.floor() - 0.5).abs(),
            }
        };
        // The line between two icons the pointer is nearest to.
        let b = if along { fx.round() as i32 } else { fy.round() as i32 };
        // Moved along its own line, toward the end: the icons it passes move back into the cell
        // it left, the same as when it moves toward the start (they moved on past it, leaving
        // its cell empty, round 13). Otherwise the icons from the line on move on.
        let back = keys.iter().filter_map(|k| self.layout.loose.get(k)).any(|o| if along { o.row == under.row && o.col < b } else { o.col == under.col && o.row < b });
        match (along, back) {
            (true, true) => Some((Cell { col: b - 1, row: under.row }, (-1, 0))),
            (true, false) => (b < g.cols).then_some((Cell { col: b, row: under.row }, (1, 0))),
            (false, true) => Some((Cell { col: under.col, row: (b - 1).clamp(0, g.rows - 1) }, (0, -1))),
            (false, false) => Some((Cell { col: under.col, row: b.clamp(0, g.rows - 1) }, (0, 1))),
        }
    }

    /// Our icons dragged to `p` (None: the drag left or ended): in between two loose icons,
    /// after a moment there, those make room as the drop would place them (a phone's home
    /// screen); onto an icon that takes them in (a folder, a program), a box or open space,
    /// nothing moves.
    pub fn make_room(&mut self, p: Option<Pt>, keys: &[ItemKey]) {
        // In a box: its order. Worked out only when the slot under the pointer changes (moves
        // inside one slot, many per second, reuse it).
        let slot = p.and_then(|p| self.box_room_slot(p, keys));
        let reuse = slot.is_some() && slot == self.box_want_slot && self.box_want.as_ref().is_some_and(|(_, k, _)| k.as_slice() == keys);
        let bw = if reuse { None } else { slot.and_then(|(id, at, ..)| self.box_room_build(id, at, keys).map(|o| (id, keys.to_vec(), std::rc::Rc::new(o)))) };
        let at = if reuse || bw.is_some() { None } else { p.filter(|p| self.drop_onto_item(*p, keys).is_none()).and_then(|p| self.grid_insert_at(p, keys)) };
        let same_grid = at == self.room.as_ref().map(|(_, c, r)| (*c, *r));
        let same_box = reuse || bw.as_ref().map(|(i, _, o)| (*i, o)) == self.box_want.as_ref().map(|(i, _, o)| (*i, o));
        if same_grid && same_box {
            self.box_want_slot = if self.box_want.is_some() { slot } else { None };
            return;
        }
        self.room = at.map(|(c, dir)| (keys.to_vec(), c, dir));
        if !reuse {
            self.box_want = bw;
        }
        self.box_want_slot = if self.box_want.is_some() { slot } else { None };
        if self.room.is_none() && self.preview_loose.take().is_some() {
            self.invalidate();
        }
        if self.box_want.is_none() && self.box_room.take().is_some() {
            self.invalidate();
        }
        if self.room.is_some() || self.box_want.is_some() {
            // (A moment, so that icons only passed on the way elsewhere stay; hardly any once they move.)
            let ms = if self.box_room.is_some() || self.preview_loose.is_some() { 30 } else { 80 };
            unsafe {
                SetTimer(Some(self.msg_hwnd), T_ROOM, ms, None);
            }
        }
    }

    /// The pointer stayed where the dragged icons would go in: the icons there move aside.
    fn room_due(&mut self) {
        if self.own_drag.is_none() && !matches!(self.drag, Drag::Items { .. }) {
            self.room = None;
            self.box_want = None;
            return;
        }
        if let Some(bw) = self.box_want.clone() {
            // Where its icons are now, so they glide from there.
            if self.glide_boxes.insert(bw.0) {
                self.track_box_glides();
            }
            self.box_room = Some(bw);
            self.invalidate();
        }
        let Some((keys, at, dir)) = self.room.clone() else { return };
        let mut l = self.placement_copy();
        layout::insert_along(&mut l, &keys, at, dir, &self.grid);
        layout::settle(&mut l, &self.grid);
        // The gap stays empty: the dragged icons go there only when dropped (they are with the
        // pointer). They stay where they were, unless an icon making room moved in there.
        let dragged: HashSet<&ItemKey> = keys.iter().collect();
        let others: HashSet<Cell> = l.loose.iter().filter(|(k, _)| !dragged.contains(k)).map(|(_, c)| *c).collect();
        for k in &keys {
            match self.layout.loose.get(k) {
                Some(c) if !others.contains(c) => {
                    l.loose.insert(k.clone(), *c);
                }
                _ => {
                    l.loose.remove(k);
                }
            }
        }
        self.preview_loose = Some(l.loose);
        self.invalidate();
    }

    /// Box under the pointer for a drop (body, header or one of its items).
    pub fn drop_box(&self, p: Pt) -> Option<u32> {
        match self.hit_test(p) {
            Hit::BoxBody { id } | Hit::Header { id, .. } | Hit::Item { in_box: Some(id), .. } | Hit::Edge { id, .. } => Some(id),
            _ => None,
        }
    }

    /// Where a box is scrolled as drawn now (gliding to its scroll position).
    pub fn shown_scroll(&self, id: u32) -> f32 {
        let to = self.scroll.get(&id).copied().unwrap_or(0.0);
        let s = match self.scroll_from.get(&id) {
            Some((from, t0)) if self.settings.extras.smooth_scroll => from + (to - from) * ease_out(t0.gone() / SCROLL_S),
            _ => to,
        };
        // "Hide the others" leaves fewer rows: never scrolled past them.
        match self.box_by_id(id) {
            Some(b) if self.search_hides_in(b.id) => s.min(self.max_scroll(b)),
            _ => s,
        }
    }

    /// Scroll a box to `s` (gliding there from where it is drawn now, unless turned off).
    pub fn scroll_to(&mut self, id: u32, s: f32) {
        let from = self.shown_scroll(id);
        self.scroll.insert(id, s);
        if self.settings.extras.smooth_scroll && (from - s).abs() > 0.5 {
            self.scroll_from.insert(id, (from, crate::beat::now()));
            crate::anim::set(true);
        } else {
            self.scroll_from.remove(&id);
        }
        self.invalidate();
    }

    pub fn scroll_animating(&self) -> bool {
        self.scroll_from.values().any(|(_, t0)| t0.gone() < SCROLL_S)
    }

    pub fn max_scroll(&self, b: &BoxModel) -> f32 {
        let n = b.active().map(|t| self.shown_items(b, t).len()).unwrap_or(0);
        let cols = self.box_cols(b);
        let ch = self.metrics(Some(b)).cell_h;
        let h = match self.az_sections(b) {
            Some(s) => crate::az::sections_h(&s, cols, ch),
            None => n.div_ceil(cols) as f32 * ch,
        };
        (h + 4.0 - Self::content_rect(b).h).max(0.0)
    }

    /// Every visible item with its cell rect and box, in display order (loose grid in
    /// column-major order, then boxes).
    pub fn visible_cells(&self) -> Vec<(ItemKey, Rect, Option<u32>)> {
        let mut loose: Vec<(&ItemKey, &Cell)> = if self.is_tucked(None) {
            Vec::new()
        } else {
            self.layout.loose.iter().filter(|(k, _)| self.items.contains_key(*k)).collect()
        };
        loose.sort_by_key(|(_, c)| self.grid.index_of(**c));
        let mut v: Vec<(ItemKey, Rect, Option<u32>)> = loose.into_iter().map(|(k, c)| (k.clone(), self.grid.cell_rect(*c), None)).collect();
        for b in &self.layout.boxes {
            if self.is_tucked(Some(b)) || !self.fully_open(b) {
                continue;
            }
            v.extend(self.box_item_cells(b).into_iter().map(|(k, r)| (k, r, Some(b.id))));
        }
        v
    }

    /// Prepare visible rows before painting, including the first frame of a roll-down.
    /// Hit testing and selection still use fully open boxes only.
    pub fn cells_in_view(&self) -> Vec<(ItemKey, Rect, Option<u32>)> {
        let mut v: Vec<(ItemKey, Rect, Option<u32>)> = self
            .layout
            .loose
            .iter()
            .filter(|(k, _)| self.items.contains_key(*k))
            .map(|(k, c)| (k.clone(), self.grid.cell_rect(*c), None))
            .collect();
        for b in &self.layout.boxes {
            let open = self.openness(b);
            if open <= 0.0 {
                continue;
            }
            let c = Self::content_rect(b);
            let bottom = if open >= 0.999 {
                c.bottom()
            } else {
                roll_prep_bottom(header_of(b), b.rect, self.sized_rect(b).h, open, self.metrics(Some(b)).cell_h)
            };
            if bottom > c.y {
                v.extend(self.box_cells_in(b, c.y, bottom).into_iter().map(|(_, k, r)| (k, r, Some(b.id))));
            }
        }
        v
    }

    /// What the rolled-up boxes show first when they roll down: each one's first screenful, as
    /// scrolled (no more: only what is likely to be seen).
    pub fn cells_rolled_up(&self) -> Vec<(ItemKey, Rect, Option<u32>)> {
        let mut v = vec![];
        for b in &self.layout.boxes {
            if self.fully_open(b) {
                continue;
            }
            let c = Self::content_rect(b);
            v.extend(self.box_cells_in(b, c.y, c.bottom()).into_iter().take(120).map(|(_, k, r)| (k, r, Some(b.id))));
        }
        v
    }

    /// Grid cell under a point, without clamping to the grid (a drop may want a cell off it).
    fn grid_cell_unclamped(&self, p: Pt) -> Cell {
        let g = &self.grid;
        Cell {
            col: ((p.x - g.origin.x) / g.cell_w).floor() as i32,
            row: ((p.y - g.origin.y) / g.cell_h).floor() as i32,
        }
    }

    pub fn order(&self) -> Vec<ItemKey> {
        self.visible_cells().into_iter().map(|(k, _, _)| k).collect()
    }

    /// The selected icons in display order, the focused one first: `sel.ordered(&order())`
    /// without laying out every icon on the desktop for it (a menu for one icon went through
    /// every row of every open box first). Loose icons by their cell, then each open box's.
    pub fn selected_in_order(&self) -> Vec<ItemKey> {
        self.selected_in_order_from(self.sel.focus.as_ref())
    }

    /// The selection in order with `first` (the focused item, or the one a right-click is about
    /// to focus) at the front: the order the menu is asked for in.
    fn selected_in_order_from(&self, first: Option<&ItemKey>) -> Vec<ItemKey> {
        let set = &self.sel.set;
        if set.is_empty() {
            return vec![];
        }
        // (The set is in key order, as the loose map is: equal cells keep that order.)
        let mut loose: Vec<(i32, &ItemKey)> = set
            .iter()
            .filter_map(|k| self.layout.loose.get(k).filter(|_| self.items.contains_key(k)).map(|c| (self.grid.index_of(*c), k)))
            .collect();
        loose.sort_by_key(|(i, _)| *i);
        let mut v: Vec<ItemKey> = loose.into_iter().map(|(_, k)| k.clone()).collect();
        if v.len() < set.len() {
            for b in &self.layout.boxes {
                if !self.fully_open(b) {
                    continue;
                }
                let Some(tab) = b.active() else { continue };
                let items = match &self.box_room {
                    Some((id, _, order)) if *id == b.id => order.clone(),
                    _ => self.shown_items(b, tab),
                };
                v.extend(items.iter().filter(|k| set.contains(*k)).cloned());
            }
        }
        if let Some(f) = first {
            if let Some(i) = v.iter().position(|k| k == f) {
                let k = v.remove(i);
                v.insert(0, k);
            }
        }
        v
    }

    /// Icon rect and label rect of an item in a cell (of a box with metrics `m`).
    pub fn item_parts(&self, key: &ItemKey, cell: Rect, full: bool, m: &crate::views::Metrics) -> (Rect, Rect) {
        self.item_parts_with(cell, m, || self.label_height(key, cell.w - 4.0, full, m.glass))
    }

    /// The same, `height` being its name's under the icon (not asked for in the row views).
    pub fn item_parts_with(&self, cell: Rect, m: &crate::views::Metrics, height: impl FnOnce() -> f32) -> (Rect, Rect) {
        if m.row() {
            return self.row_parts(cell, m);
        }
        if m.view == deskboxes_core::model::View::Covers {
            return crate::covers::cover_parts(cell, height());
        }
        // Where Explorer puts them (measured on its own desktop): the icon 7 DIPs into the cell,
        // the label 3 DIPs under it.
        let icon = Rect::new(cell.x + (cell.w - m.icon) / 2.0, cell.y + 7.0, m.icon, m.icon);
        let lw = cell.w - 4.0;
        // (A shade of its own behind the icon needs room above its name.)
        let gap = if self.settings.select.apart() { 7.0 } else { 3.0 };
        (icon, Rect::new(cell.x + 2.0, icon.bottom() + gap, lw, height()))
    }

    pub fn label_height(&self, key: &ItemKey, w: f32, full: bool, glass: bool) -> f32 {
        self.height_of(self.labels.get(&App::lkey(key, w, full, crate::views::Line { row: false, glass })), full)
    }

    /// The height of a name under its icon (`l` None: not laid out yet).
    pub fn height_of(&self, l: Option<&Label>, full: bool) -> f32 {
        l.map_or(self.line_h * if full { 1.0 } else { 2.0 }, |l| l.h)
    }

    /// The name's layout as `label_spec` says (a row view's one line, or under the icon).
    pub fn label_for(&mut self, key: &ItemKey, w: f32, full: bool, line: crate::views::Line) -> Option<TextLayout> {
        if line.row {
            self.row_label(key, w, line)
        } else {
            self.label_layout(key, w, full, line)
        }
    }

    pub fn label_layout(&mut self, key: &ItemKey, w: f32, full: bool, line: crate::views::Line) -> Option<TextLayout> {
        let k = App::lkey(key, w, full, line);
        if let Some(l) = self.labels.get(&k) {
            return Some(l.l.clone());
        }
        let text = self.items.get(key)?.display_name.clone();
        let l = self.gpu.label(self.name_tf(line), &text, w, self.line_h, if full { 0 } else { 2 }, true).ok()?;
        self.remember_label(k, l.clone());
        Some(l)
    }

    /// Keep a label layout. An icon keeps them for a few widths only (a box being resized meets
    /// a new width on every move): the width used longest ago goes, with its shadow pictures.
    pub fn remember_label(&mut self, k: (ItemKey, bool, i32), l: TextLayout) {
        const WIDTHS: usize = 4;
        let ws = self.label_widths.entry(k.0.clone()).or_default();
        if let Some(i) = ws.iter().position(|w| *w == k.2) {
            ws.remove(i);
        }
        ws.push(k.2);
        if ws.len() > WIDTHS {
            let old = ws.remove(0);
            for full in [false, true] {
                let gone = (k.0.clone(), full, old);
                self.labels.remove(&gone);
                self.label_bmps.remove(&gone);
                for s in &mut self.screens {
                    s.label_bmps.remove(&gone);
                }
            }
        }
        let h = deskboxes_render::text_height(&l);
        self.labels.insert(k, Label { l, h });
    }

    /// Forget the labels of these icons (renamed or gone), on every screen.
    pub fn forget_labels(&mut self, keys: &HashSet<ItemKey>) {
        if keys.is_empty() {
            return;
        }
        self.labels.retain(|k, _| !keys.contains(&k.0));
        self.label_bmps.forget(keys);
        for s in &mut self.screens {
            s.label_bmps.forget(keys);
        }
        self.label_widths.retain(|k, _| !keys.contains(k));
    }

    pub fn hit_rect(&self, key: &ItemKey, cell: Rect, m: &crate::views::Metrics) -> Rect {
        if m.row() {
            return Rect::new(cell.x + 1.0, cell.y + 1.0, cell.w - 2.0, cell.h - 2.0);
        }
        let full = self.is_full_label(key);
        let (i, l) = self.item_parts(key, cell, full, m);
        Rect::new(cell.x + 1.0, i.y - 2.0, cell.w - 2.0, l.bottom() - i.y + 4.0)
    }

    pub fn is_full_label(&self, key: &ItemKey) -> bool {
        self.sel.focus.as_ref() == Some(key) && self.sel.is_selected(key)
    }

    // ---------------------------------------------------------------- roll-up

    /// Which screen (work area) edges a box touches.
    pub fn dock(&self, b: &BoxModel) -> Dock {
        let (w, e) = (self.work, 2.0);
        Dock {
            top: b.rect.y <= w.y + e,
            bottom: b.rect.bottom() >= w.bottom() - e,
            left: b.rect.x <= w.x + e,
            right: b.rect.right() >= w.right() - e,
        }
    }

    fn auto_edge(&self, b: &BoxModel) -> bool {
        let d = self.dock(b);
        self.settings.rollup.edges && (d.top || d.bottom)
    }

    pub fn rolls_up(&self, b: &BoxModel) -> bool {
        b.rolls_up(self.auto_edge(b))
    }

    pub(crate) fn boxes_in_z_order(&self) -> impl DoubleEndedIterator<Item = &BoxModel> {
        roll_stack(&self.layout.boxes, self.revealed.last().copied(), |b| {
            self.rolls_up(b) && (self.revealed.contains(&b.id) || self.openness(b) > 0.0)
        })
    }

    /// Only the frontmost visible box can receive pointer input, including its controls.
    pub(crate) fn box_at(&self, p: Pt, margin: f32, except: Option<u32>) -> Option<(&BoxModel, Rect)> {
        self.boxes_in_z_order().rev().find_map(|b| {
            if Some(b.id) == except || self.is_tucked(Some(b)) {
                return None;
            }
            let r = self.shown_rect(b);
            (r.inflate(margin).contains(p) && self.search_box_gone(b) <= 0.5).then_some((b, r))
        })
    }

    pub(crate) fn want_open(&self, b: &BoxModel) -> bool {
        let busy = matches!(self.drag, Drag::MoveBox { id, .. } | Drag::Resize { id, .. } if id == b.id)
            || matches!(self.drag, Drag::Bar { bar: crate::scrollbar::Bar::Box(s), .. } if s == b.id)
            || self.box_edit.as_ref().map(|e| e.id == b.id).unwrap_or(false);
        !self.rolls_up(b) || busy || (!self.search_hiding_all() && self.revealed.contains(&b.id)) || self.search_holds_open(b)
    }

    /// How far open a box is drawn (eased), 0 = title only.
    pub fn openness(&self, b: &BoxModel) -> f32 {
        self.open_t.get(&b.id).map_or_else(|| if self.want_open(b) { 1.0 } else { 0.0 }, |s| s.at)
    }

    pub fn fully_open(&self, b: &BoxModel) -> bool {
        self.openness(b) >= 0.999
    }

    /// The box as drawn now: its title bar plus the open part. A box docked at the bottom
    /// keeps its title at the bottom when rolled up and opens upward.
    pub fn shown_rect(&self, b: &BoxModel) -> Rect {
        let br = self.sized_rect(b);
        let h = roll_height(header_of(b), br.h, self.openness(b));
        let d = self.dock(b);
        let o = self.snap_offset(b.id);
        // Keep the bottom anchored even if roll-up is disabled mid-animation.
        if d.bottom && !d.top {
            Rect::new(br.x + o.x, br.bottom() - h + o.y, br.w, h)
        } else {
            Rect::new(br.x + o.x, br.y + o.y, br.w, h)
        }
    }

    /// A box's rect as drawn while it is resized: gliding from the last size to the new one.
    pub fn sized_rect(&self, b: &BoxModel) -> Rect {
        match self.size_glide {
            Some((id, from, t0)) if id == b.id => lerp_rect(from, b.rect, ease_out(t0.gone() / SIZE_GLIDE_S)),
            _ => b.rect,
        }
    }

    /// Where a snapping box is drawn relative to its rect (gliding to 0).
    pub fn snap_offset(&self, id: u32) -> Pt {
        self.moving.offset(Moved::Box(id))
    }

    pub fn snap_animating(&self) -> bool {
        self.moving.animating()
            || self.size_glide.map(|(_, _, t0)| t0.gone() < SIZE_GLIDE_S).unwrap_or(false)
    }

    /// Advance the roll animations (called per frame); keeps frames coming while one runs.
    pub fn step_roll_anim(&mut self) {
        let now = crate::beat::now();
        let dt = self.anim_last.map(|t| now.duration_since(t).as_secs_f32()).unwrap_or(0.0).min(0.05);
        let targets: Vec<(u32, f32)> = self.layout.boxes.iter().map(|b| (b.id, if self.want_open(b) { 1.0 } else { 0.0 })).collect();
        self.open_t.retain(|id, _| targets.iter().any(|(t, _)| t == id));
        let mut active = false;
        for (id, tgt) in targets {
            let s = self.open_t.entry(id).or_insert(crate::pace::Spring::resting(tgt));
            if s.at != tgt {
                active |= s.step(tgt, dt);
            }
        }
        self.anim_last = if active { Some(now) } else { None };
        self.anim_roll = active;
    }

    /// The loose icons where they are (or would settle with the box being dragged).
    pub fn loose_view(&self) -> &std::collections::BTreeMap<ItemKey, Cell> {
        self.preview_loose.as_ref().unwrap_or(&self.layout.loose)
    }

    /// Start glides for loose icons whose cell changed since the last frame (not ones the user
    /// just dropped, nor new ones), and drop finished glides.
    pub fn update_glides(&mut self) {
        let now = crate::beat::now();
        let mut at = std::mem::take(&mut self.glide_at);
        let mut glide = std::mem::take(&mut self.glide);
        let mut n = 0;
        for (k, c) in self.loose_view() {
            n += 1;
            let r = self.grid.cell_rect(*c);
            let tgt = Pt { x: r.x, y: r.y };
            // (An icon where it was costs a lookup: no key is copied on an ordinary frame.)
            match at.get_mut(k) {
                Some(prev) if *prev == tgt => {}
                Some(prev) => {
                    let was = std::mem::replace(prev, tgt);
                    if !self.no_glide.contains(k) {
                        let from = glide_pos(glide.get(k), was, now);
                        glide.insert(k.clone(), (from, now));
                    } else {
                        glide.remove(k);
                    }
                }
                None => {
                    at.insert(k.clone(), tgt);
                }
            }
        }
        if at.len() != n {
            let lv = self.loose_view();
            at.retain(|k, _| lv.contains_key(k));
        }
        glide.retain(|_, (_, t0)| now.duration_since(*t0).as_secs_f32() < GLIDE_S);
        self.glide_at = at;
        self.glide = glide;
        self.track_box_glides();
        self.no_glide.clear();
    }

    /// Glides of the icons in boxes icons are being dragged in (see `glide_boxes`): where each
    /// is in its box's content, unscrolled (scrolling moves them all, not one).
    fn track_box_glides(&mut self) {
        let now = crate::beat::now();
        let mut at = std::mem::take(&mut self.box_glide_at);
        let mut glide = std::mem::take(&mut self.box_glide);
        for id in self.glide_boxes.clone() {
            let Some(b) = self.box_by_id(id) else { continue };
            if !self.fully_open(b) {
                continue;
            }
            let c = Self::content_rect(b);
            let s = self.shown_scroll(id);
            let m = self.metrics(Some(b));
            for (_, k, r) in self.box_cells_in(b, c.y - m.cell_h, c.bottom() + m.cell_h) {
                let tgt = Pt { x: r.x - c.x, y: r.y - c.y + s };
                if let Some(prev) = at.insert(k.clone(), tgt) {
                    if prev != tgt && !self.no_glide.contains(&k) {
                        let from = glide_pos(glide.get(&k), prev, now);
                        glide.insert(k, (from, now));
                    }
                }
            }
        }
        glide.retain(|_, (_, t0)| now.duration_since(*t0).as_secs_f32() < GLIDE_S);
        self.box_glide_at = at;
        self.box_glide = glide;
        // The drag is over and they have arrived: no more tracking.
        if self.box_want.is_none() && self.box_room.is_none() && self.box_glide.is_empty() && self.own_drag.is_none() && !matches!(self.drag, Drag::Items { .. }) {
            self.glide_boxes.clear();
            self.box_glide_at.clear();
        }
    }

    /// A box's icon cell as drawn now (mid-glide: on its way to `r`).
    pub fn box_glided(&self, b: &BoxModel, k: &ItemKey, r: Rect) -> Rect {
        let Some(g) = self.box_glide.get(k) else { return r };
        let c = Self::content_rect(b);
        let tgt = Pt { x: r.x - c.x, y: r.y - c.y + self.shown_scroll(b.id) };
        let p = glide_pos(Some(g), tgt, crate::beat::now());
        r.offset(p.x - tgt.x, p.y - tgt.y)
    }

    /// One of the icons being dragged in their folder box: not drawn (where it would go is
    /// left empty).
    pub fn is_box_room_gap(&self, id: u32, k: &ItemKey) -> bool {
        self.box_room.as_ref().is_some_and(|(b, keys, _)| *b == id && keys.contains(k))
    }

    /// A loose icon's cell rect as drawn now (mid-glide: on its way to `cell`).
    pub fn glided(&self, k: &ItemKey, cell: Rect) -> Rect {
        let p = glide_pos(self.glide.get(k), Pt { x: cell.x, y: cell.y }, crate::beat::now());
        Rect::new(p.x, p.y, cell.w, cell.h)
    }

    /// Recompute where loose icons would settle with the dragged box where it is now.
    pub(crate) fn update_preview(&mut self) {
        // Settling depends only on which grid cells the boxes cover: a move of a few pixels that
        // covers the same cells gives the same result, kept from the last one.
        let key = self.preview_footprint();
        if let Some((k, loose)) = &self.preview_cache {
            if *k == key {
                self.preview_loose = Some(loose.clone());
                return;
            }
        }
        // Settling works on the page shown alone, and on the boxes' places, not their icons: the
        // other pages, the tabs' item lists, rules and folder orders are not copied along (on
        // every pointer move of a box drag, that was most of the work).
        let mut l = self.placement_copy();
        layout::settle(&mut l, &self.grid);
        self.preview_cache = Some((key, l.loose.clone()));
        self.preview_loose = Some(l.loose);
    }

    /// The page shown as far as where loose icons go is concerned: its boxes' places (without
    /// their tabs' icons) and its loose and pushed-aside icons; nothing of the other pages,
    /// rules or folder orders (for previews made on pointer moves).
    fn placement_copy(&mut self) -> MonitorLayout {
        let tabs: Vec<Vec<Tab>> = self.layout.boxes.iter_mut().map(|b| std::mem::take(&mut b.tabs)).collect();
        let boxes = self.layout.boxes.clone();
        for (b, t) in self.layout.boxes.iter_mut().zip(tabs) {
            b.tabs = t;
        }
        // The widgets too, the one being dragged where it is now: icons keep out of their way.
        let widgets = self.layout.widgets.iter().map(|w| deskboxes_core::Widget { rect: self.widget_rect(w), ..w.clone() }).collect();
        MonitorLayout { boxes, widgets, loose: self.layout.loose.clone(), homes: self.layout.homes.clone(), roll: self.layout.roll, ..Default::default() }
    }

    /// What a box-drag preview depends on: the grid cells each box covers (as `settle` counts
    /// them: a cell's inner part touching the box), the grid, and the loose icons' state.
    fn preview_footprint(&self) -> PreviewKey {
        let g = &self.grid;
        let covered = |lo: f32, hi: f32, n: i32, at: &dyn Fn(i32) -> (f32, f32)| -> (i32, i32) {
            let v: Vec<i32> = (0..n).filter(|&i| {
                let (a, b) = at(i);
                a < hi && lo < b
            }).collect();
            (v.first().copied().unwrap_or(-1), v.last().copied().unwrap_or(-1))
        };
        let boxes = self
            .layout
            .boxes
            .iter()
            .map(|b| b.rect)
            .chain(self.layout.widgets.iter().map(|w| self.widget_rect(w)))
            .map(|r| {
                let cols = covered(r.x, r.right(), g.cols, &|c| {
                    let cr = g.cell_rect(Cell { col: c, row: 0 }).inflate(-4.0);
                    (cr.x, cr.right())
                });
                let rows = covered(r.y, r.bottom(), g.rows, &|row| {
                    let cr = g.cell_rect(Cell { col: 0, row }).inflate(-4.0);
                    (cr.y, cr.bottom())
                });
                (cols.0, cols.1, rows.0, rows.1)
            })
            .collect();
        let grid = (g.cols, g.rows, g.origin.x.to_bits(), g.origin.y.to_bits(), g.cell_w.to_bits(), g.cell_h.to_bits());
        (boxes, grid, (self.layout.page, self.items_gen, self.layout.loose.len(), self.layout.homes.len()))
    }

    /// What is animating (for the log).
    pub fn anim_why(&self) -> String {
        let v = [
            ("roll", self.anim_roll), ("glide", !self.glide.is_empty()), ("box_glide", !self.box_glide.is_empty()),
            ("lens", self.tab_lens.is_some()),
            ("tab", self.tab_anim.map(|(_, t0)| t0.gone() < self.tab_anim_len()).unwrap_or(false)),
            ("search", self.search_animating()), ("az", self.az_animating()), ("snap", self.snap_animating()), ("header", self.header_animating()),
            ("blend", self.blend_animating()), ("highlight", self.highlight_animating()), ("tuck", self.tuck_animating()), ("privacy", self.privacy_animating()), ("above", self.above_animating()), ("pages", self.pages_animating()),
            ("scroll", self.scroll_animating()), ("bars", self.bars_animating()), ("vanish", !self.vanishing.is_empty()), ("appear", !self.appearing.is_empty()),
            ("widgets", !self.widgets_moving().is_empty() || self.widgets_moving_together()),
        ];
        v.iter().filter(|x| x.1).map(|x| x.0).collect::<Vec<_>>().join(",")
    }

    /// What is animating (keeps the frame clock running).
    pub fn motion(&self) -> Motion {
        Motion { other: self.animating_other(), widgets: self.widgets_moving(), undo_bar: self.undo_bar_moving(), marks: self.highlight_animating() || !self.appearing.is_empty() }
    }

    /// Whether anything but widgets and icons, each by itself, is animating.
    fn animating_other(&self) -> bool {
        self.anim_roll
            || !self.glide.is_empty()
            || !self.box_glide.is_empty()
            || self.tab_anim.map(|(_, t0)| t0.gone() < self.tab_anim_len()).unwrap_or(false)
            || self.tab_lens.is_some()
            || self.search_animating()
            || self.az_animating()
            || self.snap_animating()
            || self.header_animating()
            || self.blend_animating()
            || self.tuck_animating()
            || self.privacy_animating()
            || self.above_animating()
            || self.pages_animating()
            || self.scroll_animating()
            || self.bars_animating()
            || !self.vanishing.is_empty()
            || !(self.box_gone.is_empty() && self.box_new.is_empty() && self.wid.gone.is_empty())
            || self.widgets_moving_together()
    }

    /// The title size or corners changed: new title text formats and metrics, everything redrawn.
    pub fn apply_look(&mut self) {
        set_look_metrics(&self.settings);
        let sz = self.settings.look.title_size;
        let fam = if self.settings.look.title_font.is_empty() { self.font.0.clone() } else { self.settings.look.title_font.clone() };
        let w = title_weight(&self.settings.look.title_weight);
        // Other tabs' titles: a step lighter than the open one.
        let lighter = if w >= 600 { 400 } else { (w - 100).max(300) };
        if let (Ok(a), Ok(b)) = (self.gpu.text_format_weight(&fam, sz, lighter), self.gpu.text_format_weight(&fam, sz, w)) {
            // The old formats' pointers could be reused by new ones: no stale layouts.
            self.gpu.forget_labels();
            self.title_tf = a;
            self.title_tf_bold = b;
        }
        self.labels_title_changed();
        self.title_line_h = (sz * 1.4).ceil();
        self.invalidate();
    }

    /// Box `b`'s outline, corners and title: its own where it has them, else all boxes'.
    pub fn look_of(&self, b: &BoxModel) -> std::borrow::Cow<'_, deskboxes_core::model::LookSettings> {
        b.look.over(&self.settings.look)
    }

    /// Its tab style.
    pub fn tab_style_of<'a>(&'a self, b: &'a BoxModel) -> &'a str {
        b.look.tab_style.as_deref().unwrap_or(&self.settings.tabs.style)
    }

    /// The text formats of its titles (of the other tabs and of the open one), and a line's height.
    #[allow(clippy::type_complexity)]
    pub fn title_fonts(&self, b: &BoxModel) -> (windows::Win32::Graphics::DirectWrite::IDWriteTextFormat, windows::Win32::Graphics::DirectWrite::IDWriteTextFormat, f32) {
        let own = &b.look;
        let shared = || (self.title_tf.clone(), self.title_tf_bold.clone(), self.title_line_h);
        // (WinUI's SelectorBar has larger letters than its TabView, and no heavier ones.)
        let line_tabs = b.tabs.len() > 1 && self.line_tabs(b);
        // (The style Glass has its own font, where that is on this PC.)
        let glass = self.glass_title(b) && crate::widgets::gfx::glass_fonts();
        if !line_tabs && !glass && own.title_size.is_none() && own.title_font.is_none() && own.title_weight.is_none() {
            return shared();
        }
        let look = self.look_of(b);
        let (sz, w) = (look.title_size.clamp(9.0, 24.0) + if line_tabs { 2.0 } else { 0.0 }, title_weight(&look.title_weight));
        let w = if line_tabs && w == 600 { 400 } else { w };
        let fam = if !look.title_font.is_empty() { look.title_font.clone() } else if glass { "SF Pro Text".to_string() } else { self.font.0.clone() };
        let line = (sz * 1.4).ceil();
        let mut kept = self.title_fonts_own.borrow_mut();
        // (Kept for good: a layout is found by its format's address, which must not be used again.)
        let key = (fam, sz.to_bits(), if line_tabs { -w } else { w });
        if let Some((a, b)) = kept.get(&key) {
            return (a.clone(), b.clone(), line);
        }
        match (self.gpu.text_format_weight(&key.0, sz, if line_tabs { w.min(400) } else if w >= 600 { 400 } else { (w - 100).max(300) }), self.gpu.text_format_weight(&key.0, sz, w)) {
            (Ok(a), Ok(b)) => {
                kept.insert(key, (a.clone(), b.clone()));
                (a, b, line)
            }
            _ => shared(),
        }
    }

    /// Header text widths depend on the font: tabs are measured again on the next frame.
    fn labels_title_changed(&mut self) {
        self.invalidate();
    }

    /// Where a box's title has its text and buttons: the middle, from top to bottom. A tab that is a
    /// part of the page stands on the title's lower edge, so a little under the middle.
    pub fn title_mid(&self, b: &BoxModel) -> f32 {
        let (r, h) = (self.shown_rect(b), header_of(b));
        if b.tabs.len() < 2 {
            return r.y + h / 2.0;
        }
        if self.line_tabs(b) {
            return r.y + h / 2.0 - 1.0;
        }
        let (top, bottom) = self.tab_span(b);
        r.y + (top + bottom) / 2.0
    }

    /// Its tabs are WinUI's SelectorBar (a line under the open one), not its TabView.
    pub fn line_tabs(&self, b: &BoxModel) -> bool {
        self.tab_style_of(b) == "underline"
    }

    /// How far the open tab is a part of the page (1), or a pill in the title (0).
    pub fn tab_joined(&self, b: &BoxModel) -> f32 {
        // (Glass is one sheet: the open tab is a pill on it.)
        if self.glass_tabs(b) || self.look_of(b).title_bar == deskboxes_core::model::TitleBarStyle::Clear || b.style.surface() == deskboxes_core::model::Surface::Liquid {
            return 0.0;
        }
        (self.openness(b) / TAB_JOINS).min(1.0)
    }

    /// A tab's top and bottom in the title.
    fn tab_span(&self, b: &BoxModel) -> (f32, f32) {
        let (h, k) = (header_of(b), self.tab_joined(b));
        if self.glass_tabs(b) {
            let tab = title_btn(b).0 - 2.0 * crate::glasstabs::INSET;
            return ((h - tab) / 2.0, (h + tab) / 2.0);
        }
        let (rolled, open) = if h < 36.0 { (4.0, 4.0) } else { (6.0, 8.0) };
        (rolled + (open - rolled) * k, h - rolled * (1.0 - k))
    }

    /// The place of the last button at the right of a box's title.
    pub fn title_slot(&self, b: &BoxModel) -> Rect {
        let (s, side) = title_btn(b);
        let r = self.shown_rect(b);
        self.title_square(b, r.right() - side - s)
    }

    /// A button's square in a box's title, at `x`. All of them are at the height of the tabs' names, as
    /// the + beside the tabs is. (On whole pixels: all four of its sides the same.)
    pub fn title_square(&self, b: &BoxModel, x: f32) -> Rect {
        let snap = |v: f32| (v * self.scale).round() / self.scale;
        let s = snap(title_btn(b).0);
        Rect::new(snap(x), snap(self.title_mid(b) - s / 2.0), s, s)
    }

    /// The button to the left of `r`. (On glass each is on a circle of its own, a little apart.)
    fn title_before(&self, b: &BoxModel, r: Rect) -> Rect {
        r.offset(-r.w - self.title_gap(b), 0.0)
    }

    /// The room between two buttons of a box's title.
    fn title_gap(&self, b: &BoxModel) -> f32 {
        if self.glass_title(b) { crate::glasstabs::GAP } else { 0.0 }
    }

    /// The roll-up and menu buttons in a box's title (Settings › Styles › Title-bar buttons), at its
    /// right, left of + on a box without tabs (with some, + follows the last tab).
    pub fn title_btn_rects(&self, b: &BoxModel) -> Option<[Rect; 2]> {
        if !self.title_room(b).0 {
            return None;
        }
        let last = if b.tabs.len() > 1 { self.title_slot(b) } else { self.title_before(b, self.title_slot(b)) };
        Some([self.title_before(b, last), last])
    }

    /// Which buttons a box's title has room for, besides + and some of its name: the roll-up and menu
    /// buttons (when they are on), then the lock (when locked), then the magnifier.
    fn title_room(&self, b: &BoxModel) -> (bool, bool, bool) {
        const NAME: f32 = 40.0;
        let (s, side) = title_btn(b);
        let s = s + self.title_gap(b);
        let mut free = ((self.shown_rect(b).w - TITLE_LEFT - side - NAME) / s).floor() as i32 - 1;
        let mut take = |wanted: bool, n: i32| {
            let fits = wanted && free >= n;
            free -= if fits { n } else { 0 };
            fits
        };
        let locked = (self.settings.lock_all || b.locks().any()) && !self.locks(b).tabs;
        (take(self.look_of(b).title_buttons, 2), take(locked, 1), take(true, 1))
    }

    /// The lock in a locked box's title: where + would be when its tabs are locked, else left of
    /// the roll-up and menu buttons (or +).
    pub fn title_lock_rect(&self, b: &BoxModel) -> Option<Rect> {
        if !(self.settings.lock_all || b.locks().any()) {
            return None;
        }
        if self.locks(b).tabs {
            return Some(self.header_add_rect(b));
        }
        self.title_room(b).1.then(|| self.title_before(b, self.title_first(b)))
    }

    /// The leftmost of the buttons at the right that are always there (or the place after them all).
    fn title_first(&self, b: &BoxModel) -> Rect {
        match self.title_btn_rects(b) {
            Some([first, _]) => first,
            None if b.tabs.len() > 1 => { let r = self.title_slot(b); r.offset(r.w + self.title_gap(b), 0.0) }
            None => self.title_slot(b),
        }
    }

    /// The magnifier in a box's title (not opened into its field): left of the other buttons. Without
    /// room for it: no width.
    pub fn title_search_rect(&self, b: &BoxModel) -> Rect {
        let ((_, locked, search), first) = (self.title_room(b), self.title_first(b));
        let next = if locked { self.title_before(b, first) } else { first };
        if search { self.title_before(b, next) } else { Rect { w: 0.0, ..next } }
    }

    /// The title button under `p` (shown while the pointer is on that title, or always when kept): 0 roll, 1 menu.
    pub fn title_btn_at(&self, p: Pt) -> Option<(u32, u8)> {
        let (b, _) = self.box_at(p, 1.0, None)?;
        if self.box_searched(b.id) || !self.buttons_visible(b) {
            return None;
        }
        if self.hover_hdr.is_some_and(|h| h.0 == b.id) || self.hdr_kept(b) > 0.5 {
            let i = self.title_btn_rects(b)?.iter().position(|r| r.inflate(1.0).contains(p))?;
            return Some((b.id, i as u8));
        }
        None
    }

    /// Toggle the persistent behavior, regardless of whether hover has opened the box.
    fn toggle_box_roll_mode(&mut self, id: u32) {
        let Some(b) = self.box_by_id(id) else { return };
        let auto_edge = self.auto_edge(b);
        self.no_reveal = (!b.rolls_up(auto_edge)).then_some(id);
        self.revealed.retain(|&other| other != id);
        self.pending_reveal = None;
        self.change_layout(|l, _| {
            if let Some(b) = l.boxes.iter_mut().find(|b| b.id == id) {
                b.toggle_roll_up(auto_edge);
            }
        });
    }

    /// The roll-up button: an open box rolls up (one that rolls up by itself just closes, and
    /// stays so until the pointer has left it); a rolled-up one opens and stays open (at a screen
    /// edge, where boxes roll up by themselves: until the pointer leaves).
    pub fn toggle_roll(&mut self, id: u32) {
        if self.box_by_id(id).is_none() {
            return;
        }
        let Some(b) = self.box_by_id(id) else { return };
        let (open, itself, rolled) = (self.want_open(b), self.rolls_up(b), b.rolled_up());
        if !itself && self.auto_edge(b) {
            self.toggle_box_roll_mode(id);
            self.invalidate();
            return;
        }
        self.revealed.retain(|&other| other != id);
        self.pending_reveal = None;
        self.no_reveal = if open { Some(id) } else { None };
        let want = open && (rolled || !itself);
        if want != rolled {
            self.change_layout(|l, _| {
                if let Some(b) = l.boxes.iter_mut().find(|b| b.id == id) {
                    b.set_rolled_up(want);
                }
            });
        }
        if !open && self.box_by_id(id).is_some_and(|b| self.rolls_up(b)) {
            self.reveal(id);
        }
        self.invalidate();
    }

    /// Which title button the pointer is on (highlighted).
    fn update_title_btn(&mut self, p: Pt) {
        let tb = self.title_btn_at(p);
        if tb != self.title_btn_hover {
            self.title_btn_hover = tb;
            self.invalidate_local();
        }
    }

    /// A box's locks in effect ("Lock everything" locks it all).
    pub fn locks(&self, b: &BoxModel) -> deskboxes_core::model::BoxLocks {
        if self.settings.lock_all {
            deskboxes_core::model::BoxLocks::ALL
        } else {
            b.locks()
        }
    }

    pub(crate) fn locks_of(&self, id: u32) -> deskboxes_core::model::BoxLocks {
        self.box_by_id(id).map(|b| self.locks(b)).unwrap_or_default()
    }

    /// Whether icons `keys` may be dropped into box `to` (None: onto the desktop): neither where
    /// they come from nor where they go is locked.
    pub(crate) fn icons_movable(&self, keys: &[ItemKey], to: Option<u32>) -> bool {
        if self.settings.lock_all || to.is_some_and(|id| self.locks_of(id).icons) {
            return false;
        }
        // Search results can include icons from inactive boxes. Check the owner
        // of each icon, even when a sibling happens to be visible.
        let locked = self.layout.boxes.iter().flat_map(|b| {
            b.tabs.iter().enumerate().filter(move |(i, _)| b.settings_for(*i).icons_locked()).flat_map(|(_, t)| t.items.iter())
        });
        if keys.len() <= 16 {
            return !locked.into_iter().any(|k| keys.contains(k));
        }
        let selected: HashSet<_> = keys.iter().collect();
        !locked.into_iter().any(|k| selected.contains(k))
    }

    /// The custom tab accent picker. The regular box color uses the inline
    /// control shared with the rest of Settings.
    fn open_color_picker(&mut self, tab_id: u32) {
        let Some(h) = self.host.clone() else {
            self.color_pick_pending = Some((Instant::now(), tab_id));
            if self.host_child.is_none() && !self.args.no_host {
                self.start_host();
            }
            return;
        };
        let Some((b, index)) = self.layout.boxes.iter().find_map(|b| b.tabs.iter().position(|t| t.id == tab_id).map(|i| (b, i))) else { return };
        let id = b.id;
        let cur = b.tabs[index].color;
        let hex = |c: Rgba| format!("#{:02X}{:02X}{:02X}", c.r, c.g, c.b);
        let (ar, ag, ab) = accent();
        let title = format!("{} – {}", t_(self.lang, S::TabColor), b.tabs[index].title);
        self.color_pick = Some((tab_id, cur));
        if let Some(c) = &self.host_child {
            unsafe {
                let _ = AllowSetForegroundWindow(c.id());
            }
        }
        let body = json!({
            "title": title,
            "current": cur.map(hex).unwrap_or_default(),
            "auto": format!("#{ar:02X}{ag:02X}{ab:02X}"),
            "box": id,
            "key": format!("tab:{index}"),
            "ok": t_(self.lang, S::Ok),
            "cancel": t_(self.lang, S::Cancel),
        });
        if let Err(e) = h.send("colorpicker", body) {
            log::warn!("color picker: {e}");
        }
    }

    /// A color from the picker: shown live while it changes; the final one is recorded once
    /// (undo), Cancel puts the starting color back.
    fn on_picked_color(&mut self, v: &Value) {
        let Some((tab_id, orig)) = self.color_pick else { return };
        let hx = v["value"].as_str().unwrap_or("").trim_start_matches('#').to_string();
        let color = u32::from_str_radix(&hx, 16).ok().filter(|_| hx.len() == 6).map(|x| Rgba {
            r: (x >> 16) as u8,
            g: (x >> 8) as u8,
            b: x as u8,
            a: 255,
        });
        let set = |l: &mut MonitorLayout, c: Option<Rgba>| {
            if let Some(tab) = l.boxes.iter_mut().flat_map(|b| &mut b.tabs).find(|t| t.id == tab_id) {
                tab.set_accent(c);
            }
        };
        let fin = v["final"].as_bool().unwrap_or(false);
        // Back to the start first, so the change is recorded (or nothing is, on Cancel).
        set(&mut self.layout, orig);
        if !fin {
            set(&mut self.layout, color);
            self.invalidate();
            return;
        }
        self.color_pick = None;
        if !v["cancel"].as_bool().unwrap_or(false) && color != orig {
            self.change_layout(|l, _| set(l, color));
        } else {
            self.invalidate();
        }
    }

    /// Hide the tooltip (and forget a pending one).
    /// Only an icon's tooltip (the pointer moved to another icon or off it).
    fn hide_item_tip(&mut self) {
        unsafe {
            let _ = KillTimer(Some(self.msg_hwnd), T_TIP);
        }
        if self.tip.is_some() {
            self.close_tips(true, false);
        }
    }

    pub fn hide_tip(&mut self) {
        unsafe {
            let _ = KillTimer(Some(self.msg_hwnd), T_TIP);
            let _ = KillTimer(Some(self.msg_hwnd), T_BTNTIP);
        }
        // Title-button tooltips too (a click, the wheel): until the pointer moves to another one.
        self.close_tips(true, true);
    }

    /// How long to wait for the next tooltip.
    fn tip_wait(&self) -> u32 {
        let there = self.tip.is_some() || self.btn_tip.is_some() || self.tip_out.as_ref().is_some_and(|t| t.4.elapsed().as_millis() < 500);
        if there { TIP_NEXT_MS } else { TIP_WAIT_MS }
    }

    /// The tooltip shown fades out: an icon's, a button's.
    fn close_tips(&mut self, icon: bool, button: bool) {
        let shown = |t0: Instant| (t0.gone() / TIP_FADE_S).min(1.0);
        let was = if let Some((text, at, t0)) = self.btn_tip.take_if(|_| button) {
            Some((text, String::new(), at, shown(t0)))
        } else {
            self.tip.take_if(|_| icon).map(|(_, name, text, at, t0)| (name, text, at, shown(t0)))
        };
        if let Some((name, text, at, a)) = was {
            self.tip_out = Some((name, text, at, a, crate::beat::now()));
            self.tip_changed();
        }
    }

    /// The pointer rested on an icon: ask the worker for Explorer's tooltip text.
    fn tip_due(&mut self) {
        // Privacy mode: no names in tooltips either.
        if !matches!(self.drag, Drag::None) || self.menu_up() || self.rename.is_some() || self.hides_names() {
            return;
        }
        let Some(k) = self.hover.clone() else { return };
        if let Some(it) = self.items.get(&k) {
            let _ = self.worker.send(Req::InfoTip { key: k, path: it.parsing_name.clone() });
        }
    }

    fn on_info_tip(&mut self, key: ItemKey, text: String) {
        // (Privacy mode or a menu may have come on while the worker looked.)
        if self.hover.as_ref() != Some(&key) || !matches!(self.drag, Drag::None) || self.menu_up() || self.hides_names() {
            return;
        }
        let Some(name) = self.items.get(&key).map(|i| i.display_name.clone()) else { return };
        self.tip = Some((key, name, text, crate::tip::Spot { at: self.cursor_dip(), of: None }, crate::beat::now()));
        self.tip_changed();
    }

    fn reveal(&mut self, id: u32) {
        if !self.revealed.contains(&id) {
            self.revealed.push(id);
            unsafe {
                SetTimer(Some(self.msg_hwnd), T_ROLLCHECK, 200, None);
            }
            self.invalidate();
        }
    }

    /// The pointer is on a box (or dragging icons over it): open it if it is rolled up.
    fn hover_reveal(&mut self, hit: &Hit, dragging_items: bool) -> bool {
        let id = menu_box(hit);
        if let Some(h) = self.no_reveal {
            if id == Some(h) {
                return false;
            }
            self.no_reveal = None;
        }
        let Some(b) = id.and_then(|id| self.box_by_id(id)) else {
            self.pending_reveal = None;
            return false;
        };
        let id = b.id;
        if !self.rolls_up(b) || self.revealed.contains(&id) {
            return false;
        }
        let mode = self.settings.rollup.reveal.clone();
        if dragging_items || mode == "delay" {
            if self.pending_reveal != Some(id) {
                self.pending_reveal = Some(id);
                unsafe {
                    SetTimer(Some(self.msg_hwnd), T_REVEAL, if dragging_items { 450 } else { 350 }, None);
                }
            }
        } else if mode == "hover" {
            self.reveal(id);
            return true;
        }
        false
    }

    /// The icons a selection band touches: in its box (`scope`), or loose on the desktop.
    fn band_hits(&self, band: Rect, scope: Option<u32>) -> BTreeSet<ItemKey> {
        // (A cell far from the band can't be touched: its long name reaches a cell down at most.)
        let near = band.inflate(self.grid.cell_h);
        match scope {
            // Loose icons: only those in cells near the band are looked at further.
            None => {
                let m = self.metrics_of(None);
                self.layout
                    .loose
                    .iter()
                    .filter_map(|(k, c)| {
                        let cell = self.grid.cell_rect(*c);
                        (cell.intersects(&near) && self.items.contains_key(k) && self.hit_rect(k, cell, &m).intersects(&band)).then(|| k.clone())
                    })
                    .collect()
            }
            // A box's icons: only its rows in view.
            Some(id) => {
                let Some(bx) = self.box_by_id(id).filter(|bx| self.fully_open(bx)) else { return BTreeSet::new() };
                let c = Self::content_rect(bx);
                let m = self.metrics_of(Some(id));
                self.box_cells_in(bx, c.y, c.bottom())
                    .into_iter()
                    .filter(|(_, k, cell)| cell.intersects(&near) && c.intersects(cell) && self.hit_rect(k, *cell, &m).intersects(&band))
                    .map(|(_, k, _)| k)
                    .collect()
            }
        }
    }

    /// Something dragged over us (our icons or files from an app): a rolled-up box opens, a tab
    /// held over switches, a box's icons scroll near its top or bottom.
    fn drag_hover(&mut self, p: Pt) {
        let hit = self.hit_test(p);
        self.hover_reveal(&hit, true);
        match hit {
            Hit::Header { id, tab: Some(t), .. } => self.arm_tab_switch(id, t, 450),
            _ => self.pending_tab = None,
        }
        if let Some(b) = menu_box(&hit).and_then(|id| self.box_by_id(id)) {
            let (c, max, id) = (Self::content_rect(b), self.max_scroll(b), b.id);
            let step = if p.y < c.y + 24.0 {
                -12.0
            } else if p.y > c.bottom() - 24.0 {
                12.0
            } else {
                0.0
            };
            if step != 0.0 && max > 0.0 {
                let s = self.scroll.entry(id).or_insert(0.0);
                *s = (*s + step).clamp(0.0, max);
                self.invalidate();
            }
        }
    }

    /// Windows' drag and drop over our surface (`p` None: it left or dropped), and the icon that
    /// would take the drop (highlighted, as Explorer does).
    pub fn ole_drag_over(&mut self, p: Option<Pt>, hl: Option<ItemKey>) {
        if let Some(p) = p {
            self.drag_hover(p);
        } else {
            self.pending_tab = None;
            self.pending_reveal = None;
        }
        // Redrawn only when the feedback changes: the insertion marker moves by slot.
        let slot = p.and_then(|p| self.drop_box(p).and_then(|id| self.box_by_id(id)).map(|b| (b.id, self.box_drop_slot(b, p).0)));
        if hl != self.drop_hl || slot != self.drop_slot || p.is_some() != self.drop_at.is_some() {
            self.drop_slot = slot;
            self.drop_hl = hl;
            self.invalidate();
        }
        self.drop_at = p;
        // Our icons in between others make room; not over an icon that takes the drop (Windows'
        // own target, highlighted), nor for files from an app.
        match self.own_drag.as_ref().map(|(k, _)| k.clone()).filter(|_| self.drop_hl.is_none()) {
            Some(keys) if p.is_some() => self.make_room(p, &keys),
            _ => self.make_room(None, &[]),
        }
        drag_wheel_hook(p.is_some());
        self.page_edge_over(p);
    }

    /// The wheel turned while something is dragged over us (Windows' drag holds the mouse, so
    /// the wheel never reaches our window; see `drag_wheel_hook`): a box under the pointer
    /// scrolls. The drag image is Windows', on the pointer, so it stays there; the insertion
    /// marker and the icon that takes the drop follow the scrolled icons. True: handled.
    pub fn drag_wheel(&mut self, x: i32, y: i32, delta: i16) {
        let p = self.screen_to_dip(x, y);
        self.on_wheel(p, delta, false);
        self.drop_slot = None;
        self.invalidate();
        unsafe {
            SetTimer(Some(self.msg_hwnd), T_DRAGNUDGE, 80, None);
        }
    }

    /// The wheel at screen `x`, `y` is for `drag_wheel`: something is dragged over a box there.
    pub fn drag_wheel_over(&self, x: i32, y: i32) -> bool {
        self.drop_at.is_some() && self.drop_box(self.screen_to_dip(x, y)).is_some()
    }

    /// After scrolling under a drag: Windows asks the drop target again on a mouse move, so a
    /// move of nothing makes the icon now under the pointer the one that takes the drop. Once
    /// the wheel rests, outside the mouse hook (input sent from inside it waits for the hook
    /// itself: the wheel froze for a moment each notch).
    fn drag_nudge(&mut self) {
        if self.drop_at.is_none() {
            return;
        }
        unsafe {
            let i = INPUT { r#type: INPUT_MOUSE, Anonymous: INPUT_0 { mi: MOUSEINPUT { dwFlags: MOUSEEVENTF_MOVE, ..Default::default() } } };
            SendInput(&[i], std::mem::size_of::<INPUT>() as i32);
        }
    }

    /// The window under the pointer is our surface (or the desktop it sits on).
    pub fn pointer_over_us(&self) -> bool {
        let mut c = POINT::default();
        unsafe {
            let _ = GetCursorPos(&mut c);
            let w = WindowFromPoint(c);
            w == self.hwnd || GetAncestor(w, GA_ROOT) == GetAncestor(self.hwnd, GA_ROOT)
        }
    }

    /// The visible box's own background, including legacy tab colors.
    pub fn box_color(b: &BoxModel) -> Option<Rgba> {
        b.background(b.active_tab)
    }

    pub fn cursor_dip(&self) -> Pt {
        if plain_drag() {
            let at = TEST_POINTER.load(std::sync::atomic::Ordering::Relaxed);
            return Pt { x: f32::from(at as i16) / self.scale, y: f32::from((at >> 16) as i16) / self.scale };
        }
        let mut c = POINT::default();
        unsafe {
            let _ = GetCursorPos(&mut c);
        }
        self.screen_to_dip(c.x, c.y)
    }

    fn reveal_pending(&mut self) {
        let Some(id) = self.pending_reveal.take() else { return };
        let p = self.cursor_dip();
        if menu_box(&self.hit_test(p)) == Some(id) && self.box_by_id(id).is_some_and(|b| self.rolls_up(b)) {
            self.reveal(id);
        }
    }

    /// The box whose context menu is up (ours from the host, or Explorer's): it stays open and
    /// does not blend into the wallpaper until the menu closes.
    pub fn menu_open_box(&self) -> Option<u32> {
        let hit = self.menu.as_ref().map(|(_, c)| &c.hit).or(self.nilesoft_ask.as_ref().map(|(a, _)| &a.hit));
        hit.and_then(menu_box)
    }

    /// A context menu is up (ours from the host, or Explorer's).
    pub fn menu_up(&self) -> bool {
        self.menu.is_some() || self.nilesoft_ask.is_some()
    }

    /// A context menu closed: the box it was on rolls up and blends in again if the pointer is
    /// not on it any more.
    fn menu_closed(&mut self) {
        if self.desktop_mode {
            self.check_taskbar();
        }
        let p = if self.pointer_over_us() { self.cursor_dip() } else { Pt { x: -1.0e6, y: -1.0e6 } };
        self.blend_pointer(p);
        if !self.revealed.is_empty() {
            self.roll_check();
        }
    }

    /// Roll up again the boxes the pointer has left (not while one is moved, edited, or has
    /// its menu open).
    fn roll_check(&mut self) {
        let p = self.cursor_dip();
        // Over another window (an app above the box): the box is not pointed at any more.
        let over_us = self.pointer_over_us();
        // On the open widget sidebar (drawn over the box's side): the box is not pointed at.
        let on_side = over_us && self.wid.side.open && self.side_takes(p);
        let menu_box = self.menu_open_box();
        let keep: Vec<u32> = self
            .revealed
            .iter()
            .copied()
            .filter(|id| {
                let Some(b) = self.box_by_id(*id) else { return false };
                // Busy with it: moved, resized, icons dragged (ours or Windows' drag), a selection
                // band started in it (it stays open however far the band goes).
                let busy = matches!(self.drag, Drag::MoveBox { id: d, .. } | Drag::Resize { id: d, .. } if d == *id)
                    || matches!(self.drag, Drag::Items { .. })
                    || matches!(self.drag, Drag::Rubber { scope: Some(s), .. } if s == *id)
                    || matches!(self.drag, Drag::Bar { bar: crate::scrollbar::Bar::Box(s), .. } if s == *id)
                    || matches!(self.drag, Drag::RightRubber { scope: Some(s), .. } if s == *id)
                    || self.own_drag.is_some()
                    || self.drop_at.map(|q| b.rect.inflate(12.0).contains(q)).unwrap_or(false);
                // (Pointed at up to its resize edge, as `hit_test` and `blend_pointer` have it: one
                // whose icons have blended in again rolls up too.)
                (over_us && !on_side && b.rect.inflate(EDGE / 2.0).contains(p)) || busy || menu_box == Some(*id) || self.rename.as_ref().is_some_and(|r| b.contains(&r.key).is_some()) || self.box_edit.as_ref().map(|e| e.id == *id).unwrap_or(false)
            })
            .collect();
        if keep.len() != self.revealed.len() {
            self.revealed = keep;
            self.invalidate();
        }
        // The pointer is over another window now (maybe still above the box): the box is not
        // pointed at any more, so it blends into the wallpaper again.
        if !over_us {
            self.blend_pointer(Pt { x: -1.0e6, y: -1.0e6 });
        }
        if !self.revealed.is_empty() {
            unsafe {
                SetTimer(Some(self.msg_hwnd), T_ROLLCHECK, 200, None);
            }
        }
    }

    /// A box's title: its tabs from the left, as wide as their names (or sharing the title:
    /// Settings › Tabs), narrower when there is no room, and the + button after them.
    pub fn header_layout(&self, b: &BoxModel) -> HeaderLayout {
        let moved = match self.drag {
            Drag::Tab { id, tab, start, cur } if id == b.id => Some((tab, start, cur)),
            _ => None,
        };
        self.header_layout_with(b, moved)
    }

    fn header_layout_with(&self, b: &BoxModel, moved: Option<(usize, Pt, Pt)>) -> HeaderLayout {
        let r = self.shown_rect(b);
        let n = b.tabs.len();
        let lead = if b.is_folder() { 28.0 } else { 0.0 };
        let k = self.hdr_room(b.id).max(self.hdr_kept(b));
        let k = if self.glass_tabs(b) { crate::glasstabs::button_room(k) } else { k };
        let side = title_btn(b).1;
        let right = r.right() - side;
        let btns = if k > 0.0 { (right - self.header_buttons_x(b) + side).max(0.0) * k } else { 0.0 };
        // (Its search field, coming out in the place of the buttons.)
        let (field, whole) = self.box_field(b);
        let out = if whole { 0.0 } else { self.box_field_out(b.id) };
        let (btns, k) = (btns + (right - field.x + TITLE_LEFT - btns) * out, k * (1.0 - out));
        let (_, bold, line) = self.title_fonts(b);
        let wide = |i: usize| self.gpu.label(&bold, &self.tab_label(b, i), 10_000.0, line, 1, false).map(|l| deskboxes_render::text_width(&l)).unwrap_or(60.0);
        if n <= 1 {
            let x = r.x + TITLE_LEFT + lead;
            let room = (right - x - btns).max(0.0);
            // A title in the middle of the box: slid just far enough to clear the buttons, then
            // cut to the room there is.
            let mut title = Rect::new(x, r.y, room, header_of(b));
            if n == 1 && self.look_of(b).align != "left" {
                let w = (wide(0).ceil() + 18.0).min(room);
                title.x = (r.x + (r.w - w) / 2.0).clamp(title.x, title.x + (room - w));
                title.w = w;
            }
            return HeaderLayout { tabs: vec![title], add: self.title_slot(b) };
        }
        let (x0, ws) = self.tab_widths(b, r, lead, right - btns, k);
        let mut xs: Vec<f32> = ws.iter().scan(x0, |x, w| { let at = *x; *x += w; Some(at) }).collect();
        let end = x0 + ws.iter().sum::<f32>();
        // One is being moved along the title: it goes with the pointer, and the others make way for it.
        if let Some((tab, x, slot)) = moved.and_then(|m| self.tab_moved(b, m, x0, &ws)) {
            let mut at = x0;
            for (nth, i) in (0..n).filter(|i| *i != tab).enumerate() {
                at += if nth == slot { ws[tab] } else { 0.0 };
                xs[i] = at;
                at += ws[i];
            }
            xs[tab] = x;
        }
        if let Some((_, from, t0)) = self.tab_slide.as_ref().filter(|s| s.0 == b.id) {
            let p = ease_out(t0.gone() / GLIDE_S);
            for (i, t) in b.tabs.iter().enumerate().filter(|(i, _)| p < 1.0 && moved.is_none_or(|m| m.0 != *i)) {
                if let Some((_, was)) = from.iter().find(|f| f.0 == t.id) {
                    xs[i] = was + (xs[i] - was) * p;
                }
            }
        }
        let (top, bottom) = if self.line_tabs(b) { (0.0, header_of(b)) } else { self.tab_span(b) };
        let tabs = xs.iter().zip(&ws).map(|(x, w)| Rect::new(*x, r.y + top, *w, bottom - top)).collect();
        HeaderLayout { tabs, add: self.title_square(b, end + if self.glass_tabs(b) { crate::glasstabs::INSET + crate::glasstabs::GAP } else { 6.0 }) }
    }

    /// The strip the tabs of `b` are in, also while one of them is moved or they glide.
    pub fn tabs_strip(&self, b: &BoxModel) -> Rect {
        let hl = self.header_layout(b);
        let x = self.shown_rect(b).x + self.tabs_left(b) + if b.is_folder() { 28.0 } else { 0.0 };
        hl.tabs.first().map_or_else(Rect::default, |t| Rect::new(x, t.y, hl.tabs.iter().map(|t| t.w).sum(), t.h))
    }

    /// Where tab `m` (its number, where it was taken, where the pointer is) is as it is moved along its
    /// title: the tab, its left edge, and its place among the others. None: carried out of the title.
    fn tab_moved(&self, b: &BoxModel, (tab, start, cur): (usize, Pt, Pt), x0: f32, ws: &[f32]) -> Option<(usize, f32, usize)> {
        if !self.tab_in_title(b, cur) || tab >= ws.len() || ws.len() < 2 {
            return None;
        }
        let (all, own) = (ws.iter().sum::<f32>(), ws[tab]);
        let x = (x0 + ws[..tab].iter().sum::<f32>() + cur.x - start.x).clamp(x0, x0 + all - own);
        // The place whose left edge is nearest to its own.
        let mut places = vec![x0];
        for (_, w) in ws.iter().enumerate().filter(|(i, _)| *i != tab) {
            places.push(places[places.len() - 1] + w);
        }
        let slot = (0..places.len()).min_by(|a, c| (places[*a] - x).abs().total_cmp(&(places[*c] - x).abs()))?;
        Some((tab, x, slot))
    }

    /// Box `id`'s tabs are on their way to other places.
    pub fn tabs_gliding(&self, id: u32) -> bool {
        self.tab_slide.as_ref().is_some_and(|s| s.0 == id && s.2.gone() < GLIDE_S)
    }

    /// A tab at `p` is still being put in order, not carried away.
    pub fn tab_in_title(&self, b: &BoxModel, p: Pt) -> bool {
        Rect::new(b.rect.x, b.rect.y - 16.0, b.rect.w, header_of(b) + 32.0).contains(p)
    }

    /// The place of a tab being moved (`tab_moved`).
    fn tab_place(&self, b: &BoxModel, m: (usize, Pt, Pt)) -> Option<usize> {
        let (x0, ws) = (self.header_layout_with(b, None).tabs.first()?.x, self.header_layout_with(b, None).tabs.iter().map(|t| t.w).collect::<Vec<_>>());
        self.tab_moved(b, m, x0, &ws).map(|t| t.2)
    }

    /// The tabs glide from where they are drawn with `m` moved to where they are next.
    fn tabs_glide(&mut self, id: u32, m: (usize, Pt, Pt)) {
        let Some(b) = self.box_by_id(id).filter(|_| crate::pages::windows_animates()) else { return };
        let from = b.tabs.iter().zip(&self.header_layout_with(b, Some(m)).tabs).map(|(t, r)| (t.id, r.x)).collect();
        self.tab_slide = Some((id, from, crate::beat::now()));
    }

    /// How far from the box's side its tabs begin. (On glass: the channel as far as from its top.)
    fn tabs_left(&self, b: &BoxModel) -> f32 {
        if self.line_tabs(b) {
            4.0
        } else if self.glass_tabs(b) {
            title_btn(b).1 + crate::glasstabs::INSET
        } else {
            TITLE_LEFT
        }
    }

    /// Where a box's tabs begin, and how wide each is (`right`: what they end before, `k`: how much
    /// of the + is there).
    fn tab_widths(&self, b: &BoxModel, r: Rect, lead: f32, right: f32, k: f32) -> (f32, Vec<f32>) {
        let n = b.tabs.len();
        let (_, bold, line) = self.title_fonts(b);
        let wide = |i: usize| self.gpu.label(&bold, &self.tab_label(b, i), 10_000.0, line, 1, false).map(|l| deskboxes_render::text_width(&l)).unwrap_or(60.0);
        let line_tabs = self.line_tabs(b);
        let glass = self.glass_tabs(b);
        let pad = if line_tabs { LINE_TAB_PAD } else if glass { crate::glasstabs::PAD } else { TAB_PAD };
        let x0 = r.x + self.tabs_left(b) + lead;
        let mut room = right - x0 - (title_btn(b).0 + if glass { crate::glasstabs::GAP } else { 6.0 }) * k;
        if glass {
            // (It fills the title: some of that stays free between the buttons, to move the box by.)
            room -= crate::glasstabs::INSET;
            room -= (room - 40.0 * n as f32).clamp(0.0, crate::glasstabs::GRAB) * k;
        }
        let room = room.max(0.0);
        let mut ws: Vec<f32> = (0..n).map(|i| wide(i).min(180.0) + pad).collect();
        // Never let their widths push the last tabs under the buttons: equal parts that can still
        // be hit first, then the rest by the length of the names.
        let widest = ws.iter().copied().fold(0.0, f32::max) - crate::glasstabs::PAD + crate::glasstabs::SNUG;
        if glass && self.tab_fill_of(b) && widest * n as f32 <= room {
            // (All as wide as each other, as long as every name fits.)
            ws.fill(room / n as f32);
        } else if ws.iter().sum::<f32>() > room || self.tab_fill_of(b) {
            fit_tab_widths(&mut ws, room);
        }
        // A tab just added grows in from nothing; the others make room as it does.
        if let Some((_, gi, t0)) = self.tab_grow.filter(|(id, i, _)| *id == b.id && *i < n) {
            let g = ws[gi] * ease_out(t0.gone() / TAB_GROW_S).max(0.05);
            let (all, rest) = (ws.iter().sum::<f32>(), ws.iter().sum::<f32>() - ws[gi]);
            if self.tab_fill_of(b) && rest > 0.0 {
                let k = (all - g) / rest;
                ws.iter_mut().enumerate().filter(|(i, _)| *i != gi).for_each(|(_, w)| *w *= k);
            }
            ws[gi] = g;
        }
        (x0, ws)
    }

    /// Its tabs share the whole title.
    pub fn tab_fill_of(&self, b: &BoxModel) -> bool {
        b.look.tab_fill.unwrap_or(self.settings.tabs.fills(&self.tab_style_of(b)))
    }

    /// The + (add a tab) button: at the right of a box's title, or after its last tab.
    pub fn header_add_rect(&self, b: &BoxModel) -> Rect {
        if b.tabs.len() > 1 { self.header_layout(b).add } else { self.title_slot(b) }
    }

    /// Where a box's title has a field (its name, a search) and a folder's arrow: as high as
    /// Windows' text boxes, in the middle.
    pub fn title_area(&self, b: &BoxModel) -> Rect {
        let (r, h) = (self.shown_rect(b), header_of(b));
        let fh = h - if h < 36.0 { 8.0 } else { 12.0 };
        Rect::new(r.x + TITLE_LEFT, self.title_mid(b).clamp(r.y + fh / 2.0 + 2.0, r.y + h - fh / 2.0 - 2.0) - fh / 2.0, (r.w - 2.0 * TITLE_LEFT).max(20.0), fh)
    }

    /// Where the buttons in a box's title begin (the leftmost one shown).
    fn header_buttons_x(&self, b: &BoxModel) -> f32 {
        self.header_search_rect(b).x
    }

    /// How far an open box's title keeps its buttons without the pointer on it (0..1): with
    /// "keep title buttons visible", so its tabs never move as the pointer comes on to the title
    /// (it would land on another tab than the one aimed at). A rolled-up box shows them only
    /// when pointed at; something carried over a title leaves its tabs the whole of it.
    pub fn hdr_kept(&self, b: &BoxModel) -> f32 {
        let carried = self.drop_at.is_some() || self.own_drag.is_some() || matches!(self.drag, Drag::Items { .. });
        if self.look_of(b).buttons_always && !carried {
            self.openness(b)
        } else {
            0.0
        }
    }

    pub fn button_alpha(&self, b: &BoxModel) -> f32 {
        let k = if matches!(self.drag, Drag::None) { self.hdr_room(b.id) } else { 0.0 }.max(self.hdr_kept(b));
        if self.glass_tabs(b) { crate::glasstabs::button_alpha(k) } else { k }
    }

    pub fn buttons_visible(&self, b: &BoxModel) -> bool {
        !self.glass_tabs(b) || self.button_alpha(b) > 0.01
    }

    /// How far a title's tabs have made room for its buttons (0..1, eased).
    pub fn hdr_room(&self, id: u32) -> f32 {
        match self.hdr_rooms.get(&id) {
            Some((on, from, t0)) => {
                let to = if *on { 1.0 } else { 0.0 };
                from + (to - from) * ease_out(t0.gone() / HDR_ROOM_S)
            }
            None => 0.0,
        }
    }

    /// The pointer is on this box title now (None: on none): its tabs make room for the buttons,
    /// the ones of the title it left take it back.
    pub fn set_hover_hdr(&mut self, v: Option<(u32, Option<usize>, bool)>) {
        let (was, now) = (self.hover_hdr.map(|h| h.0), v.map(|h| h.0));
        self.hover_hdr = v;
        if was == now {
            return;
        }
        self.hdr_rooms.retain(|_, (on, _, t0)| *on || t0.gone() < HDR_ROOM_S);
        let animates = crate::pages::windows_animates();
        for (id, on) in [(was, false), (now, true)] {
            if let Some(id) = id {
                let from = if animates { self.hdr_room(id) } else if on { 1.0 } else { 0.0 };
                self.hdr_rooms.insert(id, (on, from, crate::beat::now()));
            }
        }
        crate::anim::set(true);
    }

    /// Where a dragged tab `from` would go in its box's title for pointer x: an index in the
    /// list without it.
    /// Another box whose title is under `p` (for combining boxes and moving tabs).
    pub fn header_target(&self, except: u32, p: Pt) -> Option<u32> {
        let (b, r) = self.box_at(p, 2.0, Some(except))?;
        (!self.locks(b).tabs && Rect::new(r.x, r.y, r.w, header_of(b)).inflate(2.0).contains(p)).then_some(b.id)
    }

    /// The pointer is on tab `t` of a box: open it after `ms` if it stays there.
    fn arm_tab_switch(&mut self, id: u32, t: usize, ms: u32) {
        if self.box_by_id(id).map(|b| b.active_tab == t).unwrap_or(true) {
            self.pending_tab = None;
            return;
        }
        if self.pending_tab != Some((id, t)) {
            self.pending_tab = Some((id, t));
            unsafe {
                SetTimer(Some(self.msg_hwnd), T_TABHOVER, ms, None);
            }
        }
    }

    fn tab_switch_pending(&mut self) {
        let Some((id, t)) = self.pending_tab.take() else { return };
        if let Hit::Header { id: h, tab: Some(ht), .. } = self.hit_test(self.cursor_dip()) {
            if h == id && ht == t {
                self.set_active_tab(id, t);
            }
        }
    }

    /// Show another tab (not an undo step).
    pub fn set_active_tab(&mut self, id: u32, t: usize) {
        let Some(index) = self.layout.boxes.iter().position(|b| b.id == id) else { return };
        let b = &self.layout.boxes[index];
        if b.active_tab == t || t >= b.tabs.len() {
            return;
        }
        let animate = crate::pages::windows_animates();
        let glass = self.glass_tabs(b);
        self.tab_background = (b.background(b.active_tab), self.box_made(b));
        if animate && glass {
            self.lens_lift(id);
        }
        let b = &self.layout.boxes[index];
        let reverse = self.tab_anim.filter(|(owner, _)| glass && *owner == id && self.tab_from == t);
        // Keep only the visible cells, before the tab and its scroll position change.
        self.tab_departing = if animate && glass {
            self.box_cells_in(b, b.rect.y, b.rect.bottom()).into_iter().map(|(_, key, cell)| {
                let (cell, alpha) = self.search_cell(b, &key, self.box_glided(b, &key, cell));
                (key, cell, alpha)
            }).collect()
        } else {
            Vec::new()
        };
        let now = crate::glasstabs::start(Instant::now(), reverse.map(|(_, t0)| t0));
        self.tab_from = b.active_tab;
        self.layout.boxes[index].active_tab = t;
        self.tab_anim = animate.then_some((id, now));
        self.scroll.remove(&id);
        self.layout_changed();
    }

    fn hdr_check(&mut self) {
        let Some((id, ..)) = self.hover_hdr else { return };
        match self.hit_test(self.cursor_dip()) {
            Hit::Header { id: h, tab, add } if h == id => {
                // (The tabs may have moved under a still pointer.)
                if self.hover_hdr != Some((id, tab, add)) {
                    self.set_hover_hdr(Some((id, tab, add)));
                    self.invalidate_local();
                }
                unsafe {
                    SetTimer(Some(self.msg_hwnd), T_HDRCHECK, 250, None);
                }
            }
            _ => {
                self.set_hover_hdr(None);
                self.invalidate();
            }
        }
    }

    /// The title button under the pointer (search or +): hover, and a tooltip after a rest.
    fn update_hdr_btn(&mut self, p: Pt, hh: Option<(u32, Option<usize>, bool)>) {
        let btn = match hh {
            Some((id, _, true)) => Some((id, 2u8)),
            Some((id, _, false)) if self.box_searched(id) => self.box_by_id(id).filter(|b| self.box_field_x(b).contains(p)).map(|_| (id, 3u8)),
            Some((id, _, false)) => self.box_by_id(id).filter(|b| self.on_title_search(b, p)).map(|_| (id, 1u8)),
            None => None,
        };
        if btn == self.hdr_btn.map(|(id, k, _)| (id, k)) {
            return;
        }
        self.hdr_btn = btn.map(|(id, k)| (id, k, crate::beat::now()));
        self.close_tips(false, true);
        unsafe {
            let _ = KillTimer(Some(self.msg_hwnd), T_BTNTIP);
            if btn.is_some() {
                SetTimer(Some(self.msg_hwnd), T_BTNTIP, self.tip_wait(), None);
            }
        }
        crate::anim::set(true);
        self.invalidate();
    }

    pub fn step_privacy(&mut self, now: Instant) {
        if let Some(fade) = &mut self.privacy_anim {
            if !fade.step(now, self.settings.privacy.on) {
                self.privacy_anim = None;
            }
        }
    }

    pub(crate) fn privacy_phase(&self) -> f32 {
        // Never save a partially revealed frame for the next startup.
        match &self.privacy_anim {
            Some(fade) => fade.phase,
            _ => u8::from(self.settings.privacy.on) as f32,
        }
    }

    pub fn privacy_on(&self) -> bool {
        self.privacy_as.get().unwrap_or_else(|| self.privacy_phase() >= PRIVATE_AT)
    }

    pub fn privacy_opacity(&self, touched: bool) -> (f32, f32) {
        if touched { privacy_weights(self.privacy_phase()) } else { (1.0, 0.0) }
    }

    /// Names and icons are hidden (as drawn).
    pub fn hides_names(&self) -> bool {
        self.privacy_on() && self.settings.privacy.names
    }

    /// Box and tab titles are hidden (as drawn).
    pub fn hides_titles(&self) -> bool {
        self.privacy_on() && self.settings.privacy.titles
    }

    /// The weather widget's place is hidden (as drawn).
    pub fn hides_place(&self) -> bool {
        self.privacy_on() && self.settings.privacy.place
    }

    /// Search and renaming stay closed: they show real names.
    pub fn names_private(&self) -> bool {
        self.settings.privacy.on && self.settings.privacy.names
    }


    pub fn privacy_animating(&self) -> bool {
        self.privacy_anim.is_some()
    }

    fn set_privacy(&mut self, on: bool) {
        if self.settings.privacy.on == on {
            return;
        }
        // Reverse from what was last painted, including a quick second toggle.
        let phase = self.privacy_phase();
        self.settings.privacy.on = on;
        self.privacy_anim = (self.settings.privacy.fade && crate::pages::windows_animates())
            .then(|| PrivacyFade { phase, last: Instant::now() });
        self.clip_privacy_changed();
        log::info!("privacy mode: {on}");
        if on {
            // (Nothing left showing a name: a name being typed, the search's results, a note
            // or task being typed on a widget it hides.)
            self.end_rename(true);
            self.close_search();
            self.widget_edit_close(true);
        }
        self.save_settings_now();
        self.hide_tip();
        // (Settings and Home show its switch.)
        self.send_settings(false, None);
        // Every screen drawn whole at once, nothing kept from before.
        self.draw_all_again();
    }

    /// The pointer came on something with a tooltip (`on`), or left it.
    pub(crate) fn tip_later(&mut self, on: bool) {
        self.close_tips(false, true);
        unsafe {
            if on {
                SetTimer(Some(self.msg_hwnd), T_BTNTIP, self.tip_wait(), None);
            } else {
                let _ = KillTimer(Some(self.msg_hwnd), T_BTNTIP);
            }
        }
    }

    fn btn_tip_due(&mut self) {
        // An icon in a widget, or a name there that is cut off.
        if let Some(text) = self.wid.tip.clone().filter(|_| matches!(self.drag, Drag::None) && self.menu.is_none() && !self.widget_held()) {
            self.btn_tip = Some((text, crate::tip::Spot { at: self.cursor_dip(), of: self.wid.tip_of }, crate::beat::now()));
            self.tip_changed();
            return;
        }
        // A folder box's title: where its folder is.
        if self.hdr_btn.is_none() {
            let path = self.folder_title_hover.and_then(|id| self.folder_box_path(id));
            if let Some(path) = path.filter(|_| matches!(self.drag, Drag::None) && self.menu.is_none() && !self.hides_titles()) {
                let title = self.folder_title_hover.and_then(|id| self.box_by_id(id)).map(|b| Rect { h: header_of(b), ..self.shown_rect(b) });
                self.btn_tip = Some((path, crate::tip::Spot { at: self.cursor_dip(), of: title }, crate::beat::now()));
                self.tip_changed();
            }
            return;
        }
        let Some((id, k, _)) = self.hdr_btn else { return };
        if !matches!(self.drag, Drag::None) || self.menu.is_some() || self.box_by_id(id).is_none() {
            return;
        }
        let text = t(self.lang, match k { 1 => S::SearchBox, 3 => S::Close, _ => S::AddTab });
        let of = self.box_by_id(id).map(|b| match k { 1 => self.header_search_rect(b), 3 => self.box_field_x(b), _ => self.header_add_rect(b) });
        self.btn_tip = Some((text.to_string(), crate::tip::Spot { at: self.cursor_dip(), of }, crate::beat::now()));
        self.tip_changed();
    }

    /// A title button's hover highlight (0..1, fading in).
    pub fn btn_hover(&self, id: u32, k: u8) -> f32 {
        match self.hdr_btn {
            Some((h, kk, t0)) if h == id && kk == k => ease_out(t0.gone() / HOVER_FADE_S),
            _ => 0.0,
        }
    }

    pub fn header_animating(&self) -> bool {
        let busy = |t0: Instant, s: f32| t0.gone() < s;
        self.hdr_btn.map(|(_, _, t0)| busy(t0, HOVER_FADE_S)).unwrap_or(false)
            || busy(self.hdr_hover_t0, HOVER_FADE_S)
            || self.hdr_rooms.values().any(|(_, _, t0)| busy(*t0, HDR_ROOM_S))
            || self.tab_grow.map(|(_, _, t0)| busy(t0, TAB_GROW_S)).unwrap_or(false)
            || self.tab_slide.as_ref().is_some_and(|s| busy(s.2, GLIDE_S))
            || self.glass_moving()
    }

    /// A new tab in a box, its title being edited. A folder box's new tab shows the open tab's
    /// folder and is named after it, as in File Explorer.
    fn add_tab(&mut self, id: u32) {
        if self.locks_of(id).tabs {
            return;
        }
        let folder = self.box_by_id(id).filter(|b| b.is_folder()).map(|b| b.folder_root().to_string());
        let title = match &folder {
            Some(f) => f.trim_end_matches('\\').rsplit('\\').next().unwrap_or("").to_string(),
            None => t(self.lang, S::NewTabTitle).to_string(),
        };
        let mut ix = None;
        let style = self.settings.default_style.clone();
        self.change_layout(|l, _| ix = layout::add_tab(l, id, &title, style));
        if let Some(tab) = ix {
            self.scroll.remove(&id);
            self.tab_grow = Some((id, tab, crate::beat::now()));
            crate::anim::set(true);
            if folder.is_some() {
                self.folder_moved(id);
            } else {
                self.begin_rename(RenameTarget::Box { id, tab });
            }
        }
    }

    /// What a tab says: its title (a folder box's tab in a subfolder: that folder's name).
    pub fn tab_label(&self, b: &BoxModel, i: usize) -> String {
        if b.is_folder() && b.tab_in_sub(i) {
            return b.tab_now(i).trim_end_matches('\\').rsplit('\\').next().unwrap_or("").to_string();
        }
        b.tabs.get(i).map(|t| t.title.clone()).unwrap_or_default()
    }

    /// A dragged tab released at `cur`: reorder in its own title, move into the box whose title
    /// is under the pointer, or tear off into a new box there.
    fn drop_tab(&mut self, id: u32, tab: usize, start: Pt, cur: Pt) {
        let Some(b) = self.box_by_id(id) else { return };
        if self.tab_in_title(b, cur) {
            let to = self.tab_place(b, (tab, start, cur)).unwrap_or(tab);
            self.tabs_glide(id, (tab, start, cur));
            self.change_layout(|l, _| {
                layout::move_tab(l, id, tab, to);
            });
            return;
        }
        if let Some(dst) = self.header_target(id, cur) {
            self.change_layout(|l, _| {
                layout::move_tab_to_box(l, id, tab, dst);
            });
            self.scroll.remove(&dst);
            return;
        }
        let (w, h) = (b.rect.w, b.rect.h);
        let bounds = Rect::new(0.0, 0.0, self.size_dip.0, self.size_dip.1);
        let r = Rect::new(cur.x - w / 2.0, cur.y - header_h() / 2.0, w, h).clamp_into(&self.room().clamp_into(&bounds));
        self.change_layout(|l, _| {
            layout::split_tab(l, id, tab, r);
        });
    }

    pub fn hit_test(&self, p: Pt) -> Hit {
        self.hit_test_with_cell(p, &mut None)
    }

    fn hit_test_with_cell(&self, p: Pt, hit_cell: &mut Option<Rect>) -> Hit {
        if !self.settings.show_icons || self.on_pill(p) || self.side_covers(p) {
            return Hit::Empty;
        }
        if let Some((b, r)) = self.box_at(p, EDGE / 2.0, None) {
            let open = self.fully_open(b);
            let (l, t, rr, bb) = (p.x < r.x + EDGE / 2.0, p.y < r.y + EDGE / 2.0, p.x > r.right() - EDGE / 2.0, p.y > r.bottom() - EDGE / 2.0);
            let lk = self.locks(b);
            if (l || t || rr || bb) && open && !lk.size {
                return Hit::Edge { id: b.id, l, t, r: rr, b: bb };
            }
            if p.y < r.y + header_of(b) {
                let hl = self.header_layout(b);
                let searched = self.box_searched(b.id);
                let (field, whole) = self.box_field(b);
                if searched && (whole || field.inflate(2.0).contains(p)) {
                    return Hit::Header { id: b.id, tab: None, add: false };
                }
                // (Something dragged over the title: no buttons there, its tabs fill it.)
                let dragging = self.drop_at.is_some() || self.own_drag.is_some() || matches!(self.drag, Drag::Items { .. });
                let buttons = self.buttons_visible(b);
                if buttons && !searched && hl.add.inflate(2.0).contains(p) && !lk.tabs && !(dragging && b.tabs.len() > 1) {
                    return Hit::Header { id: b.id, tab: None, add: true };
                }
                if (self.hover_hdr.map(|h| h.0 == b.id).unwrap_or(false) || self.hdr_kept(b) > 0.5) && self.on_title_search(b, p) {
                    return Hit::Header { id: b.id, tab: None, add: false };
                }
                // (A title button: no tab under it.)
                let on_btn = self.title_btn_at(p).is_some_and(|(id, _)| id == b.id);
                let tab = if b.tabs.len() > 1 && !on_btn {
                    hl.tabs.iter().position(|t| t.contains(p))
                } else {
                    None
                };
                return Hit::Header { id: b.id, tab, add: false };
            }
            if !open {
                return Hit::BoxBody { id: b.id };
            }
            let c = Self::content_rect(b);
            let m = self.metrics(Some(b));
            for (_, k, cell) in self.box_cells_in(b, p.y - 3.0 * m.cell_h, p.y + m.cell_h) {
                if cell.bottom() < c.y || cell.y > c.bottom() {
                    continue;
                }
                if self.hit_rect(&k, cell, &m).contains(p) && c.contains(p) {
                    *hit_cell = Some(cell);
                    return Hit::Item { key: k, in_box: Some(b.id) };
                }
            }
            return Hit::BoxBody { id: b.id };
        }
        // Hidden, or under the boxes-above window (not drawn there: they are on the desktop
        // window behind, which hit-tests them itself).
        if self.is_tucked(None) || (self.is_above() && !self.hit_desk) {
            return Hit::Empty;
        }
        // (The cell first: only the icons in the cell at the point are looked up at all.)
        for (k, c) in self.layout.loose.iter() {
            let cell = self.grid.cell_rect(*c);
            if !cell.inflate(2.0).contains(p) || !self.items.contains_key(k) || self.search_hides(k) {
                continue;
            }
            if self.hit_rect(k, cell, &self.metrics(None)).contains(p) {
                *hit_cell = Some(cell);
                return Hit::Item { key: k.clone(), in_box: None };
            }
        }
        Hit::Empty
    }

    pub fn to_dip(&self, x: i32, y: i32) -> Pt {
        Pt {
            x: x as f32 / self.scale,
            y: y as f32 / self.scale,
        }
    }

    pub fn to_screen(&self, p: Pt) -> (i32, i32) {
        (self.origin_px.x + (p.x * self.scale).round() as i32, self.origin_px.y + (p.y * self.scale).round() as i32)
    }

    /// A point in our window's client area (the boxes-above window starts lower when the
    /// taskbar is at the top).
    pub fn client_dip(&self, x: i32, y: i32) -> Pt {
        self.to_dip(x + self.above_off.0, y + self.above_off.1)
    }

    pub fn screen_to_dip(&self, x: i32, y: i32) -> Pt {
        self.to_dip(x - self.origin_px.x, y - self.origin_px.y)
    }

    // ---------------------------------------------------------------- model changes

    /// Put icons where the sorting rules say: `which` = those keys (None = every icon), `fresh`
    /// = they just appeared (unmatched ones go to the "new icons" tab). Icons go in name order.
    pub fn apply_rules(&mut self, which: Option<&BTreeSet<ItemKey>>, fresh: bool) -> bool {
        if self.layout.rules.is_empty() && !(fresh && self.layout.new_items_to.is_some()) {
            return false;
        }
        let mut its: Vec<&Item> = self.items.values().filter(|i| i.source != Source::Folder && which.map(|w| w.contains(&i.key)).unwrap_or(true)).collect();
        its.sort_by_cached_key(|i| i.display_name.to_lowercase());
        deskboxes_core::rules::apply(&mut self.layout, &its, fresh, deskboxes_core::rules::now_filetime())
    }

    /// "Sort the desktop now": one undo step. With no rules yet: the default boxes, with a rule
    /// for each (it did nothing before, which said nothing about what it is for).
    pub fn sort_now(&mut self) {
        if self.layout.rules.is_empty() {
            if self.apply_template() > 0 {
                self.hist.label_last("sorting");
                self.offer_undo("sorting");
            }
            return;
        }
        let before = self.layout.clone();
        if self.apply_rules(None, false) {
            layout::evict_from_boxes(&mut self.layout, &self.grid);
            self.hist.record(before, &self.layout);
            self.hist.label_last("sorting");
            self.layout_changed();
            self.offer_undo("sorting");
        }
        log::info!("sort now: {} rule(s)", self.layout.rules.len());
    }

    /// Icons that appeared since the last scan (not ones dropped somewhere on purpose): sorted
    /// by the rules; with "keep sorted" every icon is.
    fn sort_new_items(&mut self, old: &BTreeSet<ItemKey>, dropped: &[ItemKey]) -> bool {
        // (The first scan with nothing known before: everything is "new", nothing appeared. A
        // desktop scanned empty before is another thing: its first file did appear.)
        let appeared: BTreeSet<ItemKey> = if old.is_empty() && !self.scanned_once {
            BTreeSet::new()
        } else {
            self.items.keys().filter(|k| !old.contains(*k) && !dropped.contains(*k)).cloned().collect()
        };
        let mut moved = false;
        if self.layout.keep_sorted {
            moved |= self.apply_rules(None, false);
        }
        if !appeared.is_empty() {
            let m = self.apply_rules(Some(&appeared), true);
            if m {
                log::info!("rules: sorted new icon(s) of {}", appeared.len());
            }
            moved |= m;
        }
        moved
    }

    pub fn change_layout(&mut self, f: impl FnOnce(&mut MonitorLayout, &Grid)) {
        // (A drag that took things to another page: recorded against the layout before it, so
        // one undo puts them back on their page.)
        let before = self.pages.before.take().unwrap_or_else(|| self.layout.clone());
        self.sync_roll();
        f(&mut self.layout, &self.grid);
        self.finish_layout_change(before);
    }

    pub(crate) fn replace_saved_layout(&mut self, layout: MonitorLayout) {
        let before = self.pages.before.take().unwrap_or_else(|| self.layout.clone());
        self.layout = layout;
        self.arrange_screens();
        self.sync_roll();
        if self.scanned_once {
            self.reconcile_pages(&self.present_keys());
        }
        self.finish_layout_change(before);
    }

    fn finish_layout_change(&mut self, before: MonitorLayout) {
        // (The sidebar may have changed: always visible, what is under it moves beside it.)
        self.sync_roll();
        self.side_make_room_here();
        if self.layout.keep_sorted {
            self.apply_rules(None, false);
        }
        layout::evict_from_boxes(&mut self.layout, &self.grid);
        if self.layout != before {
            self.note_comings(&before);
            self.hist.record(before, &self.layout);
            self.layout_changed();
        }
    }

    /// Boxes and widgets that came with a change, or went: they fade in and out, undone and redone too. (Not what only
    /// went elsewhere: a box into a group or out of it, a widget into the sidebar.)
    fn note_comings(&mut self, before: &MonitorLayout) {
        self.tasks_moved(before);
        if !crate::pages::windows_animates() || before.page != self.layout.page || !matches!(self.drag, Drag::None) || !self.scanned_once {
            return;
        }
        let now = crate::beat::now();
        let tab_in = |l: &MonitorLayout, b: &BoxModel| b.tabs.iter().any(|t| l.boxes.iter().any(|x| x.tabs.iter().any(|y| y.id == t.id)));
        let mut gone: Vec<BoxModel> = before.boxes.iter().filter(|b| self.box_by_id(b.id).is_none() && !tab_in(&self.layout, b)).cloned().collect();
        // (Their icons are on the desktop already.)
        gone.iter_mut().flat_map(|b| &mut b.tabs).for_each(|t| t.items.clear());
        self.box_gone.extend(gone.into_iter().map(|b| (b, now)));
        let new: Vec<u32> = self.layout.boxes.iter().filter(|b| before.boxes.iter().all(|x| x.id != b.id) && !tab_in(before, b)).map(|b| b.id).collect();
        self.box_new.extend(new.into_iter().map(|id| (id, now)));
        let gone: Vec<_> = before.widgets.iter().filter(|w| self.widget_by_id(w.id).is_none()).cloned().collect();
        self.wid.gone.extend(gone.into_iter().filter(|w| crate::widgets::on(w, "anim", true)).map(|w| (w, now)));
        let new: Vec<u32> = self.layout.widgets.iter().filter(|w| before.widgets.iter().chain(&before.sidebar.widgets).all(|x| x.id != w.id)).map(|w| w.id).collect();
        for id in new {
            self.widget_appears(id);
        }
        if !self.box_gone.is_empty() || !self.box_new.is_empty() || !self.wid.gone.is_empty() {
            crate::anim::set(true);
        }
    }

    /// How much there is of box `id` as it comes (0..1).
    pub fn box_come(&self, id: u32) -> f32 {
        self.box_new.iter().find(|n| n.0 == id).map_or(1.0, |n| ease_out(n.1.gone() / crate::pace::NORMAL))
    }

    /// Tell the layout which boxes roll up (`RollCtx`): loose icons may sit in their roll-down
    /// area.
    pub fn sync_roll(&mut self) {
        let keep_out = self.side_keep_out().unwrap_or_default();
        self.layout.roll = deskboxes_core::model::RollCtx { edges: self.settings.rollup.edges, work: self.work, header: header_h(), title: title_basis(), keep_out };
        self.side_relayout();
    }

    pub fn layout_changed(&mut self) {
        self.layout_gen = self.layout_gen.wrapping_add(1);
        // (A box gone while its title was typed: the keys go to the desktop again.)
        if self.box_edit.as_ref().is_some_and(|e| self.box_by_id(e.id).is_none_or(|b| e.tab >= b.tabs.len())) {
            self.end_rename(false);
        }
        // The page shown on another screen now (undo, a saved layout): that screen in use first so
        // `sync_roll` sees the right work rect.
        self.screen_sync();
        self.sync_roll();
        self.preview_cache = None;
        // Another page now (undo, a saved layout): it slides in.
        self.page_check_shown();
        // Undo, a saved layout or a deleted box can change what folder boxes show.
        self.folder_sync();
        if self.settings_open_request.is_some() && self.settings_sig() != self.settings_sent {
            self.send_settings(false, None);
        } else {
            self.settings_view_check();
        }
        if self.multi_screen() {
            self.for_each_screen(|a| a.ensure_backdrops());
        } else {
            self.ensure_backdrops();
        }
        self.save_soon();
        self.widget_tick();
        self.invalidate();
    }

    /// Write the layout in a moment (changes close together are written once).
    pub fn save_soon(&mut self) {
        unsafe {
            SetTimer(Some(self.msg_hwnd), T_SAVE, 1000, None);
        }
    }

    /// The main screen's window (the first one made; it outlives the others).
    pub fn main_hwnd(&self) -> HWND {
        if self.cur == 0 {
            self.hwnd
        } else {
            self.screens.first().map(|s| s.hwnd).unwrap_or(self.hwnd)
        }
    }

    pub fn save(&mut self) {
        // Written (after the day's backup) by the saver thread: here only copied.
        self.layout_access.queue(crate::saver::LayoutJob {
            layouts: self.paths.layouts.clone(),
            backups: self.paths.backups.clone(),
            topology: self.topology.clone(),
            layout: self.layout.clone(),
        });
        self.save_snapshot();
        self.write_scene();
    }

    /// The icon snapshot (for a fast next start), when its items or icons changed since it was
    /// last written (a layout change alone does not touch it). Encoded and written off the UI
    /// thread.
    pub fn save_snapshot(&mut self) {
        // (Without a desktop folder's icons, the one there is stays: the next start shows them.)
        if !self.scanned_once || !self.snapshot_dirty || !self.desktop_whole {
            return;
        }
        self.snapshot_dirty = false;
        // Icon ids are renumbered densely for the snapshot.
        let used: std::collections::HashSet<u32> = self.items.values().map(|i| i.icon).collect();
        let mut ids: Vec<u32> = self.icon_imgs.keys().copied().filter(|id| used.contains(id)).collect();
        ids.sort();
        let remap: HashMap<u32, u32> = ids.iter().enumerate().map(|(i, id)| (*id, i as u32)).collect();
        let s = deskboxes_core::snapshot::SnapshotParts {
            source_id: match &self.args.desktop_dir {
                Some(d) => format!("fixture:{}", d.display()),
                None => "desktop".into(),
            },
            dpi: self.screens.first().map_or((self.scale * 96.0) as u32, |s| s.mon.dpi),
            icon_px: self.icon_px,
            cell_w: self.primary_cell_px().0,
            cell_h: self.primary_cell_px().1,
            items: self
                .items
                .values()
                .cloned()
                .map(|mut i| {
                    i.icon = remap.get(&i.icon).copied().unwrap_or(0);
                    i
                })
                .collect(),
            icons: ids.iter().map(|id| self.icon_imgs[id].clone()).collect(),
        };
        crate::saver::snapshot(crate::saver::SnapshotJob { path: self.paths.snapshot.clone(), snap: s });
    }

    /// Test/diagnostic output: every visible item and box in screen pixels.
    pub fn write_scene(&self) {
        let Some(p) = &self.args.scene_out else { return };
        let px = |r: Rect| {
            let (x, y) = self.to_screen(Pt { x: r.x, y: r.y });
            json!([x, y, (r.w * self.scale).round() as i32, (r.h * self.scale).round() as i32])
        };
        let items: Vec<Value> = self
            .visible_cells()
            .into_iter()
            .map(|(k, cell, b)| {
                let it = &self.items[&k];
                json!({ "key": k.0, "name": it.display_name, "path": it.parsing_name, "rect": px(self.hit_rect(&k, cell, &self.metrics_of(b))), "box": b, "selected": self.sel.is_selected(&k) })
            })
            .collect();
        let boxes: Vec<Value> = self
            .layout
            .boxes
            .iter()
            .map(|b| {
                let hl = self.header_layout(b);
                let tabs: Vec<Value> = b.tabs.iter().enumerate().map(|(i, t)| json!({"title": t.title, "items": t.items.len(), "rect": hl.tabs.get(i).map(|r| px(*r))})).collect();
                json!({ "id": b.id, "rect": px(b.rect), "tabs": tabs, "active": b.active_tab, "view": b.view, "icon_size": b.icon_size })
            })
            .collect();
        let widgets: Vec<Value> = self.layout.widgets.iter().map(|w| json!({ "id": w.id, "kind": w.kind, "rect": px(self.widget_rect(w)) })).collect();
        let v = json!({ "items": items, "boxes": boxes, "widgets": widgets, "scale": self.scale, "loose": self.layout.loose.len() });
        let _ = persist::write_atomic(p, serde_json::to_string_pretty(&v).unwrap_or_default().as_bytes());
    }

    /// Icons this scan removes, recorded where they are drawn now so they can fade out there.
    /// Not when the same scan adds icons (a rename or a move shows as remove + add).
    fn capture_vanishing(&mut self, items: &[Item], first: bool) {
        if first || !self.settings.show_icons {
            return;
        }
        let new: std::collections::HashSet<&ItemKey> = items.iter().map(|i| &i.key).collect();
        let removed: Vec<ItemKey> = self.items.keys().filter(|k| !new.contains(k)).cloned().collect();
        if removed.is_empty() || items.iter().any(|i| !self.items.contains_key(&i.key)) || removed.len() > 64 {
            return;
        }
        let now = crate::beat::now();
        for (k, cell, bx) in self.visible_cells() {
            if !removed.contains(&k) {
                continue;
            }
            let Some(it) = self.items.get(&k) else { continue };
            let m = self.metrics_of(bx);
            let (lw, full, row) = self.label_spec(&k, cell, &m);
            let (icon_rect, label) = self.item_parts(&k, cell, full, &m);
            let lk = App::lkey(&k, lw, full, row);
            self.vanishing.push(Vanish {
                icon: self.icon_bitmap(it, &m).map(|(_, b)| b.clone()),
                label: self.labels.get(&lk).map(|l| (l.l.clone(), self.label_bmps.get(&lk).cloned())),
                icon_rect,
                label_at: Pt { x: label.x, y: label.y },
                in_box: bx,
                t0: now,
            });
        }
        if !self.vanishing.is_empty() {
            crate::anim::set(true);
            self.invalidate();
        }
    }

    pub fn vanish_animating(&mut self) -> bool {
        self.vanishing.retain(|v| v.t0.gone() < VANISH_S);
        self.appearing.retain(|_, t0| t0.gone() < APPEAR_S);
        let on = |t0: &Instant| t0.gone() < crate::pace::NORMAL;
        self.box_gone.retain(|(_, t0)| on(t0));
        self.box_new.retain(|(_, t0)| on(t0));
        self.wid.gone.retain(|(_, t0)| on(t0));
        !self.vanishing.is_empty() || !self.appearing.is_empty()
    }

    /// Icons this scan adds grow and fade in where they go (the mirror of `capture_vanishing`).
    /// Not on the first scan, not for many at once, and not when the same scan removes icons
    /// (a rename or a move shows as remove + add).
    fn capture_appearing(&mut self, old: &BTreeSet<ItemKey>, first: bool) {
        if first || !self.scanned_once || old.is_empty() || !self.settings.show_icons || !crate::pages::windows_animates() {
            return;
        }
        if old.iter().any(|k| !self.items.contains_key(k)) {
            return;
        }
        let added: Vec<ItemKey> = self.items.keys().filter(|k| !old.contains(*k)).cloned().collect();
        if added.is_empty() || added.len() > 64 {
            return;
        }
        let now = crate::beat::now();
        for k in added {
            self.appearing.insert(k, now);
        }
        crate::anim::set(true);
        self.invalidate();
    }

    /// How far an appearing icon is (eased 0..1; 1 = there, or not appearing).
    pub fn appear_t(&self, k: &ItemKey) -> f32 {
        match self.appearing.get(k) {
            Some(t0) => ease_out(t0.gone() / APPEAR_S),
            None => 1.0,
        }
    }

    /// Icon images no item uses any more (thumbnails of files gone or changed, a folder box's
    /// last folder) go, on the CPU and the GPU: unless the worker may hand their id out again
    /// (`keep`), or a size of one still used is made from them.
    pub fn evict_icons(&mut self, keep: &[u32]) {
        let mut live: std::collections::HashSet<u32> = keep.iter().copied().collect();
        live.extend(self.items.values().map(|i| i.icon));
        self.views.sized.retain(|(base, _), _| live.contains(base));
        self.views.pending.retain(|(base, _)| live.contains(base));
        live.extend(self.views.sized.values().copied());
        let (n_img, n_bmp) = (self.icon_imgs.len(), self.bitmaps.len());
        self.icon_imgs.retain(|id, _| live.contains(id));
        self.bitmaps.retain(|id, _| live.contains(id));
        self.uploads.retain(|id| live.contains(id));
        self.fx_cache.borrow_mut().retain_icons(|id| live.contains(&id));
        let (d_img, d_bmp) = (n_img - self.icon_imgs.len(), n_bmp - self.bitmaps.len());
        if d_img + d_bmp > 0 {
            log::info!("icons let go: {d_img} image(s), {d_bmp} bitmap(s); {} / {} kept", self.icon_imgs.len(), self.bitmaps.len());
            self.snapshot_dirty = true;
        }
    }

    fn apply_scan(&mut self, items: Vec<Item>, icons: Vec<(u32, IconImage)>, native: Option<deskboxes_shell::view::NativeView>, ms: f64, first: bool, whole: bool) {
        let t = Instant::now();
        let was_whole = std::mem::replace(&mut self.desktop_whole, whole);
        if !whole {
            log::warn!("a desktop folder could not be listed: its icons keep their places");
        }
        self.sync_roll();
        // What the icon snapshot holds changed (new icons, items that are not the same): a scan
        // that found everything as it was writes nothing.
        if !icons.is_empty() || items.len() != self.items.len() || items.iter().any(|it| self.items.get(&it.key) != Some(it)) {
            self.snapshot_dirty = true;
        }
        if first && !self.seeded {
            // The worker numbers icons independently of an unusable snapshot: replace the table.
            self.bitmaps.clear();
            self.icon_imgs.clear();
            self.uploads.clear();
            self.upload_retries = Default::default();
            self.views.forget_icons();
        }
        self.views.forget_texts();
        for (id, img) in icons {
            self.uploads.remove(&id);
            match self.gpu.bitmap(&img) {
                Ok(b) => {
                    self.bitmaps.insert(id, b);
                }
                Err(e) => log::warn!("icon upload: {e}"),
            }
            self.icon_imgs.insert(id, std::sync::Arc::new(img));
        }
        let old: BTreeSet<ItemKey> = self.items.keys().cloned().collect();
        self.capture_vanishing(&items, first);
        // Labels of renamed and departed icons go (only theirs: the rest stay made).
        let mut stale: HashSet<ItemKey> = HashSet::new();
        let mut new_items = FastMap::with_capacity_and_hasher(items.len(), Default::default());
        for it in items {
            if let Some(o) = self.items.get(&it.key) {
                if o.display_name != it.display_name {
                    stale.insert(it.key.clone());
                }
            }
            new_items.insert(it.key.clone(), it);
        }
        stale.extend(self.items.keys().filter(|k| !new_items.contains_key(*k)).cloned());
        self.items = new_items;
        self.views.picture_keys = None;
        self.search.categories.clear();
        self.views.covers.retain_items(self.items.values());
        self.capture_appearing(&old, first);
        self.items_gen += 1;
        self.shown_cache.borrow_mut().clear();
        // (The first scan too: the snapshot's names are the ones shown already.)
        self.forget_labels(&stale);
        if let Some(nv) = &native {
            if nv.spacing.0 > 0 && nv.spacing.1 > 0 {
                let cp = (nv.spacing.0 as u32, nv.spacing.1 as u32);
                if self.desktop_mode {
                    // Same transition as a dock notification, before reconciliation can forget
                    // a temporarily out-of-grid icon. Applies to every screen, not just focus.
                    self.refresh_shell_grid(Some(cp));
                } else if cp != self.cell_px {
                    log::info!("grid cell from Explorer's view: {cp:?} px (was {:?})", self.cell_px);
                    self.cell_px = cp;
                    self.grid = Grid::new(self.work, cp.0 as f32 / self.scale, cp.1 as f32 / self.scale);
                }
            } else {
                log::warn!("Explorer view spacing unavailable; grid cell stays {:?}", self.cell_px);
            }
            // (The first listing lacked a folder: what it placed is placed anew.)
            if !nv.positions.is_empty() && (!was_whole || self.layout.loose.is_empty()) && self.layout.boxes.is_empty() {
                self.layout.loose.clear();
                self.import_native_positions(&nv.positions);
            }
        } else if first {
            log::warn!("Explorer's desktop view unavailable; grid cell stays {:?} px", self.cell_px);
        }
        // New items from a drop go where they were dropped.
        let present: Vec<ItemKey> = {
            let mut v: Vec<&Item> = self.items.values().filter(|i| i.source != Source::Folder).collect();
            v.sort_by_cached_key(|i| i.display_name.to_lowercase());
            v.into_iter().map(|i| i.key.clone()).collect()
        };
        let mut dropped: Vec<ItemKey> = vec![];
        if !was_whole {
            // A desktop folder is back: its icons have their places, and are not new.
            let placed: HashSet<ItemKey> = layout::with_placed(&self.layout, &[]).into_iter().collect();
            dropped.extend(present.iter().filter(|k| !old.contains(*k) && placed.contains(*k)).cloned());
        }
        if let Some((when, at, bx)) = self.pending_drop {
            if when.elapsed().as_secs() < 10 {
                let fresh: Vec<ItemKey> = present.iter().filter(|k| !old.contains(*k) && !self.known_before_drop.contains(*k)).cloned().collect();
                let fresh = self.of_the_drop(fresh);
                dropped.extend(fresh.iter().cloned());
                if !fresh.is_empty() {
                    // On the page it was dropped on, even if another is shown by now.
                    let page = self.pending_drop_page.take().filter(|p| deskboxes_core::pages::index_of(&self.layout, *p).is_some()).unwrap_or(self.layout.page);
                    let g = self.grid_of_page(page);
                    deskboxes_core::pages::with_page(&mut self.layout, page, |l| match bx {
                        Some(id) => {
                            layout::move_to_box(l, &fresh, id, None);
                        }
                        None => layout::move_to_grid(l, &fresh, g.cell_at(at), &g),
                    });
                    self.pending_drop = None;
                }
            } else {
                self.pending_drop = None;
            }
        }
        let mut created: Option<ItemKey> = None;
        if let Some((when, at, bx, before, page)) = self.pending_new.clone() {
            if when.elapsed().as_secs() < 10 {
                // One file was made: the newest, if others came meanwhile (a download done just then).
                let fresh = present.iter().filter(|k| !before.contains(*k) && !old.contains(*k) && !dropped.contains(k));
                if let Some(k) = fresh.max_by_key(|k| self.items.get(*k).map_or(0, |i| i.modified)).cloned() {
                    // On the page the menu was opened on, even if another is shown by now.
                    let page = Some(page).filter(|p| deskboxes_core::pages::index_of(&self.layout, *p).is_some()).unwrap_or(self.layout.page);
                    let g = self.grid_of_page(page);
                    let one = std::slice::from_ref(&k);
                    deskboxes_core::pages::with_page(&mut self.layout, page, |l| match bx.filter(|id| l.boxes.iter().any(|b| b.id == *id && !b.is_folder())) {
                        Some(id) => {
                            layout::move_to_box(l, one, id, None);
                        }
                        None => layout::move_to_grid(l, one, g.cell_at(at), &g),
                    });
                    dropped.push(k.clone());
                    self.no_glide.insert(k.clone());
                    created = Some(k);
                    self.pending_new = None;
                }
            } else {
                self.pending_new = None;
            }
        }
        // Icons an undo brought back: where they were.
        let back = self.place_returning(&old, &present);
        dropped.extend(back.iter().cloned());
        self.no_glide.extend(back);
        // A new icon named after "New": the rules sort it now.
        let renamed_new = self.sort_after_rename.clone().filter(|k| self.rename.as_ref().map(|r| &r.key) != Some(k) && (self.scanned_once || !old.is_empty()));
        let changed = self.reconcile_pages(&present);
        let changed = self.sort_new_items(&old, &dropped) | changed;
        let changed = match renamed_new {
            Some(k) if self.items.contains_key(&k) => {
                self.sort_after_rename = None;
                let one: BTreeSet<ItemKey> = std::iter::once(k).collect();
                self.apply_rules(Some(&one), true) | changed
            }
            _ => changed,
        };
        self.fill_folder_boxes();
        // (Only once every icon is known.)
        if whole && self.template_pending {
            self.template_pending = false;
            self.save_settings_soon();
            // Nothing is sorted before Setup is applied (organize, one empty box, or keep).
            if self.args.first_run_template {
                log::info!("first run: the default boxes");
                // New icons are on the main screen (with the pointer on another one, the
                // template found none there: 2026-11-24).
                self.enter_screen(0);
                self.apply_template();
            }
            // Setup: the start, the look, widgets (its window opens with the host).
            // (Marked as offered when it is answered: closed unanswered, Home offers it.)
            if !self.settings.setup_offered && self.args.desktop_dir.is_none() {
                self.settings_page = Some("setup".into());
                self.send_settings(true, None);
            }
        }
        self.sel.set.retain(|k| self.items.contains_key(k));
        if !self.scanned_once {
            self.widget_tick();
        }
        self.scanned_once = true;
        self.stats.items = self.items.len();
        self.stats.scan_ms = ms;
        if first {
            self.stats.reconcile_ms = self.t0.elapsed().as_secs_f64() * 1000.0;
            log::info!(
                "PHASE reconcile ms={:.1} items={} apply_ms={:.1}",
                self.stats.reconcile_ms,
                self.items.len(),
                t.elapsed().as_secs_f64() * 1000.0
            );
            if let Some(ms) = self.args.exit_after {
                unsafe {
                    SetTimer(Some(self.msg_hwnd), T_EXIT, ms, None);
                }
            }
        }
        if let Some(k) = created {
            self.sel.set = std::iter::once(k.clone()).collect();
            self.sel.focus = Some(k.clone());
            self.sort_after_rename = Some(k.clone());
            self.pending_rename = Some(k);
        }
        if changed || first {
            unsafe {
                SetTimer(Some(self.msg_hwnd), T_SAVE, 1000, None);
            }
        }
        // Home's counts in an open Settings (they read 0 icons after the first scan, until
        // something else was changed: round 26).
        self.settings_view_check();
        if first && self.hide_after_scan {
            self.hide_after_scan = false;
            self.draw();
            if !self.all_frames_ready() {
                // hide_if_shown can finish the handoff after a later successful draw.
                log::warn!("the first scan could not be drawn: Explorer's icons stay");
                return;
            }
            let th = Instant::now();
            let s = hide::set_hidden(true);
            self.stats.hide_ms = th.elapsed().as_secs_f64() * 1000.0;
            log::info!("PHASE hide_icons (after first scan) ms={:.1} state={s:?}", self.stats.hide_ms);
            self.hide_again_if(&s);
            return;
        }
        if let Some(k) = self.pending_rename.take() {
            self.begin_rename(RenameTarget::Item(k));
        }
        self.invalidate();
    }

    /// Of icons `fresh` that came while a drop or paste was awaited, its own: those with a dropped
    /// file's name (Windows may add " - Copy" or " (2)"). All, if none has one or no name is known.
    fn of_the_drop(&mut self, fresh: Vec<ItemKey>) -> Vec<ItemKey> {
        if fresh.is_empty() || self.pending_drop_names.is_empty() {
            return fresh;
        }
        let names = &self.pending_drop_names;
        let ours: Vec<ItemKey> = fresh
            .iter()
            .filter(|k| self.items.get(*k).is_some_and(|i| dropped_name(&i.parsing_name, names)))
            .cloned()
            .collect();
        if ours.is_empty() { fresh } else { ours }
    }

    /// A drop or a paste at `at` (into box `bx`) is on its way: its files (`paths`, those known)
    /// are placed there when they come.
    pub fn await_drop(&mut self, at: Pt, bx: Option<u32>, paths: &[String]) {
        self.pending_drop = Some((Instant::now(), at, bx));
        self.pending_drop_page = Some(self.layout.page);
        self.known_before_drop = self.items.keys().cloned().collect();
        self.pending_drop_names = drop_names(paths);
    }

    /// A screen reader puts the focus on the icon `key` of window `h`.
    fn focus_icon(&mut self, h: HWND, key: &str) {
        let Some(k) = self.items.keys().find(|k| *k.0 == *key).cloned() else { return };
        if let Some(i) = self.screen_of_hwnd(h).filter(|i| *i != self.cur) {
            self.use_screen(i);
        }
        self.sel.set = std::iter::once(k.clone()).collect();
        self.sel.focus = Some(k);
        self.invalidate();
    }

    /// First run on the real desktop: keep the user's arrangement (Explorer's own positions).
    fn import_native_positions(&mut self, pos: &[(String, i32, i32)]) {
        let by_path: HashMap<String, ItemKey> = self.items.values().map(|i| (i.parsing_name.to_lowercase(), i.key.clone())).collect();
        let lv = hide::listview();
        let mut n = 0;
        // The list view's client origin on screen, once (unless it is mirrored: then per icon).
        let to_screen = |x: i32, y: i32| {
            let mut pt = POINT { x, y };
            unsafe {
                let _ = ClientToScreen(lv, &mut pt);
            }
            pt
        };
        let (o, o1) = (to_screen(0, 0), to_screen(1, 1));
        let plain = o1.x - o.x == 1 && o1.y - o.y == 1;
        // Cells taken, and by how many icons (the first one there keeps it).
        let mut taken: HashMap<Cell, usize> = HashMap::new();
        for c in self.layout.loose.values() {
            *taken.entry(*c).or_default() += 1;
        }
        for (p, x, y) in pos {
            let Some(k) = by_path.get(&p.to_lowercase()) else { continue };
            let pt = if plain { POINT { x: o.x + x, y: o.y + y } } else { to_screen(*x, *y) };
            let d = self.screen_to_dip(pt.x, pt.y);
            let c = self.grid.cell_at(Pt {
                x: d.x + self.grid.cell_w / 2.0 - self.grid.origin.x.min(0.0),
                y: d.y + self.grid.cell_h / 2.0 - 1.0,
            });
            if taken.get(&c).is_none_or(|n| *n == 0) {
                *taken.entry(c).or_default() += 1;
                if let Some(was) = self.layout.loose.insert(k.clone(), c) {
                    if let Some(n) = taken.get_mut(&was) {
                        *n -= 1;
                    }
                }
                n += 1;
            }
        }
        log::info!("imported {n} of {} native icon positions", pos.len());
    }

    // ---------------------------------------------------------------- host / menus

    pub(crate) fn start_host(&mut self) {
        let Some(exe) = find_host(&self.args) else {
            log::error!("shell host not found next to {}; context menus unavailable", exe_dir().display());
            return;
        };
        if self.host.is_some() || self.quitting || self.host_starting {
            return;
        }
        // A new host holds no prefetch.
        self.host_prefetch = None;
        // Failing again and again: a pause, then tried again (it used to give up until Deskboxes
        // started again, leaving the desktop without context menus).
        if let Some(t) = self.host_backoff {
            if t > Instant::now() {
                let ms = (t - Instant::now()).as_millis().max(100) as u32;
                unsafe {
                    SetTimer(Some(self.msg_hwnd), T_HOST_RETRY, ms, None);
                }
                return;
            }
            self.host_backoff = None;
        }
        self.host_starts.retain(|t| t.elapsed().as_secs() < 60);
        if self.host_starts.len() >= 5 {
            log::error!("shell host restarted 5 times in a minute; trying again in 30 s");
            self.host_starts.clear();
            self.host_backoff = Some(Instant::now() + std::time::Duration::from_secs(30));
            unsafe {
                SetTimer(Some(self.msg_hwnd), T_HOST_RETRY, 30_000, None);
            }
            return;
        }
        self.host_starts.push(crate::beat::now());
        // One host at a time: one that never connected (a slow start) is ended, not left to
        // hold on (its pipe name is its own too).
        let old = self.host_child.take();
        self.host_starting = true;
        self.host_count += 1;
        let session = {
            let mut s = 0u32;
            unsafe {
                let _ = windows::Win32::System::RemoteDesktop::ProcessIdToSessionId(std::process::id(), &mut s);
            }
            s
        };
        let name = format!("deskboxes-host-{session}-{}-{}", std::process::id(), self.host_count);
        let lang = self.lang.code();
        let light = self.light;
        let n = self.host_count;
        // (On a thread of its own: at sign-in a virus scanner can hold a program's start for
        // seconds, and the desktop did not answer meanwhile.)
        let profile = self.args.profile.clone();
        std::thread::spawn(move || {
            if let Some(mut c) = old {
                let _ = c.kill();
                let _ = c.wait_timeout_ms(500);
            }
            let started = deskboxes_ipc::spawn_host(&exe, &name, profile.as_deref());
            match &started {
                Ok(c) => log::info!("shell host started pid={} {}", c.id(), exe.display()),
                Err(e) => log::error!("cannot start the shell host {}: {e}", exe.display()),
            }
            let ok = started.is_ok();
            events::post(Ev::HostStarted(started));
            if !ok {
                return;
            }
            match deskboxes_ipc::HostClient::connect(&name, std::time::Duration::from_secs(30), move |m| match m {
                Some(v) => events::post(Ev::HostMsg(v)),
                None => events::post(Ev::HostGone(n)),
            }) {
                Ok(c) => {
                    let _ = c.send("hello", json!({ "proto": deskboxes_ipc::PROTO, "lang": lang, "theme": if light { "light" } else { "dark" } }));
                    events::post(Ev::HostReady(n, c));
                }
                Err(e) => {
                    log::error!("cannot connect to the shell host: {e}");
                    events::post(Ev::HostGone(n));
                }
            }
        });
    }

    fn folder_arg(&self) -> String {
        self.args.desktop_dir.as_ref().map(|d| d.display().to_string()).unwrap_or_default()
    }

    pub(crate) fn copy_items(&self, paths: Vec<String>, cut: bool) {
        if !paths.is_empty() {
            let _ = self.worker.send(Req::Clipboard { paths, cut });
        }
    }

    fn selection_paths(&self) -> Vec<String> {
        self.selected_in_order().iter().filter_map(|k| self.items.get(k)).map(|i| i.parsing_name.clone()).collect()
    }

    fn menu_request(&self, hit: &Hit, at: Pt, new_rect: Option<Rect>) -> Value {
        match hit {
            Hit::Item { .. } => {
                let items = self.selection_paths();
                json!({ "kind": "item", "items": items, "folder": self.folder_arg(), "shift": key_down(VK_SHIFT), "extra": self.item_extra(&items) })
            }
            _ => {
                let bid = match hit {
                    Hit::Header { id, .. } | Hit::BoxBody { id } | Hit::Edge { id, .. } => Some(*id),
                    _ => None,
                };
                let mut extra = match bid.and_then(|id| self.box_by_id(id)) {
                    Some(b) => self.box_menu(
                        b,
                        match hit {
                            Hit::Header { tab: Some(t), .. } => Some(*t),
                            _ => None,
                        },
                    ),
                    None => vec![],
                };
                // Deskboxes' own things on the empty desktop, in one submenu: making a box or a
                // folder box, the widget gallery, pages, privacy and Settings (round 35: a box's
                // things are in Box settings, sorting and layouts in Settings).
                if bid.is_none() {
                    let mut sub = vec![];
                    sub.push(json!({ "id": "dbx.newbox", "text": t(self.lang, S::NewBox), "glyph": "\u{E710}" }));
                    let kf: Vec<Value> = items::known_folders()
                        .into_iter()
                        .map(|(n, p)| {
                            let s = match n {
                                "documents" => S::KfDocuments,
                                "downloads" => S::KfDownloads,
                                "pictures" => S::KfPictures,
                                "music" => S::KfMusic,
                                _ => S::KfVideos,
                            };
                            json!({ "id": format!("dbx.fbknown:{}", p.display()), "text": t(self.lang, s), "glyph": "\u{E8B7}" })
                        })
                        .collect();
                    // Any folder: Windows' folder picker.
                    let mut kf = kf;
                    if !kf.is_empty() {
                        kf.push(json!({ "separator": true }));
                    }
                    kf.push(json!({ "id": "dbx.fbchoose", "text": t(self.lang, S::FolderBoxChoose), "glyph": "\u{ED25}" }));
                    sub.push(json!({ "id": "dbx.newfolderbox", "text": t(self.lang, S::NewFolderBox), "glyph": "\u{E8B7}", "children": kf }));
                    sub.push(json!({ "id": "dbx.widgets", "text": t(self.lang, S::WidgetsDots), "glyph": "\u{ECA5}" }));
                    // Desktop pages: go to one, make, rename or delete one.
                    if self.pages_on() {
                        sub.push(json!({ "id": "dbx.pagesmenu", "text": t(self.lang, S::PagesMenu), "glyph": crate::pages::PAGES_GLYPH, "children": self.pages_menu_entries() }));
                    }
                    sub.push(json!({ "separator": true }));
                    if self.settings.privacy.in_menu {
                        sub.push(json!({ "id": "dbx.privacy", "text": t(self.lang, S::PrivacyMode), "glyph": "\u{ED1A}", "checkable": true, "checked": self.settings.privacy.on }));
                    }
                    sub.push(json!({ "id": "dbx.settings", "text": t(self.lang, S::Settings), "glyph": Self::SETTINGS_GLYPH }));
                    sub.push(json!({ "separator": true }));
                    sub.push(json!({ "id": "dbx.turnoff", "text": t(self.lang, S::Disable), "glyph": "\u{E7E8}" }));
                    extra.push(json!({ "id": "dbx.menu", "text": t(self.lang, S::BoxesSubmenu), "placement": "beforeNew", "children": sub, "icon": format!("{},0", std::env::current_exe().unwrap_or_default().display()) }));
                }
                let _ = (at, new_rect);
                // View and Sort by, as Explorer's desktop has them (Windows' own text, "@dll,-id").
                // A box: its own view (as a File Explorer window's), then all boxes'. The desktop:
                // its icon size, as Explorer's desktop has it, then all boxes'.
                let view = match bid.and_then(|id| self.box_by_id(id)) {
                    Some(b) => {
                        self.view_entries("dbx.view:", crate::views::preset_of(b))
                    }
                    None => {
                        let mut v = self.icon_size_entries();
                        let show = v.pop().unwrap_or_default();
                        v.extend([json!({ "separator": true }), show]);
                        v
                    }
                };
                // (A folder box's menu is its folder's, without our View: its view is in Box
                // settings, as every box's.)
                let sort = vec![
                    json!({ "id": "sort.name", "text": "@propsys.dll,-38671" }),
                    json!({ "id": "sort.size", "text": "@propsys.dll,-38657" }),
                    json!({ "id": "sort.type", "text": "@propsys.dll,-38413" }),
                    json!({ "id": "sort.modified", "text": "@propsys.dll,-38407" }),
                ];
                // In a folder box: its folder's menu (New, Paste go there).
                if let Some(f) = bid.and_then(|id| self.box_by_id(id)).filter(|b| b.is_folder()).map(|b| b.folder_now().to_string()) {
                    return json!({ "kind": "background", "folder": f, "desktop": false, "shift": key_down(VK_SHIFT), "undo": self.hist.can_undo(), "redo": self.hist.can_redo(), "undo_text": self.undo_text(true), "redo_text": self.undo_text(false), "extra": extra, "own": { "view": view, "arrange": sort } });
                }
                json!({ "kind": "background", "folder": self.folder_arg(), "desktop": true, "shift": key_down(VK_SHIFT), "undo": self.hist.can_undo(), "redo": self.hist.can_redo(), "undo_text": self.undo_text(true), "redo_text": self.undo_text(false), "extra": extra, "own": { "view": view, "arrange": sort } })
            }
        }
    }

    /// The desktop's icon sizes and Show desktop icons, as Explorer's desktop View has them
    /// (Windows' own text, "@dll,-id").
    fn icon_size_entries(&self) -> Vec<Value> {
        let size = self.icon_dip.round() as u32;
        vec![
            json!({ "id": "iconsize.large", "text": "@ExplorerFrame.dll,-41729", "radio": true, "checked": size >= 40 }),
            json!({ "id": "iconsize.medium", "text": "@ExplorerFrame.dll,-41730", "radio": true, "checked": (24..40).contains(&size) }),
            json!({ "id": "iconsize.smallicon", "text": "@ExplorerFrame.dll,-41731", "radio": true, "checked": size < 24 }),
            json!({ "id": "showdesktop", "text": t(self.lang, S::ShowDesktopIcons), "checkable": true, "checked": self.settings.show_icons }),
        ]
    }

    /// The icon types sorted into a box's open tab by rules (Box settings' checks).
    fn box_cats(&self, b: &BoxModel) -> Vec<&'static str> {
        let Some(tab) = b.tabs.get(b.active_tab).map(|t| t.id) else { return vec![] };
        deskboxes_core::rules::CATEGORIES
            .iter()
            .map(|(c, _)| *c)
            .filter(|c| self.layout.rules.iter().any(|r| r.enabled && r.kind == "type" && r.op == *c && r.target == tab))
            .collect()
    }

    /// Explorer's views as menu entries (`prefix` + preset id), `cur` checked.
    fn view_entries(&self, prefix: &str, cur: &str) -> Vec<Value> {
        let l = self.lang;
        let e = |id: &str, s: S| json!({ "id": format!("{prefix}{id}"), "text": t(l, s), "radio": true, "checked": cur == id });
        vec![
            e("xl", S::ViewXl),
            e("large", S::ViewLarge),
            e("medium", S::ViewMedium),
            e("small", S::ViewSmall),
            json!({ "separator": true }),
            e("list", S::ViewList),
            e("details", S::ViewDetails),
            e("tiles", S::ViewTiles),
            e("covers", S::ViewCovers),
            json!({ "separator": true }),
            e("desktop", S::ViewAsDesktop),
        ]
    }

    /// What the settings window shows that the layout can change (not the slider positions it
    /// sets itself, see `apply_setting`).
    /// Changes made in Settings have paused: it is sent everything as it is now (not while a
    /// slider is being dragged).
    fn settings_sync(&mut self) {
        unsafe {
            // (A slider still held: looked at again soon; `dispatch` killed this timer.)
            if GetAsyncKeyState(VK_LBUTTON.0 as i32) as u16 & 0x8000 != 0 {
                SetTimer(Some(self.msg_hwnd), T_SETTINGS_SYNC, 200, None);
                return;
            }
        }
        self.send_settings(false, None);
    }

    /// What Settings' Home shows of the desktop that `settings_sig` leaves out: where the boxes
    /// are and their colors (its map), the boxes and icons on each page, the screen and its
    /// wallpaper. These change with every box moved and every scan, so a change is sent once
    /// things settle (`settings_view_check`), not at once.
    fn settings_view_sig(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        for b in &self.layout.boxes {
            let c = self.box_look(b);
            (b.id, [b.rect.x, b.rect.y, b.rect.w, b.rect.h].map(|v| v.round() as i32), self.box_is_light(b), [c.r, c.g, c.b, c.a].map(|v| (v * 255.0).round() as u8)).hash(&mut h);
        }
        self.pages_json()["list"].to_string().hash(&mut h);
        self.wall_used.hash(&mut h);
        (self.size_dip.0.round() as i32, self.size_dip.1.round() as i32, self.layout.page).hash(&mut h);
        h.finish()
    }

    /// An open Settings hears of a change to what Home shows (`settings_view_sig`) a moment from
    /// now, with the button up (`settings_sync`): a box dragged or a scan's icons, once.
    fn settings_view_check(&mut self) {
        if self.settings_open_request.is_none() || self.host.is_none() || self.settings_view_sig() == self.settings_view_sent {
            return;
        }
        unsafe {
            SetTimer(Some(self.msg_hwnd), T_SETTINGS_SYNC, 400, None);
        }
    }

    /// A box's look as its settings show it, and whether some of it is its own.
    fn box_look_json(&self, b: &BoxModel) -> serde_json::Value {
        let l = self.look_of(b);
        json!({
            "titleBar": l.title_bar, "band": l.band, "align": l.align, "titleSize": l.title_size, "compact": l.compact, "titleFont": l.title_font, "titleWeight": l.title_weight,
            "radius": l.radius, "outline": l.outline, "outlineW": l.outline_w, "titleButtons": l.title_buttons, "buttonsAlways": l.buttons_always,
            "titlesHover": l.titles_on_hover, "scrollHover": l.scroll_on_hover, "tabStyle": self.tab_style_of(b), "tabFill": self.tab_fill_of(b), "own": !b.look.is_none(),
        })
    }

    /// Desktop › Search and Appearance › Search bar share these settings and preview colors.
    fn search_json(&self) -> serde_json::Value {
        let s = &self.settings.search;
        let lk = self.pill_look(self.light);
        let hexc = |c: deskboxes_render::Color| format!("#{:02X}{:02X}{:02X}", (c.r * 255.0).round() as u8, (c.g * 255.0).round() as u8, (c.b * 255.0).round() as u8);
        // The accents of its own preset (none for Windows', the window's and the menus').
        let (accent, accents) = match s.look("scheme") {
            "" | "window" | "menus" => (s.look("schemeAccent").to_string(), json!([])),
            id => {
                let mut l = deskboxes_core::menulook::MenuLook::default();
                l.set_palette(id);
                l.accent = s.look("schemeAccent").to_string();
                (l.accent_in(l.palette_for(!self.light)).to_string(), l.accents_json(!self.light))
            }
        };
        let num = |k: &str, d: f32, lo: f32, hi: f32| (s.look_num(k, d, lo, hi) as f64 * 100.0).round() / 100.0;
        let usual = |s: deskboxes_core::model::Surface| (s.usual_clear() as f64 * 100.0).round() / 100.0;
        json!({
            "field": s.field, "typeToSearch": s.type_to_search, "results": s.results, "hideToggle": s.hide_toggle, "hide": s.hide,
            "position": s.position, "collapsed": s.collapsed, "moved": s.at.is_some() || s.width > 0.0 || s.collapsed,
            "width": self.pill_rest_w().round(), "widthMax": self.pill_max_w_now().round(), "widthDef": self.pill_usual_w(),
            "look": {
                "style": s.look("style"), "accent": hexc(lk.accent),
                "scheme": s.look("scheme"), "schemeAccent": accent, "accents": accents,
                "background": hexc(lk.bg), "foreground": hexc(lk.fg), "height": self.pill_h(),
                "outlineAlpha": lk.outline.map_or(0.0, |(c, _)| c.a),
                "schemeOk": s.look("scheme").is_empty() || self.pill_scheme_ok(),
                "opacity": (lk.opacity as f64 * 100.0).round() / 100.0, "opacityDef": (self.pill_opacity_default() as f64 * 100.0).round() / 100.0,
                "rest": num("rest", 1.0, 0.2, 1.0), "radius": lk.radius, "radiusDef": if self.pill_classic() || self.pill_glass() { 20 } else { 4 }, "usualLine": lk.usual_line,
                "material": s.surface().name(), "clear": num("clear", s.surface().usual_clear(), 0.0, 1.0), "clearDef": usual(s.surface()), "clearSet": s.look("clear").parse::<f32>().is_ok_and(f32::is_finite), "blur": lk.blur, "shadow": s.look("shadow") != "off",
                "outline": s.look("outline"), "outlineColor": s.look("outlineColor"), "outlineW": num("outlineW", 1.0, 0.5, 4.0),
                "outlineRgb": lk.outline.map(|(c, _)| hexc(c)).unwrap_or_default(),
                "size": if s.look("size").is_empty() { "m" } else { s.look("size") },
                "hint": s.look("hint") == "on",
            },
        })
    }

    /// Settings › General › Appearance: the window's look, and the colors of its color preset
    /// (none: Windows').
    fn window_json(&self) -> serde_json::Value {
        let w = &self.settings.window;
        let dark = w.dark(!reg::apps_use_light_theme());
        let look = w.palette_look(&self.settings.menu);
        json!({
            "theme": w.theme, "backdrop": w.backdrop, "accent": w.accent,
            "palette": w.palette, "paletteAccent": look.as_ref().map(|l| l.accent_in(l.palette_for(dark)).to_string()).unwrap_or_default(),
            "darkFlavor": if w.dark_flavor.is_empty() { "mocha" } else { w.dark_flavor.as_str() },
            "accents": if w.palette == "menus" { json!([]) } else { look.as_ref().map(|l| l.accents_json(dark)).unwrap_or(json!([])) },
            "colors": look.as_ref().and_then(|l| l.window_colors(dark)),
            "own": w.colors,
            "named": look.as_ref().map(|l| l.named_json(dark)).unwrap_or(json!([])),
            "outline": w.outline, "outlineColor": w.outline_color,
            "outlineRgb": w.outline_rgb(look.as_ref().and_then(|l| l.window_roles(dark)).as_ref()),
        })
    }

    pub(crate) fn settings_sig(&self) -> String {
        let boxes: Vec<_> = self
            .layout
            .boxes
            .iter()
            .map(|b| (b.id, b.title(), &b.style, b.az, &b.tint, b.blending(), (b.stays_visible(), b.keep_open()), &b.folder, b.active_tab, b.tabs.iter().map(|t| (t.id, &t.title, &t.color, &t.box_color, &t.settings, t.accent_only)).collect::<Vec<_>>(), (b.locks(), crate::views::preset_of(b), b.folder_now(), self.box_cats(b))))
            .collect();
        let sorting = (&self.layout.rules, self.layout.keep_sorted, self.layout.new_items_to);
        let look = (&self.settings.look.title_bar, &self.settings.look.align, self.settings.lock_all, &self.settings.privacy, &self.settings.extras, &self.settings.az, &self.settings.search, &self.settings.icons, (&self.settings.select, &self.settings.band, &self.settings.menu), &self.settings.hide, &self.settings.saved, &self.settings.above, self.above_hotkey_ok, &self.settings.update, (&self.settings.telemetry, crate::update::status()));
        serde_json::to_string(&(boxes, (&self.settings.default_style, self.settings.setup_offered, self.settings.welcomed, self.style_clip.is_some()), &self.settings.language, sorting, &self.settings.tabs, &self.settings.rollup, look, self.pages_sig(), self.widgets_sig())).unwrap_or_default()
    }

    fn autostart_on() -> bool {
        autostart::is_on()
    }

    /// Settings › Look › Selection, for the settings window.
    fn select_json(&self) -> Value {
        use deskboxes_core::select::{SelectSettings, SELECT_PRESETS};
        // (Rounded: 0.12 as f32 reads 0.11999999731 in JSON.)
        let n = |v: f32| (v as f64 * 1000.0).round() / 1000.0;
        let one = |s: &SelectSettings| {
            json!({
                "shape": s.shape, "color": s.color, "hoverColor": s.hover_color, "radius": n(s.radius), "hover": n(s.hover), "strength": n(s.strength),
                "outline": s.outline, "outlineW": n(s.outline_w), "anim": s.anim, "drop": s.drop, "brighten": s.brighten,
            })
        };
        let mut v = one(&self.settings.select);
        v["preset"] = json!(self.settings.select.preset().unwrap_or(""));
        let b = &self.settings.band;
        v["bandColor"] = json!(b.color);
        v["bandStrength"] = json!(n(b.strength));
        v["bandRadius"] = json!(n(b.radius));
        v["bandLine"] = json!(b.line);
        v["presets"] = SELECT_PRESETS
            .iter()
            .map(|p| {
                let mut o = one(&p.into());
                o["id"] = json!(p.id);
                o
            })
            .collect();
        v
    }

    /// Send the settings window its data; `open` shows it, otherwise an open one is refreshed.
    pub fn send_settings(&mut self, open: bool, focus_box: Option<u32>) {
        if open {
            self.settings_asked = Some((Instant::now(), focus_box, self.settings_page.clone()));
        }
        let Some(h) = self.host.clone() else {
            if open {
                log::info!("settings: no shell host just now; opened with the next one");
                if self.host_child.is_none() && !self.args.no_host {
                    self.start_host();
                }
            }
            return;
        };
        if !open && self.settings_open_request.is_none() { return; }
        // (Sent once the changes from the window pause: `settings_sync`.)
        if !open && self.settings_hold { return; }
        // What is sent is noted before it is built: the updater changes its status on its own
        // thread, and a change made meanwhile (a download going from 100% to "ready") must still
        // count as not sent, or Settings kept showing 100% until it was opened again.
        let sig = self.settings_sig();
        let view = self.settings_view_sig();
        let upd = crate::update::status();
        let style = |st: &BoxStyle| json!({ "color": st.color.map(|c| format!("#{:02X}{:02X}{:02X}", c.r, c.g, c.b)).unwrap_or_default(), "title": st.title_color.map(|c| format!("#{:02X}{:02X}{:02X}", c.r, c.g, c.b)).unwrap_or_default(), "opacity": st.opacity, "blur": st.blur, "material": st.surface().name(),
            "clear": st.clear.unwrap_or(st.surface().usual_clear()), "clearDef": st.surface().usual_clear(), "clearSet": st.clear.is_some() });
        // The fixed texts go with an open, a new language or a new host only: a refresh (one per
        // change made in the window) leaves them out and the host keeps the ones it has.
        let with_static = open || self.settings_static_sent != Some(self.lang);
        let strings: serde_json::Map<String, Value> = if with_static { settings_strings(self.lang).into_iter().map(|(k, v)| (k.to_string(), json!(v))).collect() } else { Default::default() };
        let colors: Vec<Value> = if !with_static {
            vec![]
        } else {
            BOX_COLORS
                .iter()
                .enumerate()
                .map(|(i, (_, _, (r, g, b)))| json!({ "name": color_name(self.lang, i), "rgb": format!("#{r:02X}{g:02X}{b:02X}") }))
                .collect()
        };
        // (`rect`, `folder`, `fill`, `light`, `active`, `tabs`: Home's map of the desktop.)
        let hex = |c: deskboxes_render::Color| format!("#{:02X}{:02X}{:02X}{:02X}", (c.a * 255.0).round() as u8, (c.r * 255.0).round() as u8, (c.g * 255.0).round() as u8, (c.b * 255.0).round() as u8);
        let of_box = |b: &BoxModel| {
                let visible = BoxStyle { color: Self::box_color(b), ..b.style.clone() };
                let blend = b.blending();
                let members: Vec<Value> = b.tabs.iter().enumerate().map(|(i, tab)| {
                    let settings = b.settings_for(i);
                    let custom = settings.style != self.settings.default_style || tab.background_override().is_some()
                        || !settings.tint.is_empty() || !settings.look.is_none() || !blend.is_empty() || tab.color.is_some();
                    json!({ "id": tab.id, "title": tab.title, "folderPath": b.tab_now(i), "customStyle": custom,
                        "color": tab.color.map(|c| format!("#{:02X}{:02X}{:02X}", c.r, c.g, c.b)).unwrap_or_default() })
                }).collect();
                json!({ "id": b.id, "title": b.title(), "style": style(&visible), "look": self.box_look_json(b), "az": b.az, "tint": b.tint, "blend": blend, "blendStrength": b.blend_strength().unwrap_or(self.settings.icons.blend_strength), "stayVisible": b.stays_visible(),
                        // (At an edge where boxes roll up by themselves: whether this one is kept open.)
                        "atEdge": self.auto_edge(b), "keepOpen": b.keep_open(),
                        "rect": [b.rect.x.round(), b.rect.y.round(), b.rect.w.round(), b.rect.h.round()], "folder": b.is_folder(),
                        "fill": hex(self.box_look(b)), "light": self.box_is_light(b), "active": b.active_tab,
                        "tabs": members,
                        // (Box settings: what its menus showed.)
                        "locks": b.locks(),
                        "view": crate::views::preset_of(b), "folderPath": b.folder_now(), "inSub": b.is_folder() && b.tab_in_sub(b.active_tab),
                        "cats": self.box_cats(b), "tabId": b.tabs.get(b.active_tab).map(|t| t.id).unwrap_or(0), "newHere": b.tabs.get(b.active_tab).map(|t| self.layout.new_items_to == Some(t.id)).unwrap_or(false) })
        };
        let boxes: Vec<Value> = self
            .layout
            .boxes
            .iter()
            .map(|b| {
                let mut v = of_box(b);
                // Its other tabs, each as if it was the open one: every box in a group has settings, and a
                // window for them, of its own.
                v["others"] = (0..b.tabs.len()).filter(|i| *i != b.active_tab).map(|i| {
                    let mut other = b.clone();
                    other.active_tab = i;
                    of_box(&other)
                }).collect();
                v
            })
            .collect();
        let every = || self.layout.boxes.iter().chain(self.layout.parked.values().flat_map(|c| &c.boxes));
        let colored = |tint: &str| !matches!(tint, "" | "off");
        let tint_used = colored(&self.settings.icons.tint) || every().any(|b| (0..b.tabs.len()).any(|i| colored(&b.settings_for(i).tint)));
        let blend_used = self.settings.icons.blend || every().any(|b| b.blending() == "on");
        // The screen this page is on (its size in DIPs, as the boxes' rects are) and its wallpaper.
        let desk = {
            let (w, h) = self
                .layout
                .pages
                .iter()
                .find(|p| p.id == self.layout.page)
                .and_then(|p| self.layout.screens.get(&p.screen))
                .map(|s| (s.w, s.h))
                .filter(|s| s.0 > 0.0 && s.1 > 0.0)
                .unwrap_or(self.size_dip);
            // The picture the desktop shows (that monitor's, as IDesktopWallpaper gives it). The
            // registry's one was out of date or gone on some PCs (a slideshow's, Spotlight's): Home's
            // map then had no wallpaper (round 20).
            let (path, pos, color) = match &self.wall_used {
                (p, pos, c) if !p.is_empty() && std::path::Path::new(p).exists() => (p.clone(), *pos, *c),
                _ => deskboxes_shell::wallpaper::from_registry(),
            };
            json!({ "w": w.round(), "h": h.round(), "wallpaper": path, "pos": pos,
                    "color": format!("#{:02X}{:02X}{:02X}", color & 0xFF, (color >> 8) & 0xFF, (color >> 16) & 0xFF) })
        };
        // Tabs rules can send icons to: each tab by its title (a plain box: the box title), on
        // every desktop page (another page's: its name after it).
        let cur_page = self.layout.page;
        let page_names: HashMap<u32, String> = deskboxes_core::pages::ids(&self.layout).into_iter().map(|p| (p, self.page_title(p))).collect();
        // (Not a folder box's: desktop icons never go into one.)
        let targets: Vec<Value> = deskboxes_core::pages::all_boxes(&self.layout)
            .filter(|(_, b)| !b.is_folder())
            .flat_map(|(p, b)| {
                let page = (p != cur_page).then(|| page_names.get(&p).cloned()).flatten();
                b.tabs.iter().map(move |t| {
                    let mut name = t.title.clone();
                    if let Some(pn) = &page {
                        name = format!("{name}   — {pn}");
                    }
                    json!({ "id": t.id, "name": name })
                })
            })
            .collect();
        let categories: Vec<Value> = if !with_static {
            vec![]
        } else {
            deskboxes_core::rules::CATEGORIES.iter().map(|(id, _)| json!({ "id": id, "name": category_name(self.lang, id) })).collect()
        };
        let known: Vec<Value> = if !with_static {
            vec![]
        } else {
            items::known_folders()
                .iter()
                .map(|(n, p)| {
                    json!({ "id": n, "path": p.display().to_string(), "name": t(self.lang, match *n {
                        "documents" => S::KfDocuments,
                        "downloads" => S::KfDownloads,
                        "pictures" => S::KfPictures,
                        "music" => S::KfMusic,
                        _ => S::KfVideos,
                    }) })
                })
                .collect()
        };
        let rules: Vec<Value> = self
            .layout
            .rules
            .iter()
            .map(|r| json!({ "id": r.id, "enabled": r.enabled, "kind": r.kind, "op": r.op, "value": r.value, "target": r.target }))
            .collect();
        let df = deskboxes_core::model::Settings::default();
        let mut body = json!({
            "open": open,
            "focusBox": focus_box,
            "focusTab": if open { self.settings_tab.take() } else { None },
            "page": if open { self.settings_page.take() } else { None },
            "targets": targets,
            "categories": categories,
            "sorting": { "keep": self.layout.keep_sorted, "newTo": self.layout.new_items_to.unwrap_or(0), "rules": rules },
            "strings": strings,
            "colors": colors,
            "styleClip": self.style_clip.is_some(),
            "app": { "autostart": Self::autostart_on(), "language": self.settings.language, "version": crate::update::version_text(), "beta": crate::update::beta(), "lockAll": self.settings.lock_all, "welcomed": self.settings.welcomed, "setupOffered": self.settings.setup_offered, "privacy": self.settings.privacy.on, "privacyMenu": self.settings.privacy.in_menu, "privacyFade": self.settings.privacy.fade, "privacyNames": self.settings.privacy.names, "privacyTitles": self.settings.privacy.titles, "privacyPlace": self.settings.privacy.place, "privacyWidgets": self.settings.privacy.widgets, "explorerMenus": self.settings.explorer_menus, "nilesoftInstalled": nilesoft::installed(), "iconCacheStep": self.icons_rebuilding },
            "rollup": { "edges": self.settings.rollup.edges, "reveal": self.settings.rollup.reveal, "doubleClick": self.settings.rollup.double_click },
            "tabs": { "style": self.settings.tabs.style, "fill": self.settings.tabs.fills(&self.settings.tabs.style), "hoverSwitch": self.settings.tabs.hover_switch, "combine": self.settings.tabs.combine },
            "az": { "letterBar": self.settings.az.letter_bar, "letterTags": self.settings.az.letter_tags },
            "icons": { "tint": self.settings.icons.tint, "tintStrength": self.settings.icons.tint_strength, "blend": self.settings.icons.blend, "blendStrength": self.settings.icons.blend_strength, "desktop": self.settings.icons.desktop, "blendBoxes": self.settings.icons.blend_boxes, "fullHover": self.settings.icons.full_on_hover, "fullActive": self.settings.icons.full_when_active,
                // (On any page: what the strengths are for.)
                "tintUsed": tint_used, "blendUsed": blend_used },
            "select": self.select_json(),
            "menu": self.settings.menu.settings_json(!reg::apps_use_light_theme()),
            "window": self.window_json(),
            "search": self.search_json(),
            "hide": {
                "doubleClick": self.settings.hide.double_click, "icons": self.settings.hide.icons, "boxes": self.settings.hide.boxes,
                "widgets": self.settings.hide.widgets, "sidebar": self.settings.hide.sidebar, "search": self.settings.hide.search
            },
            "telemetry": { "on": self.settings.telemetry.on, "payload": crate::telemetry::shown_payload(&self.settings.telemetry, t(self.lang, S::TelemetryNoId), crate::telemetry::sends_crashes(self.settings.update.beta).then_some(self.paths.update.as_path())), "beta": self.settings.update.beta },
            "update": {
                "auto": self.settings.update.auto,
                "beta": self.settings.update.beta,
                "status": &upd,
                "version": crate::update::version_text(),
            },
            "above": { "hotkey": self.settings.above.hotkey, "corner": self.settings.above.corner, "dim": self.settings.above.dim, "sidebar": self.settings.above.sidebar, "hotkeyOk": self.above_hotkey_ok },
            "pages": self.pages_json(),
            "folderBoxes": {
                "known": known,
                "list": self.layout.boxes.iter().filter(|b| b.is_folder()).map(|b| json!({ "id": b.id, "title": b.title(), "path": b.folder })).collect::<Vec<_>>(),
            },
            "saved": {
                "exportPersonal": self.settings.saved.export_personal,
                "list": self.saved_layouts().iter().map(|s| json!({ "id": s.id, "when": s.when, "boxes": s.boxes, "name": s.name, "rects": s.rects })).collect::<Vec<_>>(),
                "backups": self.backup_layouts().iter().map(|s| json!({ "id": s.id, "when": s.when, "boxes": s.boxes, "rects": s.rects })).collect::<Vec<_>>(),
            },
            "extras": { "smoothScroll": self.settings.extras.smooth_scroll, "snap": self.settings.extras.snap, "dragCount": self.settings.extras.drag_count, "peek": self.settings.extras.peek, "ctrlWheel": self.settings.extras.ctrl_wheel_size, "rightClick": self.settings.extras.right_click },
            "look": {
                "titleBar": self.settings.look.title_bar,
                "band": self.settings.look.band,
                "align": self.settings.look.align,
                "titleSize": self.settings.look.title_size,
                "compact": self.settings.look.compact,
                "radius": self.settings.look.radius,
                "titlesHover": self.settings.look.titles_on_hover,
                "titleFont": self.settings.look.title_font,
                "titleWeight": self.settings.look.title_weight,
                "outline": self.settings.look.outline,
                "outlineW": self.settings.look.outline_w,
                "titleButtons": self.settings.look.title_buttons,
                "buttonsAlways": self.settings.look.buttons_always,
                "scrollHover": self.settings.look.scroll_on_hover,
                "preset": self.settings.look.preset(&self.settings.default_style).unwrap_or(""),
                "original": self.settings.uses_original_palette(),
                "light": self.light,
                "tabAccent": self.settings.default_style.tab_accent.map(|c| format!("#{:02X}{:02X}{:02X}", c.r, c.g, c.b)).unwrap_or_default(),
                "presets": deskboxes_core::model::LOOK_PRESETS.iter().map(|p| json!({
                    "id": p.id, "titleBar": p.title_bar, "band": p.band, "radius": p.radius,
                    "outline": p.outline, "outlineW": p.outline_w, "opacity": p.opacity, "blur": p.blur,
                    "color": p.color.map(|(r, g, b)| format!("#{r:02X}{g:02X}{b:02X}")).unwrap_or_default(),
                })).collect::<Vec<_>>(),
            },
            "deskStyle": self.desk_style_json(),
            "default": style(&self.settings.default_style),
            // What the sliders' "Reset to default" goes to.
            "defaults": {
                "style": style(&df.default_style),
                "look": { "band": df.look.band, "titleSize": df.look.title_size, "radius": df.look.radius, "outlineW": df.look.outline_w },
                "icons": { "tintStrength": df.icons.tint_strength, "blendStrength": df.icons.blend_strength },
                "menu": {
                    "radius": df.menu.radius, "itemRadius": df.menu.item_radius, "borderW": df.menu.border, "itemHeight": df.menu.item_height,
                    "padding": df.menu.padding, "fontSize": df.menu.font_size, "opacity": df.menu.opacity,
                },
                "select": {
                    "radius": df.select.radius, "hover": df.select.hover, "strength": df.select.strength, "outlineW": df.select.outline_w,
                    "bandStrength": df.band.strength, "bandRadius": df.band.radius,
                },
            },
            "boxes": boxes,
            "desk": desk,
        });
        body["widgets"] = self.widgets_json();
        if !with_static {
            // (Left out: the host keeps what it has. See ShowSettings in shellhost/Settings.cpp.)
            if let Some(o) = body.as_object_mut() {
                o.remove("strings");
                o.remove("colors");
                o.remove("categories");
                if let Some(f) = o.get_mut("folderBoxes").and_then(|f| f.as_object_mut()) {
                    f.remove("known");
                }
            }
        }
        if open {
            if let Some(c) = &self.host_child {
                unsafe {
                    let _ = AllowSetForegroundWindow(c.id());
                }
            }
        }
        match h.send("settings", body) {
            Ok(id) if open => self.settings_open_request = Some(id),
            Ok(_) => {}
            Err(e) => {
                self.settings_static_sent = None;
                log::warn!("settings: {e}");
                return;
            }
        }
        if with_static {
            self.settings_static_sent = Some(self.lang);
        }
        self.settings_sent = sig;
        self.settings_view_sent = view;
        self.update_sent = serde_json::to_string(&upd).unwrap_or_default();
    }

    /// A change made in the settings window, applied live.
    /// Write settings.json a moment from now: a slider in the settings window sends a value
    /// per step, and writing each one made dragging it slow on slower PCs.
    pub fn flush_settings(&mut self) {
        if std::mem::take(&mut self.settings_dirty) {
            self.save_settings_now();
        }
    }

    /// Write settings.json now, or in a few seconds if it can't be (held by another program).
    pub fn save_settings_now(&mut self) {
        if let Err(e) = self.write_settings() {
            log::warn!("settings not saved: {e}; trying again in 5 s");
            self.settings_dirty = true;
            unsafe {
                SetTimer(Some(self.msg_hwnd), T_SAVE_SETTINGS, 5000, None);
            }
        }
    }

    /// Write settings.json now.
    pub fn write_settings(&mut self) -> std::io::Result<()> {
        persist::save_settings(&self.paths.settings, &self.settings)?;
        self.settings_written();
        Ok(())
    }

    pub(crate) fn settings_written(&mut self) {
        if std::mem::take(&mut self.setup_answer) {
            reg::delete_value(nilesoft::SETUP_VALUE.0, nilesoft::SETUP_VALUE.1);
            crate::telemetry::forget_setup_answer();
        }
    }

    pub fn save_settings_soon(&mut self) {
        self.settings_dirty = true;
        unsafe {
            SetTimer(Some(self.msg_hwnd), T_SAVE_SETTINGS, 400, None);
        }
    }

    pub fn box_defaults_changed(&mut self, old: BoxStyle) {
        self.save_settings_soon();
        if self.settings.widget_match_boxes {
            self.widget_redraw();
        }
        let new = self.settings.default_style.clone();
        if old != new {
            // A continuous slider must not clone the layout into undo history on each tick.
            if self.settings_hold {
                layout::replace_default_style(&mut self.layout, &old, &new);
                self.layout_gen = self.layout_gen.wrapping_add(1);
                self.preview_cache = None;
                self.save_soon();
                if old != new {
                    if self.multi_screen() {
                        self.for_each_screen(|a| a.ensure_backdrops());
                    } else {
                        self.ensure_backdrops();
                    }
                }
            } else {
                self.change_layout(|l, _| layout::replace_default_style(l, &old, &new));
            }
        }
        self.invalidate();
        self.send_settings(false, None);
    }

    pub(crate) fn apply_setting(&mut self, v: &Value) {
        let (scope, key, val) = (v["scope"].as_str().unwrap_or(""), v["key"].as_str().unwrap_or(""), &v["value"]);
        let id = v["box"].as_f64().unwrap_or(0.0) as u32;
        if scope == "pick" {
            return self.on_picked_color(v);
        }
        if scope == "dialog" {
            return self.on_dialog(v);
        }
        if scope == "pages" {
            log::info!("setting pages.{key} = {val}");
            return self.apply_pages_setting(key, val);
        }
        if scope == "widgetSecret" || (scope == "widget" && key == "githubToken") {
            return self.apply_widget_secret(key, id, val);
        }
        if scope == "widget" {
            log::info!("setting widget.{key} {id} = {val}");
            return self.apply_widget_setting(key, id, val);
        }
        if scope == "calendar" {
            log::info!("setting calendar.{key}");
            return self.apply_calendar_setting(key, val);
        }
        // (Logged without what was written: a key is the user's.)
        if scope == "sources" {
            return self.apply_sources_setting(key, val);
        }
        // It is for the box whose window sent it, never for its neighbor in the group.
        let target = v["tabId"].as_f64().map(|n| n as u32);
        let mut tab_index = 0;
        if matches!(scope, "box" | "cmd") && id != 0 {
            let Some(b) = self.box_by_id(id) else { return };
            tab_index = match target {
                Some(tab) => {
                    let Some(i) = b.tabs.iter().position(|t| t.id == tab) else { return };
                    i
                }
                None => b.active_tab,
            };
        }
        // A command from a window face (Box settings, the gallery, setup): what the same entry of
        // a menu did, for the box given (as if its title was right-clicked).
        if scope == "cmd" {
            log::info!("command from the window: {key} box={id}");
            let ctx = self.box_by_id(id).map(|b| MenuCtx {
                at: Pt { x: b.rect.x + 24.0, y: b.rect.y + 12.0 },
                hit: Hit::Header { id, tab: Some(tab_index), add: false },
                new_rect: None,
            });
            if id != 0 && ctx.is_none() {
                return;
            }
            // (Clicks faster than the window's refresh: a tab removed only while another stays, and
            // nothing that changes tabs under Lock everything, as the menus did.)
            let tabs = self.box_by_id(id).map_or(0, |b| b.tabs.len());
            if key == "dbx.removetab" && tabs < 2 {
                return;
            }
            if self.settings.lock_all && matches!(key, "dbx.removetab" | "dbx.addtab" | "dbx.detachtab") {
                log::info!("command from the window: {key} refused, everything is locked");
                return;
            }
            let key = key.to_string();
            // (Commands are for the open tab. For another it is that one only while the command runs: the
            // box goes on showing what it showed.)
            let shown = self.box_by_id(id).and_then(|b| b.tabs.get(b.active_tab)).map(|t| t.id).filter(|_| !matches!(key.as_str(), "dbx.addtab" | "dbx.boxsettings"));
            if let Some(b) = self.layout.boxes.iter_mut().find(|b| b.id == id).filter(|_| shown.is_some()) {
                b.active_tab = tab_index;
            }
            self.on_command(&key, ctx);
            if let (Some(tab), Some(b)) = (shown, self.layout.boxes.iter_mut().find(|b| b.id == id)) {
                if let Some(i) = b.tabs.iter().position(|t| t.id == tab) {
                    b.active_tab = i;
                }
            }
            // (A change the window shows: sent to it at once, not when the next change pauses.)
            self.send_settings(false, None);
            return;
        }
        log::info!("setting {scope}.{key} box={id} = {val}");
        let set_style = |st: &mut BoxStyle| match key {
            "color" => {
                let h = val.as_str().unwrap_or("").trim_start_matches('#');
                st.color = u32::from_str_radix(h, 16).ok().filter(|_| h.len() == 6).map(|x| Rgba {
                    r: (x >> 16) as u8,
                    g: (x >> 8) as u8,
                    b: x as u8,
                    a: 255,
                });
                // (A color picked here is not a theme's: the titles go back to the theme's own.)
                st.title_color = None;
                st.tab_accent = None;
            }
            "opacity" => st.set_glass(val.as_f64().unwrap_or(0.6).clamp(0.0, 1.0) as f32, st.blur),
            "material" => {
                if let Some(s) = val.as_str().and_then(deskboxes_core::model::Surface::named) {
                    st.set_surface(s);
                }
            }
            "clear" => st.clear = st.surface().chosen_clear(val.as_f64()),
            "blur" => {
                st.set_glass(st.opacity, val.as_f64().unwrap_or(60.0).clamp(0.0, 200.0) as f32);
                // (A solid box, as Paper's and Night's, shows no blur: blur asked for makes it glass.)
                if st.blur > 0.0 && st.material == deskboxes_core::model::Material::Plain {
                    st.material = deskboxes_core::model::Material::Mica;
                }
            }
            _ => {}
        };
        match (scope, key) {
            ("app", "autostart") => {
                if val.as_bool().unwrap_or(false) {
                    let exe = std::env::current_exe().unwrap_or_default();
                    log::info!("autostart on: {:?}", autostart::enable(&exe));
                } else {
                    autostart::disable();
                    log::info!("autostart off");
                }
            }
            ("app", "language") => {
                self.settings.language = val.as_str().unwrap_or("").to_string();
                self.lang = Lang::pick(&self.settings.language, unsafe { windows::Win32::Globalization::GetUserDefaultUILanguage() });
                self.save_settings_soon();
                self.send_settings(false, None);
                // (Everything on the desktop has words in it, and nothing else asks for a frame:
                // the widgets kept the old language until the pointer came to one.)
                self.widget_changed();
            }
            ("app", "disable") => self.ask_turn_off(),
            ("app", "undo") => self.settings_undo_now(),
            ("app", "explorerMenus") => {
                self.set_nilesoft(val.as_bool().unwrap_or(false));
                self.settings_sent = self.settings_sig();
            }
            ("app", "privacyMenu") => {
                self.settings.privacy.in_menu = val.as_bool().unwrap_or(true);
                self.save_settings_soon();
                self.settings_sent = self.settings_sig();
            }
            ("app", "privacy") => {
                self.set_privacy(val.as_bool().unwrap_or(false));
                self.settings_sent = self.settings_sig();
            }
            ("app", k) if k.starts_with("privacy") => {
                let on = val.as_bool().unwrap_or(true);
                let p = &mut self.settings.privacy;
                match k {
                    "privacyFade" => p.fade = on,
                    "privacyNames" => p.names = on,
                    "privacyTitles" => p.titles = on,
                    "privacyPlace" => p.place = on,
                    _ => match k.strip_prefix("privacyHide.").filter(|kind| deskboxes_core::model::PRIVATE_KINDS.contains(kind)) {
                        Some(kind) => {
                            p.widgets.retain(|x| x != kind);
                            if on {
                                p.widgets.push(kind.to_string());
                            }
                        }
                        None => return,
                    },
                }
                if k == "privacyNames" && on && self.settings.privacy.on {
                    self.end_rename(true);
                    self.close_search();
                }
                if self.settings.privacy.on {
                    self.clip_privacy_changed();
                    self.widget_edit_close(true);
                    self.hide_tip();
                    self.draw_all_again();
                }
                self.save_settings_soon();
                self.settings_sent = self.settings_sig();
            }
            ("setup", "apply") => {
                // Commit the form once. Apply the default first so any new boxes inherit it.
                let Some(how @ ("organize" | "empty" | "keep")) = val["layout"].as_str() else { return };
                if let Some(p) = LOOK_PRESETS.iter().find(|p| Some(p.id) == val["preset"].as_str()) {
                    let old = self.settings.default_style.clone();
                    self.settings.apply_box_preset(p);
                    set_look_metrics(&self.settings);
                    self.box_defaults_changed(old);
                }
                match how {
                    "organize" => {
                        self.enter_screen(0);
                        if self.apply_template() > 0 {
                            self.hist.label_last("sorting");
                            self.offer_undo("sorting");
                        }
                    }
                    "empty" => {
                        self.enter_screen(0);
                        self.setup_empty_box();
                    }
                    _ => {}
                }
                if let Some(widgets) = val["widgets"].as_array() {
                    for kind in ["clock", "calendar", "notes", "todo"] {
                        if widgets.iter().any(|v| v.as_str() == Some(kind)) {
                            self.add_widget(kind, None);
                        }
                    }
                }
                self.settings.welcomed = true;
                self.settings.setup_offered = true;
                self.save_settings_soon();
                self.send_settings(false, None);
            }
            ("app", "setupOffered") => {
                self.settings.setup_offered = true;
                self.save_settings_soon();
                self.send_settings(false, None);
            }
            ("app", "rebuildIcons") => self.rebuild_icon_cache(),
            ("app", "lockAll") => {
                self.settings.lock_all = val.as_bool().unwrap_or(false);
                if self.settings.lock_all {
                    self.cancel_pill_drag();
                }
                self.save_settings_soon();
                self.settings_sent = self.settings_sig();
                self.invalidate();
            }
            ("extras", k) => {
                let on = val.as_bool().unwrap_or(true);
                let ex = &mut self.settings.extras;
                match k {
                    "smoothScroll" => ex.smooth_scroll = on,
                    "snap" => ex.snap = on,
                    "dragCount" => ex.drag_count = on,
                    "rightClick" => {
                        let Ok(mode) = serde_json::from_value(val.clone()) else { return };
                        ex.right_click = mode;
                    }
                    "ctrlWheel" => ex.ctrl_wheel_size = on,
                    "peek" => ex.peek = on,
                    _ => {}
                }
                self.save_settings_soon();
                self.settings_sent = self.settings_sig();
                self.invalidate();
            }
            ("az", k) => {
                let on = val.as_bool().unwrap_or(true);
                match k {
                    "letterBar" => self.settings.az.letter_bar = on,
                    _ => self.settings.az.letter_tags = on,
                }
                crate::az::set_bar(self.settings.az.letter_bar);
                self.save_settings_soon();
                self.settings_sent = self.settings_sig();
                self.invalidate();
            }
            ("search", k) => {
                if matches!(k, "position" | "collapsed" | "reset" | "width" | "look.size") {
                    if self.pill_locked() {
                        return;
                    }
                    self.cancel_pill_drag();
                    self.search.open_width = None;
                }
                let on = val.as_bool().unwrap_or(true);
                match k {
                    "field" => self.settings.search.field = on,
                    "results" => self.settings.search.results = on,
                    "hideToggle" => {
                        self.settings.search.hide_toggle = on;
                        self.sync_search_hide();
                    }
                    "hide" => self.set_search_hide(on),
                    "position" => {
                        self.settings.search.position = if val.as_str() == Some("top") { "top".into() } else { "bottom".into() };
                        self.settings.search.at = None;
                    }
                    "collapsed" => self.settings.search.collapsed = on,
                    "reset" => {
                        let was = self.settings.search.clone();
                        self.reset_pill();
                        self.offer_settings_undo(SettingsUndo::Search(Box::new(was)));
                    }
                    // Its width at rest (0: the usual).
                    "width" => {
                        self.settings.search.width = val.as_f64().unwrap_or(0.0).max(0.0) as f32;
                        self.settings.search.collapsed = false;
                    }
                    // (Glass brings its material and shape, and gives them back.)
                    "look.style" if (val.as_str() == Some("glass")) != self.pill_glass() => {
                        self.set_desk_style("search", val);
                        if !self.pill_glass() {
                            self.settings.search.set_look("style", val);
                            self.save_settings_soon();
                            self.send_settings(false, None);
                        }
                        return;
                    }
                    k if k.starts_with("look.") => {
                        self.settings.search.set_look(&k[5..], val);
                        self.ensure_backdrops();
                        self.invalidate();
                    }
                    _ => self.settings.search.type_to_search = on,
                }
                self.sync_panel();
                self.search.gen = self.search.gen.wrapping_add(1);
                self.save_settings_soon();
                // (Put back: Settings hears it, and its button goes.)
                if k != "reset" {
                    self.settings_sent = self.settings_sig();
                }
                self.invalidate();
            }
            ("icons", k) => {
                let ic = &mut self.settings.icons;
                match k {
                    "tint" => ic.tint = val.as_str().unwrap_or("").to_string(),
                    "tintStrength" => ic.tint_strength = val.as_f64().unwrap_or(1.0).clamp(0.0, 1.0) as f32,
                    "blend" => ic.blend = val.as_bool().unwrap_or(false),
                    "blendStrength" => ic.blend_strength = val.as_f64().unwrap_or(0.8).clamp(0.0, 1.0) as f32,
                    "desktop" => ic.desktop = val.as_bool().unwrap_or(false),
                    "blendBoxes" => ic.blend_boxes = val.as_bool().unwrap_or(true),
                    "fullHover" => ic.full_on_hover = val.as_bool().unwrap_or(true),
                    "fullActive" => ic.full_when_active = val.as_bool().unwrap_or(false),
                    _ => {}
                }
                if k == "blend" {
                    if self.multi_screen() {
                        self.for_each_screen(|a| a.ensure_backdrops());
                    } else {
                        self.ensure_backdrops();
                    }
                }
                self.save_settings_soon();
                self.settings_sent = self.settings_sig();
                self.invalidate();
            }
            ("select", k) => {
                let text = || val.as_str().unwrap_or("").to_string();
                let part = |d: f64| val.as_f64().unwrap_or(d).clamp(0.0, 1.0) as f32;
                let st = &mut self.settings.select;
                let unseen = st.hover <= 0.0;
                match k {
                    "preset" => {
                        if let Some(p) = deskboxes_core::select::SELECT_PRESETS.iter().find(|p| Some(p.id) == val.as_str()) {
                            *st = p.into();
                        }
                    }
                    "shape" => st.shape = text(),
                    "color" => st.color = text(),
                    "hoverColor" => st.hover_color = text(),
                    "radius" => st.radius = val.as_f64().unwrap_or(8.0).clamp(0.0, 20.0) as f32,
                    "hover" => st.hover = part(0.12),
                    "strength" => st.strength = part(0.25),
                    "outline" => st.outline = text(),
                    "outlineW" => st.outline_w = val.as_f64().unwrap_or(1.0).clamp(0.5, 4.0) as f32,
                    "anim" => st.anim = text(),
                    "drop" => st.drop = val.as_bool().unwrap_or(true),
                    "brighten" => st.brighten = val.as_bool().unwrap_or(true),
                    "bandColor" => self.settings.band.color = text(),
                    "bandStrength" => self.settings.band.strength = part(0.3),
                    "bandRadius" => self.settings.band.radius = val.as_f64().unwrap_or(2.0).clamp(0.0, 20.0) as f32,
                    "bandLine" => self.settings.band.line = val.as_bool().unwrap_or(true),
                    _ => {}
                }
                self.save_settings_soon();
                self.settings_sent = self.settings_sig();
                // (The color of icons pointed at is grayed out while nothing of it shows.)
                if k == "preset" || k == "outline" || unseen != (self.settings.select.hover <= 0.0) {
                    self.send_settings(false, None);
                }
                self.invalidate();
            }
            ("window", k) => {
                if self.settings.window.apply(k, &val) {
                    self.save_settings_soon();
                    self.send_settings(false, None);
                }
            }
            ("menu", "design") if val.as_str() == Some("liquid") => self.set_desk_style("menus", &json!("glass")),
            ("menu", k) => {
                let before = (k == "reset").then(|| self.settings.menu.clone());
                if self.settings.menu.apply(k, &val) {
                    if let Some(m) = before {
                        self.offer_settings_undo(SettingsUndo::Menu(Box::new(m)));
                    }
                    self.save_settings_soon();
                    self.settings_sent = self.settings_sig();
                    // (A slider's steps are not echoed: the page shows them already. A preset or a
                    // color changes what the others come to, which the page has from here.)
                    if !matches!(k, "radius" | "itemRadius" | "borderW" | "itemHeight" | "padding" | "fontSize" | "opacity" | "clear") {
                        self.send_settings(false, None);
                    }
                }
            }
            // The open tab's color ("": as its box).
            ("box", "tabColor") => {
                let hex = val.as_str().unwrap_or("").trim_start_matches('#');
                let color = u32::from_str_radix(hex, 16).ok().filter(|_| hex.len() == 6).map(|x| Rgba { r: (x >> 16) as u8, g: (x >> 8) as u8, b: x as u8, a: 255 });
                self.change_layout(|l, _| {
                    if let Some(t) = l.boxes.iter_mut().find(|b| b.id == id).and_then(|b| b.tabs.get_mut(tab_index)) {
                        t.set_accent(color);
                    }
                });
            }
            ("box", "tint") | ("box", "blend") => {
                let v = val.as_str().unwrap_or("").to_string();
                let tint = key == "tint";
                self.change_layout(|l, _| {
                    if let Some(b) = l.boxes.iter_mut().find(|b| b.id == id) {
                        if tint {
                            b.settings_for_mut(tab_index).tint = v;
                        } else {
                            b.set_blending(&v);
                        }
                    }
                });
            }
            // (Null: as all boxes again.)
            ("box", "blendStrength") => {
                let v = val.as_f64().map(|v| v as f32);
                self.change_layout(|l, _| {
                    if let Some(b) = l.boxes.iter_mut().find(|b| b.id == id) {
                        b.set_blend_strength(v);
                    }
                });
            }
            ("transfer", k) => unsafe {
                let _ = PostMessageW(Some(self.msg_hwnd), crate::events::WM_APP_TRANSFER, WPARAM((k == "import") as usize), LPARAM(0));
            },
            ("saved", k) => {
                let sid = v["box"].as_f64().unwrap_or(0.0) as u64;
                match k {
                    "now" => self.save_layout_now(),
                    "restore" => self.restore_layout(sid),
                    "delete" => self.delete_saved_layout(sid),
                    "rename" => self.rename_saved_layout(sid, val.as_str().unwrap_or("")),
                    "exportPersonal" => {
                        self.settings.saved.export_personal = val.as_bool().unwrap_or(true);
                        self.save_settings_soon();
                        self.settings_sent = self.settings_sig();
                    }
                    _ => {}
                }
            }
            ("folderbox", "choose") => {
                let at = Pt { x: self.work.x + 60.0, y: self.work.y + 60.0 };
                self.ask_folder(None, at);
            }
            ("folderbox", "change") => {
                let id = v["box"].as_f64().unwrap_or(0.0) as u32;
                let at = self.box_by_id(id).map(|b| Pt { x: b.rect.x, y: b.rect.y }).unwrap_or(Pt { x: self.work.x + 60.0, y: self.work.y + 60.0 });
                if self.box_by_id(id).is_some_and(|b| b.is_folder()) {
                    self.ask_folder(Some(id), at);
                }
            }
            ("folderbox", "new") => {
                let p = val.as_str().unwrap_or("").to_string();
                let at = Pt { x: self.work.x + 60.0, y: self.work.y + 60.0 };
                self.new_folder_box(&p, at);
                self.send_settings(false, None);
            }
            ("telemetry", "on") => self.set_telemetry(val.as_bool().unwrap_or(false)),
            ("update", k) => match k {
                "auto" => {
                    self.settings.update.auto = val.as_bool().unwrap_or(true);
                    crate::update::set_auto(self.settings.update.auto);
                    self.save_settings_soon();
                    self.settings_sent = self.settings_sig();
                }
                "beta" => {
                    let was = self.settings.update.beta;
                    self.settings.update.beta = val.as_bool().unwrap_or(false);
                    // (Counting starts afresh: crashes from before betas were on are not sent,
                    // with the ping on already or not.)
                    if self.settings.update.beta && !was {
                        deskboxes_shell::telemetry::forget_crashes(&self.paths.update, None);
                    }
                    log::info!("beta versions: {}", if self.settings.update.beta { "on" } else { "off" });
                    crate::update::set_beta(self.settings.update.beta);
                    self.telemetry_for_beta();
                    self.save_settings_soon();
                    // (The ping's switch and what it sends changed with it: shown.)
                    self.send_settings(false, None);
                }
                "now" => crate::update::check_now(),
                "install" => {
                    // Checked and started off this thread (`Ev::Installing` says how it went).
                    let relaunch = self.args.desktop_dir.is_none() && !self.args.window;
                    crate::update::install_pending_soon(self.paths.update.clone(), relaunch);
                }
                _ => {}
            },
            ("above", k) => {
                match k {
                    "hotkey" => self.settings.above.hotkey = val.as_str().unwrap_or("").to_string(),
                    "corner" => self.settings.above.corner = val.as_str().unwrap_or("").to_string(),
                    "sidebar" => self.settings.above.sidebar = val.as_bool().unwrap_or(true),
                    "now" => {
                        self.set_above(true);
                        return;
                    }
                    _ => self.settings.above.dim = val.as_bool().unwrap_or(true),
                }
                self.register_above_hotkey();
                self.above_poll();
                self.save_settings_soon();
                self.send_settings(false, None);
                self.invalidate();
            }
            ("hide", key) => {
                let Some(on) = val.as_bool() else { return };
                let h = &mut self.settings.hide;
                match key {
                    "doubleClick" => h.double_click = on,
                    "icons" => h.icons = on,
                    "boxes" => h.boxes = on,
                    "widgets" => h.widgets = on,
                    "sidebar" => h.sidebar = on,
                    "search" => h.search = on,
                    _ => return,
                }
                if !h.enabled() {
                    self.set_tucked(false);
                } else if self.tucked.0 {
                    self.sel.clear();
                    self.end_rename(true);
                    self.widgets_after_motion(0.0);
                }
                self.save_settings_soon();
                self.send_settings(false, None);
                self.invalidate();
            }
            ("box", "keepOpen") => {
                let on = val.as_bool().unwrap_or(false);
                self.change_layout(|l, _| {
                    if let Some(b) = l.boxes.iter_mut().find(|b| b.id == id) {
                        b.set_keep_open(tab_index, on);
                    }
                });
            }
            ("box", "stayVisible") => {
                let on = val.as_bool().unwrap_or(false);
                self.change_layout(|l, _| {
                    if let Some(b) = l.boxes.iter_mut().find(|b| b.id == id) {
                        b.set_stay_visible(tab_index, on);
                    }
                });
            }
            ("box", "az") => {
                let on = val.as_bool().unwrap_or(false);
                self.scroll.remove(&id);
                self.change_layout(|l, _| {
                    if let Some(b) = l.boxes.iter_mut().find(|b| b.id == id) {
                        b.settings_for_mut(tab_index).az = on;
                    }
                });
            }
            ("tabs", k) => {
                match k {
                    "hoverSwitch" => self.settings.tabs.hover_switch = val.as_bool().unwrap_or(false),
                    "combine" => self.settings.tabs.combine = val.as_bool().unwrap_or(true),
                    "fill" if self.settings.tabs.style == "glass" => self.settings.tabs.fill_glass = val.as_bool().unwrap_or(true),
                    "fill" => self.settings.tabs.fill = val.as_bool().unwrap_or(false),
                    _ => self.settings.tabs.style = val.as_str().filter(|s| ["underline", "glass"].contains(s)).unwrap_or("windows").to_string(),
                }
                self.save_settings_soon();
                self.invalidate();
            }
            ("style", k) => self.set_desk_style(k, val),
            ("look", "preset" | "reset") => {
                let old = self.settings.default_style.clone();
                if key == "reset" {
                    self.offer_settings_undo(SettingsUndo::Looks(Box::new(self.settings.clone())));
                    self.settings.look = LookSettings::default();
                    self.settings.default_style = BoxStyle::default();
                    (self.settings.tabs.style, self.settings.tabs.fill, self.settings.tabs.fill_glass) = (TabSettings::default().style, false, true);
                    self.apply_look();
                } else {
                    let Some(p) = LOOK_PRESETS.iter().find(|p| Some(p.id) == val.as_str()) else { return };
                    self.settings.apply_box_preset(p);
                    set_look_metrics(&self.settings);
                }
                self.box_defaults_changed(old);
            }
            ("look", k) => {
                let lk = &mut self.settings.look;
                match k {
                    "titleBar" => lk.title_bar = serde_json::from_value(val.clone()).unwrap_or(TitleBarStyle::Page),
                    "align" => lk.align = val.as_str().unwrap_or("center").to_string(),
                    "band" => lk.band = val.as_f64().unwrap_or(0.22).clamp(0.0, 1.0) as f32,
                    "compact" => lk.compact = val.as_bool().unwrap_or(false),
                    "titleSize" => lk.title_size = val.as_f64().unwrap_or(12.0).clamp(9.0, 24.0) as f32,
                    "radius" => lk.radius = (val.as_f64().unwrap_or(8.0) as f32).clamp(0.0, deskboxes_core::model::BOX_RADIUS_MAX),
                    "titlesHover" => lk.titles_on_hover = val.as_bool().unwrap_or(false),
                    "scrollHover" => lk.scroll_on_hover = val.as_bool().unwrap_or(false),
                    "titleFont" => lk.title_font = val.as_str().unwrap_or("").to_string(),
                    "titleWeight" => lk.title_weight = val.as_str().unwrap_or("semibold").to_string(),
                    "outline" => lk.outline = val.as_str().unwrap_or("").to_string(),
                    "outlineW" => lk.outline_w = val.as_f64().unwrap_or(1.0).clamp(0.5, 4.0) as f32,
                    "titleButtons" => lk.title_buttons = val.as_bool().unwrap_or(false),
                    "buttonsAlways" => lk.buttons_always = val.as_bool().unwrap_or(true),
                    _ => {}
                }
                self.save_settings_soon();
                // Only fonts and sizes need new text formats (a slider sends many values).
                if matches!(k, "titleSize" | "compact" | "titleFont" | "titleWeight") {
                    self.apply_look();
                } else {
                    set_look_metrics(&self.settings);
                    self.invalidate();
                }
                if k == "radius" && self.settings.widget_match_boxes {
                    self.widget_redraw();
                }
                self.settings_sent = self.settings_sig();
            }
            ("rollup", k) => {
                match k {
                    "edges" => self.settings.rollup.edges = val.as_bool().unwrap_or(true),
                    "doubleClick" => self.settings.rollup.double_click = val.as_bool().unwrap_or(true),
                    _ => self.settings.rollup.reveal = val.as_str().unwrap_or("hover").to_string(),
                }
                self.save_settings_soon();
                if k == "edges" {
                    // Icons in a docked box's roll-down area make way once it stays open (and
                    // come back when it rolls up again).
                    if self.multi_screen() {
                        self.for_each_screen(|a| a.change_layout(|_, _| {}));
                    } else {
                        self.change_layout(|_, _| {});
                    }
                }
                self.invalidate();
            }
            ("default", "theme") => {
                let old = self.settings.default_style.clone();
                if val.as_str() == Some("original") {
                    self.settings.use_original_palette();
                } else {
                    let hex = |k: &str| {
                        let h = val.get(k)?.as_str()?.trim_start_matches('#');
                        u32::from_str_radix(h, 16).ok().filter(|_| h.len() == 6).map(|x| Rgba { r: (x >> 16) as u8, g: (x >> 8) as u8, b: x as u8, a: 255 })
                    };
                    let Some(color) = hex("color") else { return };
                    self.settings.default_style.color = Some(color);
                    self.settings.default_style.title_color = hex("title");
                    self.settings.default_style.tab_accent = hex("accent");
                }
                self.box_defaults_changed(old);
            }
            ("default", "applyAll") => {
                let st = self.settings.default_style.clone();
                // Every page's boxes (one undo step).
                let was = self.layout.clone();
                self.change_layout(|l, _| {
                    for b in l.boxes.iter_mut().chain(l.parked.values_mut().flat_map(|c| std::sync::Arc::make_mut(c).boxes.iter_mut())) {
                        b.apply_style_to_all(&st);
                    }
                });
                // (Every box's own colors at one click: the way back shows at once, there and here.)
                if self.layout != was {
                    self.hist.label_last("looks");
                    self.offer_undo("looks");
                    self.offer_settings_undo(SettingsUndo::AllLooks);
                }
                self.send_settings(false, None);
            }
            ("default", _) => {
                let old = self.settings.default_style.clone();
                set_style(&mut self.settings.default_style);
                self.box_defaults_changed(old);
            }
            ("box", "title") => {
                let text = val.as_str().unwrap_or("").trim().to_string();
                if !text.is_empty() {
                    self.change_layout(|l, _| {
                        layout::rename_tab(l, id, tab_index, &text);
                    });
                }
            }
            ("sorting", "keep") => {
                let on = val.as_bool().unwrap_or(false);
                self.change_layout(|l, _| l.keep_sorted = on);
            }
            ("sorting", "newTo") => {
                let t = val.as_f64().unwrap_or(0.0) as u32;
                self.change_layout(|l, _| l.new_items_to = (t != 0).then_some(t));
            }
            ("sorting", "now") => self.sort_now(),
            ("rules", "add") => {
                // A new rule for the tab asked for (Box settings), else for the first tab not yet
                // used by a rule (or the first tab). Its type: one no rule sorts yet.
                let used: Vec<u32> = self.layout.rules.iter().map(|r| r.target).collect();
                let tabs: Vec<u32> = self.layout.boxes.iter().filter(|b| !b.is_folder()).flat_map(|b| b.tabs.iter().map(|t| t.id)).collect();
                let asked = val.as_f64().map(|v| v as u32).filter(|t| tabs.contains(t));
                let target = asked.or(tabs.iter().copied().find(|t| !used.contains(t))).or(tabs.first().copied()).unwrap_or(0);
                let taken = |c: &str| self.layout.rules.iter().any(|r| r.kind == "type" && r.op == c);
                let cat = deskboxes_core::rules::CATEGORIES.iter().map(|(c, _)| *c).find(|c| !taken(c)).unwrap_or("documents");
                self.change_layout(|l, _| {
                    deskboxes_core::rules::new_rule(l, "type", cat, target);
                });
            }
            ("rules", "delete") => {
                let before = self.layout.rules.len();
                self.change_layout(|l, _| l.rules.retain(|r| r.id != id));
                if self.layout.rules.len() < before {
                    self.hist.label_last("rule");
                    self.offer_undo("rule");
                    self.offer_settings_undo(SettingsUndo::Rule);
                }
            }
            ("rules", "up") | ("rules", "down") => {
                let up = key == "up";
                self.change_layout(|l, _| {
                    if let Some(i) = l.rules.iter().position(|r| r.id == id) {
                        let j = if up { i.checked_sub(1) } else { Some(i + 1).filter(|j| *j < l.rules.len()) };
                        if let Some(j) = j {
                            l.rules.swap(i, j);
                        }
                    }
                });
            }
            ("rules", "kind") => {
                let k = val.as_str().unwrap_or("type").to_string();
                self.change_layout(|l, _| {
                    if let Some(r) = l.rules.iter_mut().find(|r| r.id == id) {
                        deskboxes_core::rules::set_kind(r, &k);
                    }
                    deskboxes_core::rules::order_rule(l, id);
                });
            }
            ("rules", field) => {
                // Edits of a rule's fields: the window already shows them (no rebuild while typing).
                let field = field.to_string();
                self.change_layout(|l, _| {
                    if let Some(r) = l.rules.iter_mut().find(|r| r.id == id) {
                        match field.as_str() {
                            "enabled" => r.enabled = val.as_bool().unwrap_or(true),
                            "op" => r.op = val.as_str().unwrap_or("").to_string(),
                            "value" => r.value = val.as_str().unwrap_or("").to_string(),
                            "target" => r.target = val.as_f64().unwrap_or(0.0) as u32,
                            _ => {}
                        }
                    }
                    // Another type: a narrower one (games) moves ahead of a broader one (programs)
                    // that would take its icons first.
                    if field == "op" {
                        deskboxes_core::rules::order_rule(l, id);
                    }
                });
            }
            ("box", "remove") => self.change_layout(|l, g| {
                layout::delete_box(l, id, g);
            }),
            ("box", k) if k.starts_with("look.") => {
                let (all, tabs) = (self.settings.look.clone(), self.settings.tabs.clone());
                let put = |l: &mut MonitorLayout| {
                    if let Some(b) = l.boxes.iter_mut().find(|b| b.id == id) {
                        b.settings_for_mut(tab_index).look.set(&k[5..], val, &all, &tabs);
                    }
                };
                self.labels_title_changed();
                if matches!(k, "look.radius" | "look.outlineW" | "look.band" | "look.titleSize") {
                    // A slider: the window already shows this value (no refresh mid-drag).
                    put(&mut self.layout);
                    self.settings_sent = self.settings_sig();
                    self.layout_changed();
                } else {
                    self.change_layout(|l, _| put(l));
                }
            }
            ("box", _) => {
                if let Some(b) = self.layout.boxes.iter_mut().find(|b| b.id == id) {
                    let st = &mut b.settings_for_mut(tab_index).style;
                    set_style(st);
                    if key == "color" {
                        let color = st.color;
                        b.set_background(tab_index, color);
                    }
                }
                // The window already shows this value (it sent it): no refresh mid-drag.
                self.settings_sent = self.settings_sig();
                self.layout_changed();
            }
            _ => {}
        }
    }

    /// Our entries in item menus (they depend only on the items, so a prefetched menu for the
    /// same items stays valid).
    fn item_extra(&self, items: &[String]) -> Value {
        let mut v = vec![json!({ "separator": true, "placement": "beforeProperties" })];
        // (One pass over the items, not one per selected path: 870 selected x 1,000 items before.)
        let folder_items = {
            let sel: std::collections::HashSet<&str> = items.iter().map(|s| s.as_str()).collect();
            self.items.values().any(|i| i.source == Source::Folder && sel.contains(i.parsing_name.as_str()))
        };
        if !folder_items {
            v.push(json!({ "id": "dbx.boxfromsel", "text": t(self.lang, S::BoxFromSelection), "glyph": "\u{E8A9}", "placement": "beforeProperties" }));
            if self.pages_on() && self.icons_movable(&self.selected_in_order(), None) {
                v.push(self.move_to_page_entry("dbx.pageitems:", Some("beforeProperties")));
            }
        }
        if let [one] = items {
            // A folder in a folder box: open it in a new tab of that box (as Explorer's).
            let in_fb = self.items.values().find(|i| i.parsing_name == *one).and_then(|i| self.folder_to_open(&i.key)).is_some_and(|(id, _)| !self.locks_of(id).tabs);
            if in_fb && self.can_show_folder(one) {
                v.push(json!({ "id": "dbx.opennewtab", "text": t(self.lang, S::OpenNewTab), "glyph": "\u{E8A7}", "placement": "top" }));
            }
            if self.can_show_folder(one) {
                v.push(json!({ "id": "dbx.asfolderbox", "text": t(self.lang, S::FolderBoxShow), "glyph": "\u{E8B7}", "placement": "beforeProperties" }));
            }
        }
        json!(v)
    }

    /// A box's own entries in its menu: the few done often (rename, a tab, lock in place, remove),
    /// flat at the top, then Box settings for the rest (round 35: no submenus of settings). A
    /// folder box shown in a subfolder has Up, as File Explorer's Back.
    fn box_menu(&self, b: &BoxModel, at_tab: Option<usize>) -> Vec<Value> {
        let l = self.lang;
        let locks = self.locks(b);
        let mut top = vec![];
        let mut push = |v: Value| top.push(v);
        if b.is_folder() && b.tab_in_sub(b.active_tab) {
            push(json!({ "id": "dbx.folderup", "text": t(l, S::FolderUp), "glyph": "\u{E72B}", "placement": "top" }));
        }
        let tab_click = at_tab.is_some() && b.tabs.len() > 1;
        push(json!({ "id": "dbx.renamebox", "text": t(l, S::RenameBox), "glyph": "\u{E8AC}", "placement": "top" }));
        if !locks.tabs {
            if tab_click {
                push(json!({ "id": "dbx.detachtab", "text": t(l, S::SplitTab), "glyph": "\u{E8A7}", "placement": "top" }));
            } else {
                push(json!({ "id": "dbx.addtab", "text": t(l, S::AddTab), "glyph": "\u{E710}", "placement": "top" }));
            }
        }
        if b.is_folder() {
            push(json!({ "id": "dbx.folderexplore", "text": t(l, S::FolderOpenExplorer), "glyph": "\u{EC50}", "placement": "top" }));
        }
        push(json!({ "id": "dbx.lock:place", "text": t(l, S::LockInPlace), "glyph": "\u{E72E}", "checkable": true, "checked": locks.position && locks.size, "enabled": !self.settings.lock_all, "placement": "top" }));
        if self.settings.hide.double_click && self.settings.hide.boxes {
            push(json!({ "id": "dbx.stayvisible", "text": t(l, S::StayVisible), "checkable": true, "checked": b.stays_visible(), "placement": "top" }));
        }
        if let Some(v) = remove_entry(l, b, at_tab, locks.tabs, self.hides_titles()) {
            push(v);
        }
        push(json!({ "id": "dbx.boxsettings", "text": t(l, S::BoxSettingsDots), "glyph": Self::SETTINGS_GLYPH, "placement": "top" }));
        push(json!({ "separator": true, "placement": "top" }));
        top
    }

    /// After the selection changed: build its menu ahead in the host, so a menu opened from the
    /// keyboard only has to draw (a right-click prefetches at button-down instead).
    pub fn selection_changed_check(&mut self) {
        if self.host.is_none() || self.sel.set.is_empty() {
            return;
        }
        if self.prefetched_sel.0 != self.sel.set || self.prefetched_sel.1 != self.sel.focus {
            self.prefetched_sel = (self.sel.set.clone(), self.sel.focus.clone());
            // (A band drawn with the right button opens its menu when let go: built as it grows,
            // the newest selection only; the host skips a build a newer one came after.)
            let wait = if matches!(self.drag, Drag::RightRubber { .. }) { 30 } else { 80 };
            unsafe {
                SetTimer(Some(self.msg_hwnd), T_PREFETCH, wait, None);
            }
        }
    }

    /// A new host: the menu of a file of the desktop's most common type (shortcuts, mostly) built
    /// ahead, so the classic handlers for files (their DLLs, a first QueryContextMenu: 340 ms the
    /// first time, 75 ms after) are loaded before the first right-click on an icon. (The host
    /// builds the desktop background's menu ahead itself.)
    fn warm_item_menu(&mut self) {
        if self.host_prefetch.is_some() || self.explorer_menus_now() {
            return;
        }
        let ext = |p: &str| std::path::Path::new(p).extension().map(|e| e.to_string_lossy().to_lowercase());
        let files = || self.items.values().filter(|i| i.source != Source::Folder && !i.parsing_name.starts_with("::"));
        let mut count: HashMap<String, usize> = HashMap::new();
        for i in files() {
            if let Some(e) = ext(&i.parsing_name) {
                *count.entry(e).or_default() += 1;
            }
        }
        let mut common: Vec<(String, usize)> = count.into_iter().collect();
        common.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        let file = common
            .iter()
            .take(3)
            .find_map(|(e, _)| files().find(|i| ext(&i.parsing_name).as_deref() == Some(e.as_str()) && std::path::Path::new(&i.parsing_name).is_file()))
            .map(|i| i.parsing_name.clone());
        let main_ext = file.as_deref().and_then(ext);
        // A folder's and a picture's handlers too (the first menu of each: +49 and +86 ms on the
        // dev PC, other types +4-10 ms): built and dropped by the host ("warm"), which keeps the
        // file's prefetch (sent first) for the first right-click.
        const PICTURES: [&str; 9] = ["jpg", "jpeg", "png", "gif", "bmp", "webp", "heic", "tif", "tiff"];
        let desk = |i: &&Item| i.source != Source::Folder && !i.parsing_name.starts_with("::");
        let folder = self.items.values().filter(desk).find(|i| i.is_folder()).map(|i| i.parsing_name.clone());
        let picture = if main_ext.as_deref().map(|e| PICTURES.contains(&e)).unwrap_or(false) {
            None
        } else {
            files().find(|i| ext(&i.parsing_name).map(|e| PICTURES.contains(&e.as_str())).unwrap_or(false)).map(|i| i.parsing_name.clone())
        };
        if let Some(p) = file {
            self.send_prefetch(vec![p], false);
        }
        if let Some(h) = &self.host {
            for p in folder.into_iter().chain(picture) {
                let items = vec![p];
                let _ = h.send("warm", json!({ "kind": "item", "items": items, "folder": self.folder_arg(), "shift": false }));
            }
        }
    }

    fn prefetch_selection(&mut self) {
        // (Also while a band drawn with the right button grows: its menu opens on release.)
        if self.menu.is_some() || self.sel.set.is_empty() || !matches!(self.drag, Drag::None | Drag::RightRubber { .. }) {
            return;
        }
        let items = self.selection_paths();
        self.send_prefetch(items, false);
    }

    /// The pointer came to the desktop from elsewhere, or left it. Other apps' entries may have
    /// changed meanwhile: the host lets go of menus built before, and builds the desktop's again
    /// while the pointer is here.
    fn pointer_here(&mut self, here: bool) {
        if self.explorer_menus_now() {
            return;
        }
        let Some(h) = &self.host else { return };
        let _ = h.send("pointer", json!({ "on": here }));
        if here {
            self.host_prefetch = None;
        }
    }

    /// The pointer rested on an item: build the menu a right-click on it would ask for now, so
    /// the click only has to draw it: an unselected item's own (the click selects only it), or,
    /// on a selected one, the selection's with it first (the click focuses it). Before, one of
    /// several selected other than the focused one was built only at the press. The same menu
    /// asked for again is not sent (`send_prefetch`).
    fn prefetch_hover(&mut self) {
        let (since, was) = self.hover_since;
        let at = cursor_pos();
        if (at.x - was.x).abs().max((at.y - was.y).abs()) > HOVER_STILL_PX && since.elapsed().as_millis() < u128::from(HOVER_PREFETCH_MS) {
            // (Still on its way: looked at again.)
            self.hover_since.1 = at;
            unsafe {
                SetTimer(Some(self.msg_hwnd), T_HOVER, HOVER_STILL_MS, None);
            }
            return;
        }
        if self.menu.is_some() || !matches!(self.drag, Drag::None) {
            return;
        }
        let Some(k) = self.hover.clone() else { return };
        let items: Vec<String> = if self.sel.is_selected(&k) {
            self.selected_in_order_from(Some(&k)).iter().filter_map(|k| self.items.get(k)).map(|i| i.parsing_name.clone()).collect()
        } else {
            self.items.get(&k).map(|i| vec![i.parsing_name.clone()]).unwrap_or_default()
        };
        self.send_prefetch(items, false);
    }

    fn prefetch(&mut self, hit: &Hit) {
        if let Hit::Item { .. } = hit {
            let items = self.selection_paths();
            self.send_prefetch(items, key_down(VK_SHIFT));
        }
    }

    /// Ask the host to build an item menu ahead, unless it already holds that exact one.
    fn send_prefetch(&mut self, items: Vec<String>, shift: bool) {
        let Some(h) = &self.host else { return };
        if self.explorer_menus_now() {
            // Explorer shows the menus (folder boxes' too); ours only if it cannot.
            return;
        }
        if items.is_empty() || self.host_prefetch.as_ref().map(|(i, s)| *i == items && *s == shift).unwrap_or(false) {
            return;
        }
        // (Deskboxes' own entries are not sent: the host adds the show's own when it shows.)
        let _ = h.send("prefetch", json!({ "kind": "item", "items": items, "folder": self.folder_arg(), "shift": shift }));
        self.host_prefetch = Some((items, shift));
    }

    pub(crate) fn show_menu(&mut self, hit: Hit, at: Pt, keyboard: bool, new_rect: Option<Rect>) {
        if self.nilesoft_menu(&hit, at, keyboard, new_rect) {
            return;
        }
        let Some(h) = self.host.clone() else {
            // Shown once a host is there (started now if none is starting).
            log::warn!("context menu asked for while no shell host is ready: shown when one is");
            // (The host failing again and again, paused: said at the pointer, not a menu that
            // never comes.)
            if self.host_backoff.is_some_and(|t| t > Instant::now()) {
                self.btn_tip = Some((t(self.lang, S::MenusPaused).to_string(), crate::tip::Spot { at, of: None }, crate::beat::now()));
                self.tip_changed();
            }
            self.menu_replay = Some((Instant::now(), MenuAsk { hit, at, keyboard, new_rect, screen: self.cur }));
            if self.host_child.is_none() && !self.args.no_host {
                self.start_host();
            }
            return;
        };
        // (Our own entries only: the page name's menu.)
        let mut req = match self.pages.menu_own.take().map(tidy_menu) {
            Some(v) => json!({ "kind": "own", "items": [], "folder": "", "extra": v }),
            None => self.menu_request(&hit, at, new_rect),
        };
        // After a show, let the host decide whether its previous prefetch is still usable.
        self.host_prefetch = None;
        let (x, y) = self.to_screen(at);
        if let Some(o) = req.as_object_mut() {
            // Settings › Look › Menus (nothing when it is Windows' own menu).
            if let Some(look) = self.menu_look(at) {
                o.insert("look".into(), look);
            }
            o.insert("x".into(), json!(x));
            o.insert("y".into(), json!(y));
            o.insert("owner".into(), json!(self.hwnd.0 as isize));
            o.insert("keyboard".into(), json!(keyboard));
        }
        // We received the click, so we may hand the foreground to the host's menu window.
        if let Some(c) = &self.host_child {
            unsafe {
                let _ = AllowSetForegroundWindow(c.id());
            }
        }
        let ask = MenuAsk { hit: hit.clone(), at, keyboard, new_rect, screen: self.cur };
        match h.send("show", req) {
            Ok(id) => {
                log::info!("menu {id} asked for");
                self.menu = Some((id, MenuCtx { at, hit, new_rect }));
                self.menu_last_ask = Some((id, ask.clone()));
                self.menu_wait = Some((id, ask));
                self.menu_wait_replay = self.replaying_menu;
                self.menu_stage = "sent to";
                unsafe {
                    SetTimer(Some(self.msg_hwnd), T_MENU_WAIT, MENU_GOT_MS, None);
                }
            }
            Err(e) => log::warn!("show menu: {e}"),
        }
    }

    /// Settings › Use Windows' classic menus: Explorer shows the menu (Nilesoft Shell draws only
    /// inside Explorer), with our entries in it. On a thread (a call into Explorer that returns
    /// when the menu closes): `WM_APP_EXPLORER_PICK` brings what was picked, `WM_APP_NILESOFT`
    /// whether it showed (ours instead if not: Explorer has no menu for that).
    fn nilesoft_menu(&mut self, hit: &Hit, at: Pt, keyboard: bool, new_rect: Option<Rect>) -> bool {
        if !self.explorer_menus_now() || self.nilesoft_fallback {
            return false;
        }
        let own = self.pages.menu_own.take().map(tidy_menu);
        if self.nilesoft_ask.is_some() {
            self.nilesoft_next = Some((MenuAsk { hit: hit.clone(), at, keyboard, new_rect, screen: self.cur }, own));
            return true;
        }
        let (folder, items, ours) = match &own {
            // A widget's, a page name's or a right-drag's menu: our entries alone.
            Some(v) => (None, vec![], nilesoft::Ours { top: menu_items(&json!(v)), ..Default::default() }),
            None => {
                let mut req = self.menu_request(hit, at, new_rect);
                // A folder box's menu is its folder's (as in File Explorer), the desktop's otherwise.
                let folder = menu_box(hit).and_then(|id| self.box_by_id(id)).filter(|b| b.is_folder()).map(|b| b.folder_now().to_string());
                if req["kind"] == "background" {
                    self.explorer_menu_places(&mut req, menu_box(hit).is_some(), folder.is_some());
                }
                let mut o = nilesoft::Ours { explorer: true, ..Default::default() };
                for e in req["extra"].as_array().into_iter().flatten() {
                    let to = match e["placement"].as_str().unwrap_or("") {
                        "top" => &mut o.top,
                        "beforeNew" => &mut o.before_new,
                        "beforeProperties" => &mut o.before_props,
                        _ => &mut o.end,
                    };
                    to.extend(menu_items(&json!([e])));
                }
                if req["kind"] == "background" {
                    let text = |can: &str, t: &str| req[can].as_bool().unwrap_or(false).then(|| req[t].as_str().unwrap_or("").to_string());
                    // Explorer's View (icon size, Show desktop icons: the desktop's, also on a box)
                    // and Sort by (the box's, on a box) do ours. A folder's menu has neither.
                    let (view, sort) = if folder.is_none() { (menu_items(&json!(self.icon_size_entries())), menu_items(&req["own"]["arrange"])) } else { (vec![], vec![]) };
                    o.own = nilesoft::own_entries(view, sort, text("undo", "undo_text").as_deref(), text("redo", "redo_text").as_deref());
                }
                let items: Vec<String> = req["items"].as_array().into_iter().flatten().filter_map(|v| v.as_str().map(String::from)).collect();
                (folder, items, o)
            }
        };
        let (x, y) = self.to_screen(at);
        let ask = MenuAsk { hit: hit.clone(), at, keyboard, new_rect, screen: self.cur };
        self.nilesoft_last = Some(ask.clone());
        self.nilesoft_ask = Some((ask, own));
        let to = self.msg_hwnd.0 as isize;
        let pick = Box::new(move |p: nilesoft::Pick| unsafe {
            let p = Box::into_raw(Box::new(p));
            if PostMessageW(Some(HWND(to as _)), crate::events::WM_APP_EXPLORER_PICK, WPARAM(0), LPARAM(p as isize)).is_err() {
                drop(Box::from_raw(p));
            }
        });
        std::thread::spawn(move || {
            let _com = deskboxes_shell::com_sta_guard();
            let shown = nilesoft::show_menu(folder.as_deref(), &items, ours, x, y, to, pick).unwrap_or_else(|e| {
                log::warn!("explorer menu: {e}");
                false
            });
            unsafe {
                let _ = PostMessageW(Some(HWND(to as _)), crate::events::WM_APP_NILESOFT, WPARAM(shown as usize), LPARAM(0));
            }
        });
        true
    }

    /// A background menu's entries moved for Explorer's menu, whose View and Sort by are the
    /// desktop's (`nilesoft_menu`): a box's own view (and a folder box's Sort by, which its
    /// folder's menu has not) go into Box settings; all boxes' view into the Deskboxes submenu.
    fn explorer_menu_places(&self, req: &mut Value, in_box: bool, folder_box: bool) {
        let view = req["own"]["view"].clone();
        let sort = req["own"]["arrange"].clone();
        let Some(extra) = req["extra"].as_array_mut() else { return };
        fn children<'a>(extra: &'a mut [Value], id: &str) -> Option<&'a mut Vec<Value>> {
            extra.iter_mut().find(|e| e["id"] == id).and_then(|e| e["children"].as_array_mut())
        }
        if in_box {
            extra.retain(|e| e["id"] != "dbx.viewmenu");
            let mut add = vec![json!({ "id": "dbx.viewmenu", "text": t(self.lang, S::ViewMenu), "glyph": "\u{E890}", "children": view })];
            if folder_box {
                add.push(json!({ "id": "dbx.sortbymenu", "text": nilesoft::sort_by_text(), "glyph": "\u{E8CB}", "children": sort }));
            }
            add.push(json!({ "separator": true }));
            if let Some(c) = children(extra, "dbx.boxmenu") {
                c.splice(0..0, add);
            }
        } else if let Some(all) = view.as_array().and_then(|v| v.iter().find(|e| e["id"] == "dbx.allviewmenu")).cloned() {
            if let Some(c) = children(extra, "dbx.menu") {
                let at = c.iter().position(|e| e["id"] == "dbx.sortnow").unwrap_or(c.len());
                c.insert(at, all);
            }
        }
    }

    /// Picked in a menu Explorer showed.
    fn explorer_pick(&mut self, p: nilesoft::Pick) {
        let Some(a) = self.nilesoft_last.clone() else { return };
        if a.screen < self.screens.len() && a.screen != self.cur {
            self.use_screen(a.screen);
        }
        let ctx = MenuCtx { at: a.at, hit: a.hit, new_rect: a.new_rect };
        match p {
            nilesoft::Pick::Ours(id) => self.on_command(&id, Some(ctx)),
            nilesoft::Pick::Explorer(verb) => {
                log::info!("explorer menu: {verb:?} invoked");
                if is_new_verb(&verb) {
                    // As from the host's menu: the new file goes where the menu was, named at once.
                    self.pending_new = Some((Instant::now(), ctx.at, menu_box(&ctx.hit), self.items.keys().cloned().collect(), self.layout.page));
                }
                let _ = self.worker.send(Req::Scan);
            }
        }
    }

    /// Settings › Nilesoft Shell (from Settings or the one-time question).
    pub(crate) fn set_nilesoft(&mut self, on: bool) {
        self.settings.explorer_menus = on;
        self.settings.explorer_menus_asked = true;
        if self.desktop_mode && self.args.desktop_dir.is_none() {
            sync_explorer_menus(on, false);
        }
        self.save_settings_soon();
        self.send_settings(false, None);
    }

    /// Nilesoft Shell is installed and nobody asked yet (an update from a version without the
    /// setting): ask once, when the host is there and no other dialog is up.
    pub(crate) fn nilesoft_offer(&mut self) {
        if self.settings.explorer_menus_asked || self.settings.explorer_menus || !self.desktop_mode || self.args.desktop_dir.is_some() || self.pages.dialog.is_some() || !nilesoft::installed() {
            return;
        }
        self.settings.explorer_menus_asked = true;
        self.save_settings_soon();
        let l = self.lang;
        let body = json!({ "kind": "confirm", "title": t(l, S::NilesoftTitle), "body": t(l, S::NilesoftBody), "ok": t(l, S::NilesoftUse), "cancel": t(l, S::NotNow) });
        self.open_dialog(crate::pages::Ask::Nilesoft, body);
    }

    /// Explorer's menu closed (or could not show: ours then), and the next one asked for since.
    fn nilesoft_done(&mut self, shown: bool) {
        if let Some((a, own)) = self.nilesoft_ask.take() {
            if !shown {
                if a.screen < self.screens.len() && a.screen != self.cur {
                    self.use_screen(a.screen);
                }
                self.nilesoft_fallback = true;
                self.pages.menu_own = own;
                self.show_menu(a.hit, a.at, a.keyboard, a.new_rect);
                self.nilesoft_fallback = false;
            }
        }
        if let Some((a, own)) = self.nilesoft_next.take() {
            if a.screen < self.screens.len() && a.screen != self.cur {
                self.use_screen(a.screen);
            }
            self.pages.menu_own = own;
            self.show_menu(a.hit, a.at, a.keyboard, a.new_rect);
        }
        self.menu_closed();
    }

    /// Settings › Use Windows' classic menus is on (and this is the real desktop: a fixture's
    /// folder is not Explorer's desktop).
    fn explorer_menus_now(&self) -> bool {
        self.settings.explorer_menus && self.args.desktop_dir.is_none()
    }

    /// The click can precede both the host connection and the flyout's outside-click hook.
    /// Keep the watchdog armed until closed, but never replay a cancelled request.
    fn cancel_menu(&mut self) {
        self.menu_replay = None;
        let Some((id, _)) = &self.menu else { return };
        if self.menu_last_ask.as_ref().is_some_and(|(last, _)| last == id) {
            self.menu_last_ask = None;
            if let Some(h) = &self.host {
                if let Err(e) = h.send("cancelMenu", json!({ "target": id })) {
                    log::warn!("cancel menu {id}: {e}");
                } else {
                    log::info!("menu {id} dismissal requested");
                }
            }
        }
    }

    /// The host answered about menu `id` (shown or closed): it is not stuck.
    fn menu_answered(&mut self, id: f64) {
        if self.menu_wait.as_ref().map(|(w, _)| *w as f64 == id).unwrap_or(false) {
            self.menu_wait = None;
            unsafe {
                let _ = KillTimer(Some(self.msg_hwnd), T_MENU_WAIT);
            }
        }
    }

    /// A menu never showed: the shell host is stuck (it was, after Deskboxes was turned off and on,
    /// until it was ended by hand). End it; a new one starts and shows the menu.
    fn menu_wait_due(&mut self) {
        unsafe {
            let _ = KillTimer(Some(self.msg_hwnd), T_MENU_WAIT);
        }
        let Some((id, ask)) = self.menu_wait.take() else { return };
        let ms = match self.menu_stage {
            "sent to" => MENU_GOT_MS,
            "got by" => MENU_START_MS,
            _ => MENU_BUILD_MS,
        };
        log::warn!("menu {id} {} the shell host, nothing more within {ms} ms: it is stuck; starting a new one", self.menu_stage);
        let cancelled = self.menu_last_ask.is_none();
        self.replace_host(id, (!cancelled).then_some(ask));
    }

    /// The shell host is broken (a menu it never showed, or showed on no screen): end it; a new one
    /// starts and shows menu `id` again, once.
    fn replace_host(&mut self, id: u32, ask: Option<MenuAsk>) {
        // Shown again by the new host once; a menu that hangs that one too is let go (else one
        // click could use up every host restart).
        if std::mem::take(&mut self.menu_wait_replay) {
            log::warn!("menu {id} was already a replay: not asked for again");
        } else if let Some(ask) = ask {
            self.menu_replay = Some((Instant::now(), ask));
        }
        self.menu = None;
        if let Some(c) = self.host_child.as_mut() {
            let _ = c.kill();
        }
    }

    /// The host moved menu `id` on (`stage`): the wait for its next step starts.
    fn menu_progress(&mut self, id: f64, stage: &'static str, next_ms: u32) {
        if self.menu_wait.as_ref().is_some_and(|(w, _)| *w as f64 == id) {
            self.menu_stage = stage;
            unsafe {
                SetTimer(Some(self.msg_hwnd), T_MENU_WAIT, next_ms, None);
            }
        }
    }

    fn on_host_msg(&mut self, mut v: Value) {
        let t = v["t"].as_str().unwrap_or("");
        match t {
            "got" => self.menu_progress(v["id"].as_f64().unwrap_or(-1.0), "got by", MENU_START_MS),
            "building" => self.menu_progress(v["id"].as_f64().unwrap_or(-1.0), "being built by", MENU_BUILD_MS),
            "ready" => {
                self.stats.host_ready_ms = self.t0.elapsed().as_secs_f64() * 1000.0;
                log::info!("PHASE host_ready ms={:.1}", self.stats.host_ready_ms);
                // Tests: Settings opened as soon as the (first) host is there.
                if std::mem::take(&mut self.args.open_settings) {
                    self.send_settings(true, None);
                }
                // A screen disconnected before the host was there.
                self.next_screen_notice();
                self.next_notice();
                self.nilesoft_offer();
                self.telemetry_offer();
                self.warm_item_menu();
            }
            // The host opened the menu, but nothing of it was on a screen (WinUI after a sleep).
            "closed" if v["error"].as_str() == Some("nothing shown") => {
                let id = v["id"].as_f64().unwrap_or(-1.0);
                self.menu_answered(id);
                if let Some((last, ask)) = self.menu_last_ask.take_if(|(last, _)| *last as f64 == id) {
                    log::warn!("menu {last} opened on no screen: the shell host is broken; starting a new one");
                    self.replace_host(last, Some(ask));
                } else if self.menu.as_ref().is_some_and(|(current, _)| *current as f64 == id) {
                    self.menu = None;
                    self.menu_closed();
                }
            }
            "shown" => {
                log::info!("menu {} shown in {} ms", v["id"], v["ms"]);
                self.menu_answered(v["id"].as_f64().unwrap_or(-1.0));
            }
            "command" => {
                let cmd = v["cmd"].as_str().unwrap_or("").to_string();
                if matches!(cmd.as_str(), "copy" | "cut") {
                    match serde_json::from_value(v["items"].take()) {
                        Ok(paths) => self.copy_items(paths, cmd == "cut"),
                        Err(e) => log::warn!("invalid {cmd} selection: {e}"),
                    }
                    return;
                }
                if let Some(ctx) = matching_menu(self.menu.as_ref(), v["id"].as_f64()).cloned() {
                    self.on_command(&cmd, Some(ctx));
                }
            }
            // A menu closed for a newer one (a right-click elsewhere while it was open): the new
            // one is the open menu now.
            "closed" if self.menu.as_ref().map(|(id, _)| v["id"].as_f64() != Some(*id as f64)).unwrap_or(false) => {
                log::info!("menu {} closed for the next one", v["id"]);
                self.menu_answered(v["id"].as_f64().unwrap_or(-1.0));
            }
            "closed" => {
                self.menu_answered(v["id"].as_f64().unwrap_or(-1.0));
                log::info!("menu closed invoked={} {}", v["invoked"], v["error"]);
                if v["invoked"].as_str().map(is_new_verb).unwrap_or(false) {
                    // Windows' "New" made a file or folder: it goes where the menu was opened (or
                    // into that box) and its name is edited at once, as on Explorer's desktop.
                    if let Some((_, c)) = &self.menu {
                        self.pending_new = Some((Instant::now(), c.at, menu_box(&c.hit), self.items.keys().cloned().collect(), self.layout.page));
                    }
                }
                if !matches!(v["invoked"].as_str(), None | Some("" | "copy" | "cut")) {
                    let _ = self.worker.send(Req::Scan);
                }
                self.menu = None;
                self.menu_last_ask = None;
                self.menu_closed();
                // Showing a menu uses up the host's prefetch: build the selection's menu again, so
                // the next Menu key / Shift+F10 on the same selection does not build at show.
                if !self.sel.set.is_empty() {
                    self.prefetched_sel = (self.sel.set.clone(), self.sel.focus.clone());
                    unsafe {
                        let _ = SetTimer(Some(self.msg_hwnd), T_PREFETCH, 150, None);
                    }
                }
            }
            "settingsClosed" => {
                if self.settings_open_request.map(f64::from) == v["id"].as_f64() {
                    self.settings_open_request = None;
                    self.settings_asked = None;
                    self.settings_shown = None;
                }
            }
            // The page Settings shows (nothing changed).
            "setting" if v["scope"] == "win" => {
                self.settings_shown = v["value"].as_str().map(String::from);
                if !matches!(v["value"].as_str(), Some("widgets" | "widgetsettings" | "sidebar")) {
                    self.side_unhold();
                }
            }
            "setting" => {
                // A number (a slider's step, a number box) or one of a color picker's many
                // ("live"): the window shows it already, and the rest of the window hears of it
                // once the changes pause (below). A widget's or a box's change sent the window
                // everything again per step (round 26).
                self.settings_hold = v["value"].is_number() || v["live"].as_bool().unwrap_or(false);
                self.apply_setting(&v);
                self.settings_hold = false;
                // The window shows the new value already, but a page opened later is made from
                // what it was last sent: sent again once the changes pause.
                unsafe {
                    SetTimer(Some(self.msg_hwnd), T_SETTINGS_SYNC, 400, None);
                }
            }
            _ => {}
        }
    }

    fn on_command(&mut self, cmd: &str, ctx: Option<MenuCtx>) {
        log::info!("command {cmd}");
        let at = ctx.as_ref().map(|c| c.at).unwrap_or(Pt { x: 100.0, y: 100.0 });
        let box_id = match ctx.as_ref().map(|c| &c.hit) {
            Some(Hit::Header { id, .. }) | Some(Hit::BoxBody { id }) | Some(Hit::Edge { id, .. }) => Some(*id),
            _ => None,
        };
        let tab_of = |c: &Option<MenuCtx>| match c.as_ref().map(|c| &c.hit) {
            Some(Hit::Header { tab: Some(t), .. }) => Some(*t),
            _ => None,
        };
        match cmd {
            c if c.starts_with("dbx.page") => self.page_command(c, box_id),
            c if c.starts_with("dbx.w.") => self.widget_command(c, at),
            c if c.starts_with("dbx.search.") => self.pill_command(c),
            c if c.starts_with("dbx.side.") => self.side_command(c),
            c if c.starts_with("dbx.rdrop:") => self.drop_menu_command(&c["dbx.rdrop:".len()..]),
            "rename" => {
                if let Some(k) = self.selected_in_order().first().cloned() {
                    self.begin_rename(RenameTarget::Item(k));
                }
            }
            "refresh" => {
                let _ = self.worker.send(Req::Scan);
            }
            "undo" => self.undo(),
            "redo" => self.redo(),
            // Windows' Delete, run by us so it can be undone.
            "delete" => self.delete_selection(!key_down(VK_SHIFT)),
            "paste" | "pastelink" => {
                let (x, y) = self.to_screen(at);
                // (Into a folder box: into its folder, so no new icon of the desktop's is waited for.)
                let folder = box_id.filter(|id| self.is_folder_box(*id)).and_then(|id| self.folder_box_path(id));
                if folder.is_none() {
                    self.await_drop(at, box_id, &[]);
                }
                let _ = self.worker.send(Req::Paste {
                    folder: folder.or_else(|| self.args.desktop_dir.as_ref().map(|d| d.display().to_string())),
                    link: cmd == "pastelink",
                    pt: (x, y),
                });
            }
            "dbx.newbox" => {
                let title = t(self.lang, S::NewBoxTitle).to_string();
                let r = ctx
                    .and_then(|c| c.new_rect)
                    .unwrap_or(Rect::new(at.x, at.y, self.grid.cell_w * 4.0 + 2.0 * PAD, header_h() + self.grid.cell_h * 2.0 + 8.0));
                let bounds = Rect::new(0.0, 0.0, self.size_dip.0, self.size_dip.1);
                let r = r.clamp_into(&self.room().clamp_into(&bounds));
                let style = self.settings.default_style.clone();
                let mut id = 0;
                self.change_layout(|l, _| id = layout::create_box(l, r, &title, style));
                if let Some(bi) = self.layout.boxes.iter().position(|b| b.id == id) {
                    let _ = bi;
                    self.begin_rename(RenameTarget::Box { id, tab: 0 });
                }
            }
            "dbx.boxfromsel" => {
                let keys = self.selected_in_order();
                if keys.is_empty() {
                    return;
                }
                // Sized for the items (up to 4 columns), where the loose ones were (their top-left).
                let n = keys.len();
                let cols = n.clamp(2, 4);
                let rows = n.div_ceil(cols);
                let (w, h) = (cols as f32 * self.grid.cell_w + 2.0 * PAD, header_h() + rows as f32 * self.grid.cell_h + 8.0);
                let origin = keys
                    .iter()
                    .filter_map(|k| self.layout.loose.get(k))
                    .map(|c| self.grid.cell_rect(*c))
                    .fold(None, |acc: Option<Pt>, r| Some(acc.map_or(Pt { x: r.x, y: r.y }, |p| Pt { x: p.x.min(r.x), y: p.y.min(r.y) })))
                    .unwrap_or(at);
                let bounds = Rect::new(0.0, 0.0, self.size_dip.0, self.size_dip.1);
                let r = Rect::new(origin.x, origin.y, w, h).clamp_into(&self.room().clamp_into(&bounds));
                let title = t(self.lang, S::NewBoxTitle).to_string();
                let style = self.settings.default_style.clone();
                let mut id = 0;
                self.change_layout(|l, _| {
                    id = layout::create_box(l, r, &title, style);
                    layout::move_to_box(l, &keys, id, None);
                });
                self.begin_rename(RenameTarget::Box { id, tab: 0 });
            }
            "dbx.renamebox" => {
                if let Some(id) = box_id {
                    let tab = tab_of(&ctx).or(self.box_by_id(id).map(|b| b.active_tab)).unwrap_or(0);
                    self.begin_rename(RenameTarget::Box { id, tab });
                }
            }
            "dbx.asfolderbox" => {
                if let [p] = self.selection_paths().as_slice() {
                    let p = p.clone();
                    let at = Pt { x: at.x + 16.0, y: at.y + 16.0 };
                    self.new_folder_box(&p, at);
                }
            }
            "dbx.folderup" => {
                if let Some(id) = box_id {
                    self.folder_back(id);
                }
            }
            "dbx.folderexplore" => {
                if let Some(f) = box_id.and_then(|id| self.box_by_id(id)).map(|b| b.folder_now().to_string()) {
                    deskboxes_shell::open_default(vec![f], self.hwnd.0 as isize);
                }
            }
            "dbx.fbchoose" => self.ask_folder(None, at),
            "dbx.fbchange" => {
                if let Some(id) = box_id {
                    self.ask_folder(Some(id), at);
                }
            }
            c if c.starts_with("dbx.fbknown:") => {
                let p = c["dbx.fbknown:".len()..].to_string();
                self.new_folder_box(&p, at);
            }
            "dbx.removebox" => {
                if let Some(id) = box_id {
                    self.change_layout(|l, g| {
                        layout::delete_box(l, id, g);
                    });
                    if self.box_by_id(id).is_none() {
                        self.hist.label_last("box");
                        self.offer_undo("box");
                    }
                }
            }
            "dbx.detachtab" => {
                if let Some(id) = box_id.filter(|id| !self.locks_of(*id).tabs) {
                    let tab = tab_of(&ctx).or(self.box_by_id(id).map(|b| b.active_tab)).unwrap_or(0);
                    if let Some(at) = self.box_by_id(id).map(|b| b.rect) {
                        // (Beside where it was, to the side there is room on: on the screen.)
                        let bounds = self.room().clamp_into(&Rect::new(0.0, 0.0, self.size_dip.0, self.size_dip.1));
                        let r = [(-32.0, -32.0), (32.0, -32.0), (-32.0, 32.0), (32.0, 32.0)]
                            .map(|(x, y)| at.offset(x, y).clamp_into(&bounds))
                            .into_iter()
                            .max_by(|a, b| {
                                let far = |r: &Rect| (r.x - at.x).abs() + (r.y - at.y).abs();
                                far(a).total_cmp(&far(b))
                            })
                            .unwrap_or(at);
                        self.change_layout(|l, _| {
                            layout::split_tab(l, id, tab, r);
                        });
                    }
                }
            }
            "dbx.copystyle" => {
                if let Some(b) = box_id.and_then(|id| self.box_by_id(id)) {
                    self.style_clip = Some((BoxStyle { color: Self::box_color(b), ..b.style.clone() }, b.tint.clone(), (b.blending().to_owned(), b.blend_strength()), b.look.clone()));
                }
            }
            "dbx.pastestyle" => {
                if let (Some(id), Some((st, tint, blend, look))) = (box_id, self.style_clip.clone()) {
                    self.change_layout(|l, _| {
                        if let Some(b) = l.boxes.iter_mut().find(|b| b.id == id) {
                            b.set_background(b.active_tab, st.color);
                            b.style = st;
                            b.tint = tint;
                            b.look = look;
                            b.set_blending(&blend.0);
                            b.set_blend_strength(blend.1);
                        }
                    });
                }
            }
            c if c.starts_with("dbx.tint:") || c.starts_with("dbx.blend:") => {
                let (k, v) = c["dbx.".len()..].split_once(':').unwrap_or(("", ""));
                if let Some(id) = box_id {
                    let (k, v) = (k.to_string(), v.to_string());
                    self.change_layout(|l, _| {
                        let Some(b) = l.boxes.iter_mut().find(|b| b.id == id) else { return };
                        if k == "tint" {
                            b.tint = v;
                        } else {
                            b.set_blending(&v);
                        }
                    });
                }
            }
            "dbx.savenow" => self.save_layout_now(),
            "dbx.savedpage" => {
                self.settings_page = Some("saved".into());
                self.send_settings(true, None);
            }
            c if c.starts_with("dbx.restore:") => {
                if let Ok(id) = c["dbx.restore:".len()..].parse::<u64>() {
                    self.restore_layout(id);
                }
            }
            "dbx.stayvisible" => {
                if let Some(id) = box_id {
                    self.change_layout(|l, _| {
                        if let Some(b) = l.boxes.iter_mut().find(|b| b.id == id) {
                            b.set_stay_visible(b.active_tab, !b.stays_visible());
                        }
                    });
                }
            }
            "dbx.az" => {
                if let Some(id) = box_id {
                    self.scroll.remove(&id);
                    self.change_layout(|l, _| {
                        if let Some(b) = l.boxes.iter_mut().find(|b| b.id == id) {
                            b.az = !b.az;
                        }
                    });
                }
            }
            "dbx.privacy" => {
                let on = !self.settings.privacy.on;
                self.set_privacy(on);
            }
            "dbx.lockall" => {
                self.settings.lock_all = !self.settings.lock_all;
                if self.settings.lock_all {
                    self.cancel_pill_drag();
                }
                log::info!("lock everything: {}", self.settings.lock_all);
                self.save_settings_now();
                self.send_settings(false, None);
                self.invalidate();
            }
            c if c.starts_with("dbx.lock:") => {
                if let Some(id) = box_id {
                    let what = c.trim_start_matches("dbx.lock:").to_string();
                    self.change_layout(|l, _| {
                        if let Some(b) = l.boxes.iter_mut().find(|b| b.id == id) {
                            let mut locks = b.locks();
                            match what.as_str() {
                                "place" => {
                                    let on = !(locks.position && locks.size);
                                    locks.position = on;
                                    locks.size = on;
                                }
                                "position" => locks.position = !locks.position,
                                "size" => locks.size = !locks.size,
                                "icons" => locks.icons = !locks.icons,
                                "tabs" => locks.tabs = !locks.tabs,
                                _ => return,
                            }
                            b.set_locks(locks);
                        }
                    });
                }
            }
            "dbx.opennewtab" => {
                let target = self.sel.focus.clone().or_else(|| self.sel.set.iter().next().cloned()).and_then(|k| self.folder_to_open(&k));
                if let Some((id, path)) = target.filter(|(id, _)| !self.locks_of(*id).tabs) {
                    let mut ix = None;
                    let style = self.settings.default_style.clone();
                    self.change_layout(|l, _| ix = layout::open_in_new_tab(l, id, &path, style));
                    if let Some(tab) = ix {
                        self.tab_grow = Some((id, tab, crate::beat::now()));
                        crate::anim::set(true);
                        self.folder_moved(id);
                    }
                }
            }
            "dbx.addtab" => {
                if let Some(id) = box_id {
                    self.add_tab(id);
                }
            }
            "dbx.removetab" => {
                if let Some(id) = box_id.filter(|id| !self.locks_of(*id).tabs) {
                    let tab = tab_of(&ctx).or(self.box_by_id(id).map(|b| b.active_tab)).unwrap_or(0);
                    let before = self.box_by_id(id).map(|b| b.tabs.len());
                    self.change_layout(|l, g| {
                        layout::remove_tab(l, id, tab, g);
                    });
                    if self.box_by_id(id).map(|b| b.tabs.len()) != before {
                        self.hist.label_last("tab");
                        self.offer_undo("tab");
                    }
                }
            }
            "dbx.tabcolor:custom" => {
                if let Some(b) = box_id.and_then(|id| self.box_by_id(id)) {
                    if let Some(t) = b.tabs.get(tab_of(&ctx).unwrap_or(b.active_tab)) {
                        self.open_color_picker(t.id);
                    }
                }
            }
            c if c.starts_with("dbx.tabcolor:") => {
                if let Some(id) = box_id {
                    let tab = tab_of(&ctx).or(self.box_by_id(id).map(|b| b.active_tab)).unwrap_or(0);
                    let color = c["dbx.tabcolor:".len()..]
                        .parse::<usize>()
                        .ok()
                        .and_then(|i| BOX_COLORS.get(i))
                        .map(|(_, _, (r, g, bl))| Rgba { r: *r, g: *g, b: *bl, a: 255 });
                    self.change_layout(|l, _| {
                        if let Some(t) = l.boxes.iter_mut().find(|b| b.id == id).and_then(|b| b.tabs.get_mut(tab)) {
                            t.set_accent(color);
                        }
                    });
                }
            }
            "dbx.sortnow" => self.sort_now(),
            // Sort by: in a box, that box's open tab (a folder box's folder); else the desktop.
            c if c.starts_with("sort.") => match box_id {
                Some(id) if self.is_folder_box(id) => self.sort_folder_box(id, &c["sort.".len()..]),
                Some(id) => self.sort_box_tab(id, &c["sort.".len()..]),
                None => self.sort_desktop(&c["sort.".len()..]),
            },
            c if c.starts_with("dbx.view:") || c.starts_with("dbx.allview:") => {
                let (k, v) = c.split_once(':').unwrap_or(("", ""));
                if let Some((view, size)) = crate::views::preset(v) {
                    if k == "dbx.allview" {
                        self.set_all_box_views(view, size);
                    } else {
                        self.set_box_view(&box_id.into_iter().collect::<Vec<_>>(), view, size);
                    }
                }
            }
            "iconsize.large" => self.set_icon_size(48),
            "iconsize.medium" => self.set_icon_size(32),
            "iconsize.smallicon" => self.set_icon_size(16),
            "showdesktop" => {
                self.settings.show_icons = !self.settings.show_icons;
                self.save_settings_now();
                self.sel.clear();
                // (The widgets' moving pictures stop or go on with them.)
                self.widget_tick();
            }
            "dbx.rules" => {
                self.settings_page = Some("rules".into());
                self.send_settings(true, None);
            }
            "dbx.newhere" => {
                if let Some(id) = box_id {
                    let tab = tab_of(&ctx).or(self.box_by_id(id).map(|b| b.active_tab)).unwrap_or(0);
                    if let Some(tid) = self.box_by_id(id).and_then(|b| b.tabs.get(tab)).map(|t| t.id) {
                        self.change_layout(|l, _| l.new_items_to = if l.new_items_to == Some(tid) { None } else { Some(tid) });
                    }
                }
            }
            c if c.starts_with("dbx.rulecat:") => {
                // Toggle "icons of this type go here"; turning it on sorts them in at once.
                if let Some(id) = box_id {
                    let tab = tab_of(&ctx).or(self.box_by_id(id).map(|b| b.active_tab)).unwrap_or(0);
                    let cat = c["dbx.rulecat:".len()..].to_string();
                    if let Some(tid) = self.box_by_id(id).and_then(|b| b.tabs.get(tab)).map(|t| t.id) {
                        // (A turned-off rule counts as none: as its check shows it.)
                        let exists = self.layout.rules.iter().any(|r| r.enabled && r.kind == "type" && r.op == cat && r.target == tid);
                        let its: Vec<Item> = self.items.values().filter(|i| i.source != Source::Folder).cloned().collect();
                        self.change_layout(|l, _| {
                            if exists {
                                l.rules.retain(|r| !(r.kind == "type" && r.op == cat && r.target == tid));
                            } else {
                                // The same type sent elsewhere before: this box replaces it.
                                l.rules.retain(|r| !(r.kind == "type" && r.op == cat));
                                deskboxes_core::rules::new_rule(l, "type", &cat, tid);
                                let mut refs: Vec<&Item> = its.iter().collect();
                                refs.sort_by_cached_key(|i| i.display_name.to_lowercase());
                                deskboxes_core::rules::apply(l, &refs, false, deskboxes_core::rules::now_filetime());
                            }
                        });
                    }
                }
            }
            "dbx.settings" => self.send_settings(true, None),
            // A box's own window (the host's Box settings face), for the box right-clicked.
            "dbx.boxsettings" => {
                // (For the tab right-clicked, which need not be the open one.)
                if let Some(b) = box_id.and_then(|id| self.box_by_id(id)) {
                    self.settings_tab = tab_of(&ctx).and_then(|t| b.tabs.get(t)).or(b.tabs.get(b.active_tab)).map(|t| t.id);
                    self.settings_page = Some("boxsettings".into());
                    self.send_settings(true, box_id);
                }
            }
            // The widget gallery (the host's Widgets face).
            "dbx.widgets" => {
                self.settings_page = Some("gallery".into());
                self.send_settings(true, None);
            }
            "dbx.rollup" => {
                if let Some(id) = box_id {
                    self.toggle_box_roll_mode(id);
                }
            }
            c if c.starts_with("dbx.color:") || c.starts_with("dbx.opacity:") || c.starts_with("dbx.blur:") => {
                let (k, v) = c["dbx.".len()..].split_once(':').unwrap_or(("", ""));
                if let Some(id) = box_id {
                    let (k, v) = (k.to_string(), v.to_string());
                    self.change_layout(|l, _| {
                        let Some(b) = l.boxes.iter_mut().find(|b| b.id == id) else { return };
                        match k.as_str() {
                            "color" => {
                                b.style.title_color = None;
                                b.style.tab_accent = None;
                                let color = v.parse::<usize>().ok().and_then(|i| BOX_COLORS.get(i)).map(|(_, _, (r, g, bl))| Rgba { r: *r, g: *g, b: *bl, a: 255 });
                                b.set_background(b.active_tab, color);
                            }
                            "opacity" => { let blur = b.style.blur; b.style.set_glass(1.0 - v.parse::<f32>().ok().filter(|x| x.is_finite()).unwrap_or(40.0).clamp(0.0, 100.0) / 100.0, blur) }
                            _ => { let opacity = b.style.opacity; b.style.set_glass(opacity, v.parse::<f32>().ok().filter(|x| x.is_finite()).unwrap_or(60.0).max(0.0)) }
                        }
                    });
                }
            }
            "dbx.turnoff" => self.ask_turn_off(),
            "dbx.disable" => self.turn_off(),
            other => log::info!("command {other} is not implemented in Phase 1"),
        }
    }

    /// Turn Deskboxes off? (asked first: it closes, and the desktop's own icons come back)
    pub fn ask_turn_off(&mut self) {
        let l = self.lang;
        let body = json!({ "kind": "confirm", "title": t(l, S::TurnOffTitle), "body": t(l, S::TurnOffBody), "ok": t(l, S::TurnOffOk), "cancel": t(l, S::Cancel) });
        self.open_dialog(crate::pages::Ask::TurnOff, body);
    }

    /// Off: the desktop's own icons back, "Turn on Deskboxes" in its menu, and the app closes.
    pub fn turn_off(&mut self) {
        {
                self.settings.enabled = false;
                if let Err(e) = self.write_settings() {
                    log::warn!("could not save the disabled setting: {e}");
                    self.settings_dirty = true; // shutdown retries the save
                }
                crate::guard::notify_disabled(&self.args);
                if self.desktop_mode && self.args.desktop_dir.is_none() {
                    add_turn_on_verb(&self.settings);
                    nilesoft::unregister();
                }
                log::info!("disabled by the user: restoring icons and exiting");
                unsafe {
                    let _ = PostMessageW(Some(self.msg_hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
                }
        }
    }

    /// Desktop "Sort by": the loose icons in that order (system icons, then folders, then
    /// files), filling the grid column by column. One undo step.
    fn sort_desktop(&mut self, by: &str) {
        let mut keys: Vec<&Item> = self.layout.loose.keys().filter_map(|k| self.items.get(k)).collect();
        let group = |i: &Item| match i.kind {
            ItemKind::Virtual => 0,
            ItemKind::Folder => 1,
            _ => 2,
        };
        let name = |a: &Item, b: &Item| crate::folderbox::natural(&a.display_name, &b.display_name);
        match by {
            "size" => keys.sort_by(|a, b| group(a).cmp(&group(b)).then(a.size.cmp(&b.size)).then_with(|| name(a, b))),
            "type" => keys.sort_by(|a, b| group(a).cmp(&group(b)).then_with(|| a.ext.to_lowercase().cmp(&b.ext.to_lowercase())).then_with(|| name(a, b))),
            "modified" => keys.sort_by(|a, b| group(a).cmp(&group(b)).then(b.modified.cmp(&a.modified)).then_with(|| name(a, b))),
            _ => keys.sort_by(|a, b| group(a).cmp(&group(b)).then_with(|| name(a, b))),
        }
        let order: Vec<ItemKey> = keys.into_iter().map(|i| i.key.clone()).collect();
        log::info!("sort the desktop by {by}: {} icon(s)", order.len());
        self.change_layout(|l, g| {
            layout::arrange_loose(l, g, &order);
        });
    }

    /// A box's Sort by: its open tab's icons in that order. One undo step.
    fn sort_box_tab(&mut self, id: u32, by: &str) {
        let Some(tab) = self.box_by_id(id).and_then(|b| b.active()) else { return };
        let mut its: Vec<&Item> = tab.items.iter().filter_map(|k| self.items.get(k)).collect();
        crate::folderbox::sort_items(&mut its, by);
        let order: Vec<ItemKey> = its.into_iter().map(|i| i.key.clone()).collect();
        log::info!("sort box {id} by {by}: {} icon(s)", order.len());
        self.change_layout(|l, _| {
            if let Some(t) = l.boxes.iter_mut().find(|b| b.id == id).and_then(|b| b.tabs.get_mut(b.active_tab)) {
                // Icons not on disk right now keep their places at the end.
                let rest: Vec<ItemKey> = t.items.iter().filter(|k| !order.contains(k)).cloned().collect();
                t.items = order.iter().cloned().chain(rest).collect();
            }
        });
    }

    /// View > Large / Medium / Small icons: Explorer's desktop setting (so it stays the same
    /// without Deskboxes), then every icon again at the new size.
    fn set_icon_size(&mut self, dip: u32) {
        if self.icon_dip.round() as u32 == dip {
            return;
        }
        self.icon_dip = dip as f32;
        self.icon_px = (dip as f32 * self.scale).round() as u32;
        self.seeded = false;
        self.views.forget_icons();
        self.labels.clear();
        self.views.forget_texts();
        self.label_widths.clear();
        self.clear_label_bmps_all();
        log::info!("icon size -> {dip} DIP ({} px)", self.icon_px);
        // Explorer's desktop gets the size too only when this is the real desktop (a fixture
        // or a window keeps it to itself).
        let explorer = self.desktop_mode && self.args.desktop_dir.is_none();
        let _ = self.worker.send(Req::IconSize { dip, px: self.icon_px, explorer });
        self.invalidate();
    }

    /// Settings › General › Advanced: Windows' icon cache made again (Explorer restarts), then
    /// every icon here. On a thread of its own: it takes a few seconds.
    fn rebuild_icon_cache(&mut self) {
        if !self.icons_rebuilding.is_empty() {
            return;
        }
        self.icon_cache_step("thumbnails");
        log::info!("icon cache: making it again (Explorer restarts)");
        std::thread::spawn(|| {
            use deskboxes_shell::iconcache::{rebuild, Step};
            let r = rebuild(|s| {
                events::post(Ev::IconCacheStep(match s {
                    Step::Thumbnails => "thumbnails",
                    Step::Closing => "closing",
                    Step::Deleting => "deleting",
                    Step::Starting => "starting",
                }))
            })
            .map(|d| format!("{d:?}"));
            events::post(Ev::IconCacheRebuilt(r));
        });
    }

    /// The step shown on Settings' Icon cache card.
    pub fn icon_cache_step(&mut self, step: &'static str) {
        if self.icons_rebuilding != step {
            self.icons_rebuilding = step;
            if self.settings_open_request.is_some() {
                self.send_settings(false, None);
            }
        }
    }

    fn icon_cache_rebuilt(&mut self, r: Result<String, String>) {
        // (Until the first scan with the new icons is in: `apply_scan`.)
        self.icon_cache_step("reading");
        match &r {
            Ok(d) => log::info!("icon cache made again: {d}"),
            Err(e) => log::warn!("icon cache not made again: {e}"),
        }
        // (Ours too, whatever happened to Windows': from what Windows hands out now.)
        deskboxes_shell::iconcache::file_icon_init();
        self.seeded = false;
        self.views.forget_icons();
        let _ = self.worker.send(Req::RebuildIcons);
        // (And what the menus keep: their icons, and the menus built ahead.)
        self.host_prefetch = None;
        if let Some(h) = &self.host {
            let _ = h.send("resetCaches", json!({}));
        }
        self.invalidate();
        if r.is_err() {
            let l = self.lang;
            self.info_dialog(t(l, S::IconCacheFailedTitle), t(l, S::IconCacheFailedBody));
        }
    }

    /// Delete the selected files (Delete, the menu's Delete): into the Recycle Bin, or for good
    /// with Windows' own confirmation.
    pub fn delete_selection(&mut self, recycle: bool) {
        let order = self.order();
        let paths: Vec<String> = self
            .sel
            .ordered(&order)
            .iter()
            .filter_map(|k| self.items.get(k))
            .filter(|i| i.kind != ItemKind::Virtual)
            .map(|i| i.parsing_name.clone())
            .collect();
        if !paths.is_empty() {
            let _ = self.worker.send(Req::Delete { paths, recycle });
        }
    }

    /// Undo goes back through what was done, as Explorer's: icon moves and box changes here,
    /// and moves into folders, the Recycle Bin and renames on disk.
    /// The next thing that went wrong unseen (`notices`), unless a dialog is open.
    pub fn next_notice(&mut self) {
        if self.pages.dialog.is_some() || self.notices.is_empty() {
            return;
        }
        let l = self.lang;
        let n = self.notices.remove(0);
        match n {
            Notice::LayoutLost(kept) => {
                let body = kept.map(|p| t(l, S::LayoutLostBody).replace("{file}", &p.display().to_string()))
                    .unwrap_or_else(|| t(l, S::LayoutReadOnly).to_string());
                self.info_dialog(t(l, S::LayoutLostTitle), &body);
            }
            Notice::Elevated => self.info_dialog(t(l, S::ElevatedTitle), t(l, S::ElevatedBody)),
        }
    }

    /// Something was removed or reset in Settings: its Undo bar can put it back.
    pub fn offer_settings_undo(&mut self, u: SettingsUndo) {
        self.settings_undo = Some(u);
        if let Some(h) = &self.host {
            let _ = h.send("undoReady", json!({}));
        }
    }

    /// Settings' Undo: the last thing removed or reset there comes back.
    fn settings_undo_now(&mut self) {
        let Some(u) = self.settings_undo.take() else { return };
        match u {
            SettingsUndo::AllLooks => {
                if self.hist.next_label(true) == Some("looks") {
                    self.undo();
                    self.send_settings(false, None);
                }
            }
            SettingsUndo::Style(s) => {
                if self.hist.next_label(true) == Some(crate::deskstyle::STEP) && self.style_steps.is_some() {
                    self.undo();
                } else {
                    self.style_from(&s);
                }
            }
            SettingsUndo::Rule => {
                if self.hist.next_label(true) == Some("rule") {
                    self.undo();
                }
            }
            SettingsUndo::Looks(s) => {
                let old = self.settings.default_style.clone();
                self.settings.look = s.look;
                self.settings.default_style = s.default_style;
                self.settings.tabs.style = s.tabs.style;
                self.apply_look();
                self.box_defaults_changed(old);
            }
            SettingsUndo::Menu(m) => self.settings.menu = *m,
            SettingsUndo::Event(i, e) => {
                let ev = &mut self.settings.calendar.events;
                ev.insert(i.min(ev.len()), e);
                self.widget_changed();
            }
            SettingsUndo::Saved(path, bytes) => {
                if let Err(e) = persist::write_atomic(&path, &bytes) {
                    log::warn!("undo saved layout delete: {e}");
                    self.offer_settings_undo(SettingsUndo::Saved(path, bytes));
                    let body = deskboxes_i18n::t(self.lang, deskboxes_i18n::S::SaveFailed).replace("{error}", &e.to_string());
                    self.info_dialog(deskboxes_i18n::t(self.lang, deskboxes_i18n::S::SavedTitle), &body);
                }
                self.saved_changed();
            }
            SettingsUndo::Todo(..) if self.hist.next_label(true) == Some("done") => self.undo(),
            SettingsUndo::Todo(id, items) => self.widget_set_opt(id, "items", &items),
            SettingsUndo::Search(s) => {
                let now = &mut self.settings.search;
                (now.at, now.width, now.collapsed) = (s.at, s.width, s.collapsed);
            }
        }
        log::info!("settings: undone");
        self.save_settings_soon();
        self.send_settings(false, None);
        self.invalidate();
    }

    pub fn undo(&mut self) {
        self.undo_bar_go();
        let style = self.hist.next_label(true) == Some(crate::deskstyle::STEP);
        match self.hist.undo(&mut self.layout) {
            Some(Step::Layout) => {
                self.layout_restored();
                // (What the layout has goes with the settings from then.)
                if let Some((before, _)) = self.style_steps.clone().filter(|_| style) {
                    self.style_from(&before);
                }
            }
            Some(Step::Files(s)) => self.run_file_step(s, true),
            None => {}
        }
    }

    fn redo(&mut self) {
        let style = self.hist.next_label(false) == Some(crate::deskstyle::STEP);
        match self.hist.redo(&mut self.layout) {
            Some(Step::Layout) => {
                self.layout_restored();
                if let Some((_, after)) = self.style_steps.clone().filter(|_| style) {
                    self.style_from(&after);
                }
            }
            Some(Step::Files(s)) => self.run_file_step(s, false),
            None => {}
        }
    }

    /// The desktop's own items (not a folder box's), by name: what reconciliation places.
    pub fn present_keys(&self) -> Vec<ItemKey> {
        let mut v: Vec<&Item> = self.items.values().filter(|i| i.source != Source::Folder).collect();
        v.sort_by(|a, b| a.display_name.to_lowercase().cmp(&b.display_name.to_lowercase()));
        v.into_iter().map(|i| i.key.clone()).collect()
    }

    /// A layout from the undo history is back. It was saved before files came or went since:
    /// they are placed or let go now, as a scan would. Pages it has come back with stay
    /// reachable (an undone "turn pages off").
    fn layout_restored(&mut self) {
        self.screen_sync();
        self.sync_roll();
        if self.scanned_once {
            let present = self.present_keys();
            self.reconcile_pages(&present);
            layout::evict_from_boxes(&mut self.layout, &self.grid);
        }
        if deskboxes_core::pages::count(&self.layout) > 1 && !self.settings.pages.enabled {
            log::info!("undo brought back {} pages: pages on again", deskboxes_core::pages::count(&self.layout));
            self.settings.pages.enabled = true;
            self.save_settings_soon();
            self.send_settings(false, None);
        }
        self.layout_changed();
    }

    /// The menu's "Undo Move" / "Redo Delete" for a file step next ("" for a layout change: plain Undo).
    fn undo_text(&self, undo: bool) -> &'static str {
        if let Some((_, u, r)) = self.hist.next_label(undo).and_then(undo_names) {
            return t(self.lang, if undo { u } else { r });
        }
        let next = if undo { self.hist.next_undo() } else { self.hist.next_redo() };
        let s = match next.flatten() {
            Some(FileOp::Moved(_)) => if undo { S::UndoMove } else { S::RedoMove },
            Some(FileOp::Copied(_)) => if undo { S::UndoCopy } else { S::RedoCopy },
            Some(FileOp::Recycled(_)) => if undo { S::UndoDelete } else { S::RedoDelete },
            Some(FileOp::Renamed(..)) => if undo { S::UndoRename } else { S::RedoRename },
            None => return "",
        };
        t(self.lang, s)
    }

    fn run_file_step(&mut self, s: FileStep, undo: bool) {
        // Icons coming back (an undone move or delete) go back where they were.
        if undo && matches!(s.op, FileOp::Moved(_) | FileOp::Recycled(_)) && !s.places.is_empty() {
            self.returning = Some((Instant::now(), s.places.clone()));
        }
        let _ = self.worker.send(Req::UndoFiles { op: s.op, undo });
    }

    /// A new file operation went through: into the undo history with where its icons were (on
    /// whichever page).
    pub fn on_file_done(&mut self, op: FileOp) {
        let froms: Vec<String> = match &op {
            FileOp::Moved(v) | FileOp::Recycled(v) => v.iter().map(|m| m.from.to_lowercase()).collect(),
            FileOp::Copied(_) | FileOp::Renamed(..) => vec![],
        };
        let mut places = vec![];
        for it in self.items.values().filter(|i| froms.contains(&i.parsing_name.to_lowercase())) {
            if let Some((page, p, ix)) = deskboxes_core::pages::find_item(&self.layout, &it.key) {
                places.push((page, it.key.clone(), p, ix));
            }
        }
        log::info!("undo step: {op:?}, {} icon place(s)", places.len());
        self.hist.record_files(FileStep { op, places });
    }

    /// An undo or redo of a file operation finished: the history keeps what really went through
    /// (new names, bin files), or offers the same step again if nothing did.
    pub fn on_file_step_done(&mut self, op: Option<FileOp>, undo: bool, gone: bool) {
        if op.is_none() {
            log::warn!("{} of a file operation: nothing went through", if undo { "undo" } else { "redo" });
            if undo {
                self.returning = None;
            }
            // (Said: an undo that did nothing looked like a broken Undo.)
            let l = self.lang;
            self.info_dialog(t(l, if undo { S::UndoFilesFailedTitle } else { S::RedoFilesFailedTitle }), t(l, S::UndoFilesFailedBody));
        }
        if gone {
            self.hist.files_gone();
        } else {
            self.hist.files_done(undo, op);
        }
    }

    /// Icons an undo brought back (from a folder, the Recycle Bin): put at their old place.
    fn place_returning(&mut self, old: &BTreeSet<ItemKey>, present: &[ItemKey]) -> Vec<ItemKey> {
        let Some((when, mut places)) = self.returning.take() else { return vec![] };
        if when.elapsed().as_secs() >= 10 {
            return vec![];
        }
        let (mut back, rest): (Vec<_>, Vec<_>) = places.drain(..).partition(|(_, k, _, _)| present.contains(k) && !old.contains(k));
        if !rest.is_empty() {
            self.returning = Some((when, rest));
        }
        back.sort_by_key(|(_, _, _, ix)| *ix);
        if !back.is_empty() {
            log::info!("undo: {} icon(s) back in place", back.len());
        }
        let g = self.grid;
        for (page, k, p, ix) in &back {
            // On the page it was on (a box's: the page that box is on now), whichever is shown.
            let page = match p {
                Place::Box { box_id, .. } => deskboxes_core::pages::page_of_box(&self.layout, *box_id).unwrap_or(*page),
                Place::Grid(_) => *page,
            };
            let page = if deskboxes_core::pages::index_of(&self.layout, page).is_some() { page } else { self.layout.page };
            deskboxes_core::pages::with_page(&mut self.layout, page, |l| match p {
                Place::Grid(c) => layout::move_to_grid_at(l, &[(k.clone(), *c)], &g),
                Place::Box { box_id, tab } => {
                    if let Some(ti) = l.boxes.iter().find(|b| b.id == *box_id).and_then(|b| b.tabs.iter().position(|t| t.id == *tab)) {
                        layout::move_to_tab(l, std::slice::from_ref(k), *box_id, ti, Some(*ix));
                    }
                }
            });
        }
        back.into_iter().map(|(_, k, _, _)| k).collect()
    }

    // ---------------------------------------------------------------- rename

    /// Where the name field of icon `k` goes. A Fluent text box (rounded, an accent line under it,
    /// Windows' padding: RENAME_PAD), a little wider than the icon's cell, its text where the name
    /// is (so nothing jumps), kept on the screen (a row view: over the name, to the row's end).
    fn rename_spot(&self, k: &ItemKey) -> Option<RenameSpot> {
        let (_, cell, bx) = self.visible_cells().into_iter().find(|(x, _, _)| x == k)?;
        let m = self.metrics_of(bx);
        let (_, label) = self.item_parts(k, cell, true, &m);
        // (Scrolled out of its box.)
        if let Some(c) = bx.and_then(|id| self.box_by_id(id)).map(App::content_rect) {
            if label.y < c.y - 2.0 || label.y > c.bottom() - 8.0 {
                return None;
            }
        }
        let (pl, pt) = (RENAME_PAD.0, RENAME_PAD.1);
        let fw = if m.row() { (cell.right() - label.x + pl + 2.0).max(96.0) } else { cell.w + 2.0 * pl + 6.0 };
        let fx = (if m.row() { label.x - pl - 1.0 } else { cell.x - pl - 3.0 }).clamp(0.0, (self.size_dip.0 - fw).max(0.0));
        let (x, y) = self.to_screen(Pt { x: fx, y: label.y - pt - 1.0 });
        Some(((x, y, (fw * self.scale).round() as i32), m.row()))
    }

    /// Icon `k` scrolled into view in its box.
    fn scroll_to_item(&mut self, k: &ItemKey) {
        let Some((_, cell, Some(id))) = self.visible_cells().into_iter().find(|(x, _, _)| x == k) else { return };
        let Some((c, max)) = self.box_by_id(id).map(|b| (App::content_rect(b), self.max_scroll(b))) else { return };
        let by = if cell.y < c.y { cell.y - c.y } else { (cell.bottom() - c.bottom()).max(0.0).min(cell.y - c.y) };
        if by != 0.0 {
            let to = (self.shown_scroll(id) + by).clamp(0.0, max);
            self.scroll.insert(id, to);
            self.scroll_from.remove(&id);
        }
    }

    /// The name field stays with its icon: other files may come, go or be sorted meanwhile.
    pub fn rename_follow(&mut self) {
        let Some(r) = self.rename.as_ref().filter(|r| r.owner == self.hwnd) else { return };
        match self.rename_spot(&r.key) {
            Some(s) if s.0 == r.spot.0 => {}
            Some(s) => {
                unsafe {
                    let _ = SetWindowPos(r.frame, None, s.0.0, s.0.1, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
                }
                if let Some(r) = self.rename.as_mut() {
                    r.spot = s;
                }
            }
            // Gone (deleted meanwhile): nothing to name. Out of sight: named as typed.
            None => {
                let there = self.items.contains_key(&r.key);
                self.end_rename(there);
            }
        }
    }

    /// The icon after (before) the one being named, in the same box or on the desktop: Tab names
    /// it next, as in Explorer.
    fn rename_beside(&self, back: bool) -> Option<ItemKey> {
        let k = &self.rename.as_ref()?.key;
        let cells = self.visible_cells();
        let bx = cells.iter().find(|c| c.0 == *k)?.2;
        let v: Vec<&ItemKey> = cells.iter().filter(|c| c.2 == bx).map(|c| &c.0).filter(|k| self.items.get(*k).is_some_and(|i| i.kind != ItemKind::Virtual)).collect();
        let i = v.iter().position(|x| *x == k)?;
        let j = if back { i.checked_sub(1)? } else { i + 1 };
        v.get(j).map(|k| (*k).clone())
    }

    pub fn begin_rename(&mut self, target: RenameTarget) {
        self.end_rename(false);
        // (The name would be shown: not in privacy mode.)
        if self.names_private() {
            return;
        }
        if let RenameTarget::Box { id, tab } = target {
            // Box titles are edited in place, in the header, drawn by us (themed with the box).
            // (What is typed is the title's, not the search's any more.)
            self.blur_search();
            let Some(b) = self.box_by_id(id) else { return };
            let title = b.tabs.get(tab).map(|t| t.title.clone()).unwrap_or_default();
            self.box_edit = Some(BoxEdit {
                id,
                tab,
                ed: TextEdit::new(&title),
                caret_on: true,
                selecting: false,
                hi: None,
            });
            unsafe {
                let root = GetAncestor(self.hwnd, GA_ROOT);
                let _ = SetForegroundWindow(root);
                let _ = SetFocus(Some(self.hwnd));
            }
            self.restart_caret();
            self.invalidate();
            return;
        }
        let RenameTarget::Item(k) = target else { return };
        self.scroll_to_item(&k);
        let Some(spot) = self.rename_spot(&k) else { return };
        let Some(it) = self.items.get(&k) else { return };
        let ((x, y, w), row) = spot;
        let text = it.display_name.clone();
        // Explorer selects the name without the extension (all of it when the extension is
        // hidden: the dot in "v1.2" is then part of the name).
        let sel_end = match text.rfind('.') {
            Some(dot) if dot > 0 && !it.is_folder() && it.hidden_ext().is_none() => text[..dot].encode_utf16().count(),
            _ => text.encode_utf16().count(),
        };
        let (pl, pt) = (RENAME_PAD.0, RENAME_PAD.1);
        let dark = !self.light;
        // As long as Windows lets a name be: 255 characters, and the whole path within MAX_PATH.
        let limit = {
            let p = std::path::Path::new(&it.parsing_name);
            let parent = if it.parsing_name.starts_with("::") { None } else { p.parent().map(|d| d.to_string_lossy().encode_utf16().count()) };
            let hidden = it.hidden_ext().map_or(0, |e| e.encode_utf16().count());
            let room = parent.map(|n| 259usize.saturating_sub(n + 1)).unwrap_or(255).min(255).saturating_sub(hidden);
            room.max(text.encode_utf16().count()).max(1)
        };
        unsafe {
            let wt: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
            let s = self.scale;
            let frame = match CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_TOPMOST, w!("DeskboxesRenameFrame"), w!(""), WS_POPUP | WS_CLIPCHILDREN, x, y, w, 24, Some(self.hwnd), None, None, None) {
                Ok(f) => f,
                Err(_) => return,
            };
            // Multi-line without horizontal scrolling: long names wrap, centred, as on Explorer's desktop.
            let style = WS_CHILD | WS_VISIBLE | WINDOW_STYLE((if row { ES_LEFT } else { ES_CENTER } | ES_MULTILINE | ES_AUTOVSCROLL) as u32);
            let (ix, iy) = ((pl * s).round() as i32, (pt * s).round() as i32);
            let Ok(edit) = CreateWindowExW(WINDOW_EX_STYLE(0), w!("EDIT"), PCWSTR(wt.as_ptr()), style, ix, iy, (w - 2 * ix).max(8), 20, Some(frame), None, None, None) else {
                let _ = DestroyWindow(frame);
                return;
            };
            SendMessageW(edit, 0x00C5 /* EM_LIMITTEXT */, Some(WPARAM(limit)), Some(LPARAM(0)));
            let font = CreateFontW(
                -((self.font.1 * self.scale).round() as i32),
                0,
                0,
                0,
                400,
                0,
                0,
                0,
                DEFAULT_CHARSET,
                OUT_DEFAULT_PRECIS,
                CLIP_DEFAULT_PRECIS,
                CLEARTYPE_QUALITY,
                0,
                &windows::core::HSTRING::from(self.font.0.as_str()),
            );
            SendMessageW(edit, WM_SETFONT, Some(WPARAM(font.0 as usize)), Some(LPARAM(0)));
            // One line's height in this font.
            let line_px = {
                let dc = GetDC(Some(edit));
                let old = SelectObject(dc, font.into());
                let mut tm = TEXTMETRICW::default();
                let _ = GetTextMetricsW(dc, &mut tm);
                SelectObject(dc, old);
                ReleaseDC(Some(edit), dc);
                tm.tmHeight.max(1)
            };
            SendMessageW(edit, EM_SETMARGINS, Some(WPARAM((EC_LEFTMARGIN | EC_RIGHTMARGIN) as usize)), Some(LPARAM(0)));
            SendMessageW(edit, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(sel_end as isize)));
            let look = RenameLook::new(dark, s);
            let brush = CreateSolidBrush(COLORREF(look.bg));
            SetWindowLongPtrW(edit, GWLP_USERDATA, line_px as isize);
            RENAME_OLD_PROC.with(|o| o.set(SetWindowLongPtrW(edit, GWLP_WNDPROC, rename_proc as *const () as isize)));
            RENAME_OWNER.with(|o| o.set(self.hwnd.0 as isize));
            RENAME_LOOK.with(|l| *l.borrow_mut() = Some((look, brush)));
            RENAME_TIP.with(|t| *t.borrow_mut() = t_(self.lang, S::BadNameChars).encode_utf16().chain(std::iter::once(0)).collect());
            // Rounded as Windows 11's own text boxes, with the outline of a control.
            let corner = windows::Win32::Graphics::Dwm::DWMWCP_ROUNDSMALL;
            let _ = windows::Win32::Graphics::Dwm::DwmSetWindowAttribute(frame, windows::Win32::Graphics::Dwm::DWMWA_WINDOW_CORNER_PREFERENCE, &corner as *const _ as _, 4);
            let _ = windows::Win32::Graphics::Dwm::DwmSetWindowAttribute(frame, windows::Win32::Graphics::Dwm::DWMWA_BORDER_COLOR, &look.stroke as *const _ as _, 4);
            self.rename = Some(ItemRename { frame, edit, key: k, since: Instant::now(), font, brush, owner: self.hwnd, spot });
            fit_rename(edit, line_px);
            let _ = ShowWindow(frame, SW_SHOWNOACTIVATE);
            take_foreground(frame, edit);
        }
        // Its label under the field is not drawn meanwhile.
        self.invalidate();
    }

    fn restart_caret(&mut self) {
        if let Some(be) = self.box_edit.as_mut() {
            be.caret_on = true;
            unsafe {
                SetTimer(Some(self.msg_hwnd), T_CARET, GetCaretBlinkTime().clamp(250, 1200), None);
            }
        }
    }

    /// The in-place title field of a box tab: the whole title of a plain box, or the tab (at
    /// least 160 wide, kept inside the title).
    pub fn title_field(&self, b: &BoxModel, tab: usize) -> Rect {
        let r = self.title_area(b);
        if b.tabs.len() < 2 {
            return r;
        }
        let t = self.header_layout(b).tabs.get(tab).copied();
        // (Tabs of glass are as wide as each other: the one being named stays that.)
        if let Some(t) = t.filter(|_| self.glass_tabs(b)) {
            return t;
        }
        let t = t.unwrap_or(Rect::new(r.x, r.y, 160.0, r.h));
        let w = t.w.max(160.0).min(r.w);
        let x = t.x.min(r.right() - w).max(r.x);
        Rect::new(x, r.y, w, r.h)
    }

    /// The title being edited: its field, text layout, and the x the text starts at (centered
    /// while it fits, else scrolled so the caret stays visible).
    pub fn box_edit_layout(&self) -> Option<(Rect, TextLayout, f32)> {
        let be = self.box_edit.as_ref()?;
        let b = self.box_by_id(be.id)?;
        let field = self.title_field(b, be.tab);
        let (_, bold, line) = self.title_fonts(b);
        let l = self.gpu.label(&bold, &be.ed.string(), 10_000.0, line, 0, false).ok()?;
        let w = deskboxes_render::text_width(&l);
        let inner = field.w - 16.0;
        let x = if w <= inner && b.tabs.len() < 2 && self.look_of(b).align == "left" {
            field.x + 8.0
        } else if w <= inner {
            field.x + (field.w - w) / 2.0
        } else {
            let cx = deskboxes_render::caret_x(&l, be.ed.utf16_pos(be.ed.caret));
            field.x + 8.0 - (cx - inner + 2.0).max(0.0)
        };
        Some((field, l, x))
    }

    /// Caret index in the title being edited for a point.
    fn box_edit_pos(&self, p: Pt) -> Option<usize> {
        let (_, l, x) = self.box_edit_layout()?;
        let u = deskboxes_render::caret_at(&l, p.x - x);
        self.box_edit.as_ref().map(|be| be.ed.char_pos(u))
    }

    /// A key while a box title is edited in place; every key is ours meanwhile.
    fn box_edit_key(&mut self, vk: VIRTUAL_KEY) {
        let (ctrl, shift) = (ctrl_down(), key_down(VK_SHIFT));
        let owner = self.hwnd.0 as isize;
        let Some(be) = self.box_edit.as_mut() else { return };
        let ed = &mut be.ed;
        match vk {
            VK_RETURN => return self.end_rename(true),
            VK_ESCAPE => return self.end_rename(false),
            VK_BACK => ed.backspace(ctrl),
            VK_DELETE => ed.delete(ctrl),
            VK_LEFT => ed.left(ctrl, shift),
            VK_RIGHT => ed.right(ctrl, shift),
            VK_HOME | VK_UP => ed.move_to(0, shift),
            VK_END | VK_DOWN => {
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
                _ => return,
            },
            _ => return, // characters arrive as WM_CHAR
        }
        self.restart_caret();
        self.invalidate();
    }

    fn box_edit_char(&mut self, c: u32) {
        let Some(be) = self.box_edit.as_mut() else { return };
        if (0xD800..0xDC00).contains(&c) {
            be.hi = Some(c as u16);
            return;
        }
        let s = if (0xDC00..0xE000).contains(&c) {
            be.hi.take().map(|h| String::from_utf16_lossy(&[h, c as u16]))
        } else {
            char::from_u32(c).filter(|ch| !ch.is_control()).map(|ch| ch.to_string())
        };
        if let Some(s) = s {
            be.ed.insert(&s);
            self.restart_caret();
            self.invalidate();
        }
    }

    pub fn end_rename(&mut self, commit: bool) {
        if let Some(r) = self.rename.take() {
            let text = unsafe {
                let n = GetWindowTextLengthW(r.edit);
                let mut buf = vec![0u16; n as usize + 1];
                let got = GetWindowTextW(r.edit, &mut buf);
                // (The tip about characters a name can't have goes with it.)
                SendMessageW(r.edit, EM_HIDEBALLOONTIP, None, None);
                let _ = DestroyWindow(r.frame);
                RENAME_LOOK.with(|l| *l.borrow_mut() = None);
                let _ = DeleteObject(r.font.into());
                let _ = DeleteObject(r.brush.into());
                String::from_utf16_lossy(&buf[..got as usize])
            };
            let k = r.key;
            let new = self.items.get(&k).filter(|it| commit && it.kind != ItemKind::Virtual);
            let new = new.and_then(|it| it.renamed_to(&text).map(|n| (it.parsing_name.clone(), it.another_type(&n), n)));
            if let Some((path, other, new_name)) = new {
                // (Nothing to ask with: Windows' own rename.)
                if other && self.host.is_some() {
                    self.ask_new_type(path, new_name);
                } else {
                    let _ = self.worker.send(Req::Rename { path, new_name });
                }
            } else if self.sort_after_rename.as_ref() == Some(&k) {
                // Not renamed (Esc, or the name kept): the rules can sort it now.
                self.sort_after_rename = None;
                self.sort_created(&k);
            }
            self.invalidate();
        }
        if let Some(be) = self.box_edit.take() {
            unsafe {
                let _ = KillTimer(Some(self.msg_hwnd), T_CARET);
            }
            let text = be.ed.string().trim().to_string();
            let (id, tab) = (be.id, be.tab);
            let old = self.box_by_id(id).and_then(|b| b.tabs.get(tab)).map(|t| t.title.clone());
            if commit && !text.is_empty() && old.as_deref() != Some(text.as_str()) {
                self.change_layout(|l, _| {
                    layout::rename_tab(l, id, tab, &text);
                });
            }
            self.invalidate();
        }
    }

    /// The name typed is another file's: offer it with a number.
    fn ask_free_name(&mut self, path: String, taken: &str, free: String) {
        let l = self.lang;
        let body = t(l, S::NameTakenBody).replace("{name}", taken).replace("{free}", &free);
        let body = json!({ "kind": "confirm", "title": t(l, S::NameTakenTitle), "body": body, "ok": t(l, S::NameTakenOk), "cancel": t(l, S::Cancel) });
        self.open_dialog(crate::pages::Ask::FreeName { path, free }, body);
    }

    /// Without its extension, or with another, Windows no longer knows what opens the file: asked
    /// first, as Explorer does (one letter typed over the whole name was enough).
    fn ask_new_type(&mut self, path: String, name: String) {
        let l = self.lang;
        let was = path.rsplit('\\').next().unwrap_or("").to_string();
        let body = t(l, S::NewTypeBody).replace("{from}", &was).replace("{to}", &name);
        let body = json!({ "kind": "confirm", "title": t(l, S::NewTypeTitle), "body": body, "ok": t(l, S::NewTypeOk), "cancel": t(l, S::Cancel) });
        self.open_dialog(crate::pages::Ask::NewType { path, name }, body);
    }

    /// The answer to either: renamed so, or its name kept.
    pub fn rename_answer(&mut self, ok: bool, path: String, new_name: String) {
        if ok {
            let _ = self.worker.send(Req::Rename { path, new_name });
        } else if let Some(k) = self.sort_after_rename.take() {
            self.sort_created(&k);
        }
    }

    /// An icon made with "New", named now: where the sorting rules put new icons (gliding there).
    fn sort_created(&mut self, k: &ItemKey) {
        let one: BTreeSet<ItemKey> = std::iter::once(k.clone()).collect();
        let before = self.layout.clone();
        if self.apply_rules(Some(&one), true) {
            layout::evict_from_boxes(&mut self.layout, &self.grid);
            self.hist.record(before, &self.layout);
            self.layout_changed();
            log::info!("rules: sorted the new icon after its rename");
        }
    }

    // ---------------------------------------------------------------- input

    fn on_lbutton_down(&mut self, p: Pt, dbl: bool) {
        let first_title = self.pressed_roll_header.take();
        self.hide_tip();
        self.glass_down(p);
        if self.undo_bar_down(p) {
            return;
        }
        // A press: any let-go of this button still to be swallowed was lost (`page_button_up`).
        self.pages.swallow_up &= !1;
        if self.pill_finish(p, true) {
            self.pages.swallow_up |= 1;
            self.set_cursor(p, &self.hit_test(p));
            return;
        }
        if self.above_click_outside(p) {
            return;
        }
        if self.pill_down(p, dbl) {
            return;
        }
        // On a bottom box the second press may now be over a file or scrollbar.
        if dbl && self.settings.rollup.double_click {
            if let Some(id) = first_title.filter(|&id| menu_box(&self.hit_test(p)) == Some(id)) {
                self.toggle_box_roll_mode(id);
                self.drag = Drag::None;
                self.invalidate();
                return;
            }
        }
        if self.bar_down(p) {
            return;
        }
        if self.search_panel_down(p, dbl) {
            return;
        }
        if self.side_down(p) {
            self.invalidate();
            return;
        }
        if self.page_lbutton_down(p, dbl) {
            return;
        }
        // (A widget is used by itself: what blends into the wallpaper stays so.)
        if !self.on_a_widget(p) {
            self.desk_used();
        }
        if let Some(id) = self.folder_back_at(p) {
            self.end_rename(true);
            self.folder_back(id);
            return;
        }
        if let Some((id, which)) = self.title_btn_at(p) {
            self.end_rename(true);
            if which == 0 {
                self.toggle_roll(id);
            } else {
                self.show_menu(Hit::Header { id, tab: None, add: false }, p, false, None);
            }
            return;
        }
        if self.widget_down(p, dbl) {
            return;
        }
        self.clip_find_close();
        unsafe {
            let _ = SetFocus(Some(self.hwnd));
            SetCapture(self.hwnd);
        }
        // A click in the title field being edited moves the caret (double-click: a word).
        if self.box_edit_layout().map(|(f, _, _)| f.contains(p)).unwrap_or(false) {
            let i = self.box_edit_pos(p).unwrap_or(0);
            let shift = key_down(VK_SHIFT);
            if let Some(be) = self.box_edit.as_mut() {
                if dbl {
                    let (a, b) = be.ed.word_at(i);
                    be.ed.move_to(a, false);
                    be.ed.move_to(b, true);
                } else {
                    be.ed.move_to(i, shift);
                    be.selecting = true;
                }
            }
            self.restart_caret();
            self.invalidate();
            return;
        }
        if let Some(id) = self.az_bar_at(p) {
            self.drag = Drag::Scrub { id };
            self.az_jump(id, p.x);
            return;
        }
        let hit = self.hit_test(p);
        if let Hit::Item { in_box, .. } = &hit {
            self.item_box = *in_box;
        }
        if self.search_click(p, &hit, dbl) {
            self.drag = Drag::None;
            return;
        }
        self.end_rename(true);
        let (ctrl, shift) = (key_down(VK_CONTROL), key_down(VK_SHIFT));
        if dbl {
            if let Hit::Item { key, .. } = &hit {
                if !self.sel.is_selected(key) {
                    self.sel.select_only(key);
                }
                // A folder in a folder box opens in the box.
                if let Some((id, path)) = self.folder_to_open(key) {
                    if self.folder_open(id, &path) {
                        self.drag = Drag::None;
                        return;
                    }
                }
                let paths = self.selection_paths();
                deskboxes_shell::open_default(paths, self.hwnd.0 as isize);
                // Found what was searched for: the search is done.
                self.close_search();
            } else if let (Hit::Header { id, add: false, .. }, true) = (&hit, self.settings.rollup.double_click) {
                self.toggle_box_roll_mode(*id);
            } else if matches!(hit, Hit::Empty) && self.settings.hide.enabled() {
                let on = !self.tucked.0;
                self.set_tucked(on);
            }
            self.drag = Drag::None;
            self.invalidate();
            return;
        }
        let was_selected = matches!(&hit, Hit::Item { key, .. } if self.sel.is_selected(key));
        match &hit {
            Hit::Item { key, .. } => {
                if shift {
                    self.sel.range(key, &self.order(), ctrl);
                } else if ctrl {
                    // toggled on button up (a Ctrl-drag copies the selection)
                    self.sel.focus = Some(key.clone());
                } else if !was_selected {
                    self.sel.select_only(key);
                } else {
                    self.sel.focus = Some(key.clone());
                }
            }
            Hit::Header { id, tab, add } => {
                if self.box_by_id(*id).is_some_and(|b| self.rolls_up(b)) {
                    if !add {
                        self.pressed_roll_header = Some(*id);
                    }
                    self.reveal(*id);
                }
                if let (Some(t), false) = (tab, *add) {
                    self.set_active_tab(*id, *t);
                }
            }
            _ => {}
        }
        self.drag = Drag::Pending {
            start: p,
            hit,
            ctrl,
            shift,
            was_selected,
        };
        self.invalidate();
    }

    fn on_mouse_move(&mut self, p: Pt) -> After {
        self.glass_pull(p);
        // (On the undo bar the pointer is on nothing below it. What is dragged goes under it.)
        let free = matches!(self.drag, Drag::None) && !self.widget_held() && !self.pill_moving();
        let p = if self.undo_bar_pointer(free.then_some(p)) { Pt { x: -1.0e6, y: -1.0e6 } } else { p };
        if self.pill_drag_move(p) {
            self.set_cursor(p, &Hit::Empty);
            return After::None;
        }
        if self.field_drag(p) {
            return After::None;
        }
        self.side_move(p);
        if self.bar_move(p) {
            return After::None;
        }
        if self.widget_move(p) {
            return After::None;
        }
        self.search_hover(p);
        let fb = self.folder_back_at(p);
        if fb != self.folder_back_hover {
            self.folder_back_hover = fb;
            self.invalidate_local();
        }
        let ft = if matches!(self.drag, Drag::None) { self.folder_title_at(p) } else { None };
        if ft != self.folder_title_hover {
            self.folder_title_hover = ft;
            if self.hdr_btn.is_none() {
                self.close_tips(false, true);
            }
            if ft.is_some() {
                unsafe {
                    SetTimer(Some(self.msg_hwnd), T_BTNTIP, self.tip_wait(), None);
                }
            }
        }
        self.update_title_btn(p);
        if self.box_edit.as_ref().map(|b| b.selecting).unwrap_or(false) {
            if let Some(i) = self.box_edit_pos(p) {
                if let Some(be) = self.box_edit.as_mut() {
                    be.ed.move_to(i, true);
                }
                self.restart_caret();
                self.invalidate_local();
            }
            return After::None;
        }
        if self.page_gesture_move(p) {
            return After::None;
        }
        if matches!(self.drag, Drag::MoveBox { .. } | Drag::Items { .. }) {
            self.page_edge_over(Some(p));
        }
        let drag = std::mem::replace(&mut self.drag, Drag::None);
        // (A drag starting changes the selection, which other screens show; moving one does not.)
        let starting = matches!(drag, Drag::Pending { .. });
        let (cx, cy) = unsafe { (GetSystemMetrics(SM_CXDRAG) as f32 / self.scale, GetSystemMetrics(SM_CYDRAG) as f32 / self.scale) };
        self.drag = match drag {
            Drag::Pending {
                start,
                hit,
                ctrl,
                shift,
                was_selected,
            } => {
                if (p.x - start.x).abs() < cx && (p.y - start.y).abs() < cy {
                    Drag::Pending {
                        start,
                        hit,
                        ctrl,
                        shift,
                        was_selected,
                    }
                } else {
                    match hit {
                        Hit::Item { key, .. } => {
                            if !self.sel.is_selected(&key) {
                                if ctrl {
                                    self.sel.toggle(&key);
                                } else {
                                    self.sel.select_only(&key);
                                }
                            }
                            self.ole_fallback = plain_drag();
                            Drag::Items {
                                keys: self.selected_in_order(),
                                start,
                                cur: p,
                            }
                        }
                        Hit::Header { id, tab: Some(_), add: false } if self.locks_of(id).tabs => Drag::None,
                        Hit::Header { id, tab: Some(tab), add: false } => {
                            // (Taken, a tab is the open one, as in Windows' apps.)
                            self.set_active_tab(id, tab);
                            Drag::Tab { id, tab, start, cur: p }
                        }
                        // (Let go on it, it still adds a tab.)
                        Hit::Header { add: true, .. } => Drag::Pending { start, hit, ctrl, shift, was_selected },
                        Hit::Header { id, .. } if self.locks_of(id).position => Drag::None,
                        Hit::Header { id, .. } => {
                            let orig = self.box_by_id(id).map(|b| b.rect).unwrap_or_default();
                            self.move_start(Moved::Box(id));
                            crate::anim::set(true);
                            Drag::MoveBox { id, start, orig, cur: p }
                        }
                        Hit::Edge { id, l, t, r, b } => {
                            let orig = self.box_by_id(id).map(|b| b.rect).unwrap_or_default();
                            Drag::Resize { id, start, orig, l, t, r, b }
                        }
                        hit @ (Hit::BoxBody { .. } | Hit::Empty) => {
                            let scope = if let Hit::BoxBody { id } = hit { Some(id) } else { None };
                            let base = if ctrl || shift { self.sel.set.clone() } else { BTreeSet::new() };
                            if !(ctrl || shift) {
                                self.sel.clear();
                            }
                            Drag::Rubber {
                                start,
                                cur: p,
                                base,
                                ctrl: ctrl || shift,
                                scope,
                            }
                        }
                    }
                }
            }
            Drag::RightPending { start } => {
                if (p.x - start.x).abs() < cx && (p.y - start.y).abs() < cy {
                    Drag::RightPending { start }
                } else if !key_down(VK_RBUTTON) {
                    Drag::None
                } else {
                    // Windows' drag, as for the left button (`Drag::Items`); its end on our
                    // surface is held for the drop menu (droptarget.rs, `show_drop_menu`).
                    let keys = self.selected_in_order();
                    if keys.is_empty() {
                        Drag::None
                    } else {
                        let paths: Vec<String> = keys.iter().filter_map(|k| self.items.get(k)).map(|i| i.parsing_name.clone()).collect();
                        let ghost = self.ghost_pixels(&keys, start);
                        self.own_drag = Some((keys, start));
                        self.right_drag = true;
                        self.right_drop = None;
                        unsafe {
                            let _ = ReleaseCapture();
                        }
                        self.drag = Drag::None;
                        self.invalidate();
                        return After::OleDrag(paths, ghost);
                    }
                }
            }
            Drag::Rubber { start, base, ctrl, scope, .. } => {
                let hit = self.band_hits(Rect::from_points(start, p), scope);
                self.sel.rubber_band(&base, &hit, ctrl);
                Drag::Rubber { start, cur: p, base, ctrl, scope }
            }
            Drag::Items { keys, start, .. } => {
                // Windows' own drag and drop from the start, as on Explorer's desktop: its drag
                // image, its "Move to …" / "Open with …" captions over folders, the Recycle Bin
                // and programs, the same over other apps (the drop target below handles our
                // surface). Our own drag only if Windows' could not start, until the surface is left.
                let (sx, sy) = self.to_screen(p);
                let over = unsafe { WindowFromPoint(POINT { x: sx, y: sy }) };
                let ours = over == self.hwnd || unsafe { GetAncestor(over, GA_ROOT) } == unsafe { GetAncestor(self.hwnd, GA_ROOT) } && !self.desktop_mode;
                let host = hide::host();
                let desktop_bg = self.desktop_mode && (over == host || unsafe { GetAncestor(over, GA_ROOT) } == host);
                if !self.ole_fallback || (!ours && !desktop_bg && !plain_drag()) {
                    let paths: Vec<String> = keys.iter().filter_map(|k| self.items.get(k)).map(|i| i.parsing_name.clone()).collect();
                    let ghost = self.ghost_pixels(&keys, start);
                    self.own_drag = Some((keys.clone(), start));
                    unsafe {
                        let _ = ReleaseCapture();
                    }
                    self.drag = Drag::None;
                    self.invalidate();
                    return After::OleDrag(paths, ghost);
                }
                self.drag_hover(p);
                self.make_room(Some(p), &keys);
                Drag::Items { keys, start, cur: p }
            }
            Drag::MoveBox { id, start, orig, .. } => {
                let r = self.move_to(Moved::Box(id), orig.offset(p.x - start.x, p.y - start.y));
                if let Some(b) = self.layout.boxes.iter_mut().find(|b| b.id == id) {
                    b.rect = r;
                }
                self.update_preview();
                Drag::MoveBox { id, start, orig, cur: p }
            }
            Drag::Resize { id, start, orig, l, t, r, b } => {
                let (dx, dy) = (p.x - start.x, p.y - start.y);
                let mut n = orig;
                // This box's own cells (List and Tiles: whole columns of theirs; Details: rows, its
                // width free).
                let m = self.metrics_of(Some(id));
                let col = crate::views::snap_col(m.view);
                let (snap_w, cell_h, head) = match self.box_by_id(id) {
                    Some(bx) => (!m.row() || col.is_some(), m.cell_h, Self::content_rect(bx).y - bx.rect.y),
                    None => (true, m.cell_h, header_h()),
                };
                let cell_w = col.unwrap_or(if m.row() { self.grid.cell_w } else { m.cell_w });
                let (minw, minh) = (cell_w + 2.0 * PAD, self.box_by_id(id).map_or_else(header_h, header_of) + 40.0);
                if l {
                    let x = (orig.x + dx).min(orig.right() - minw);
                    n.w = orig.right() - x;
                    n.x = x;
                }
                if r {
                    n.w = (orig.w + dx).max(minw);
                }
                if t {
                    let y = (orig.y + dy).min(orig.bottom() - minh);
                    n.h = orig.bottom() - y;
                    n.y = y;
                }
                if b {
                    n.h = (orig.h + dy).max(minh);
                }
                // (No further than the screen's edge.)
                let k = self.room();
                let (space_w, space_h) = (if l { n.right() - k.x } else { k.right() - n.x }, if t { n.bottom() - k.y } else { k.bottom() - n.y });
                // Whole icon columns and rows (Shift, or snapping off: free size), as many as there is
                // room for.
                if self.snapping() {
                    let whole = |len: f32, space: f32| if len.round() > space { space.floor().max(1.0) } else { len.round().max(1.0) };
                    let cols = whole((n.w - 2.0 * PAD) / cell_w, (space_w - 2.0 * PAD) / cell_w + 0.01);
                    let rows = whole((n.h - head - 8.0) / cell_h, (space_h - head - 8.0) / cell_h + 0.01);
                    let w = if snap_w { cols * cell_w + 2.0 * PAD } else { n.w };
                    let h = head + rows * cell_h + 8.0;
                    if l {
                        n.x = n.right() - w;
                    }
                    if t {
                        n.y = n.bottom() - h;
                    }
                    n.w = w;
                    n.h = h;
                }
                n = n.clamp_into(&k);
                // A new size: the box glides there from where it is drawn (each column or row
                // it snaps to eases in instead of jumping).
                if let Some(bx) = self.box_by_id(id) {
                    let old = bx.rect;
                    if (old.x - n.x).abs() > 0.5 || (old.y - n.y).abs() > 0.5 || (old.w - n.w).abs() > 0.5 || (old.h - n.h).abs() > 0.5 {
                        let from = self.sized_rect(bx);
                        self.size_glide = Some((id, from, crate::beat::now()));
                        crate::anim::set(true);
                    }
                }
                if let Some(bx) = self.layout.boxes.iter_mut().find(|bx| bx.id == id) {
                    bx.rect = n;
                }
                self.update_preview();
                Drag::Resize { id, start, orig, l, t, r, b }
            }
            // The right button's band selects too (Explorer's); its menu is then for them.
            Drag::RightRubber { start, scope, .. } => {
                let hit = self.band_hits(Rect::from_points(start, p), scope);
                self.sel.rubber_band(&BTreeSet::new(), &hit, false);
                Drag::RightRubber { start, cur: p, scope }
            }
            Drag::Scrub { id } => {
                self.az_jump(id, p.x);
                Drag::Scrub { id }
            }
            // (Handled above: `bar_move`.)
            Drag::Bar { .. } | Drag::Pill { .. } => drag,
            Drag::Tab { id, tab, start, cur } => {
                let place = |a: &App, p: Pt| a.box_by_id(id).and_then(|b| a.tab_place(b, (tab, start, p)));
                if place(self, cur) != place(self, p) {
                    self.tabs_glide(id, (tab, start, cur));
                }
                // Over another box: open it if it is rolled up, so its title can take the tab.
                if let Some(d) = self.header_target(id, p) {
                    self.hover_reveal(&self.hit_test(p), true);
                    let _ = d;
                }
                Drag::Tab { id, tab, start, cur: p }
            }
            Drag::None => {
                let mut hit = self.hit_test(p);
                let revealed = self.hover_reveal(&hit, false);
                self.blend_pointer(p);
                self.page_pill_hover(p);
                self.bar_hover(Some(p));
                if revealed {
                    hit = self.hit_test(p);
                }
                let hh = match &hit {
                    Hit::Header { id, tab, add } => Some((*id, *tab, *add)),
                    _ => None,
                };
                if hh != self.hover_hdr {
                    self.set_hover_hdr(hh);
                    self.hdr_hover_t0 = Instant::now();
                    crate::anim::set(true);
                    if hh.is_some() {
                        unsafe {
                            SetTimer(Some(self.msg_hwnd), T_HDRCHECK, 250, None);
                        }
                    }
                    self.invalidate_local();
                }
                self.update_hdr_btn(p, hh);
                // (Again, on the title the pointer is on now.)
                self.update_title_btn(p);
                match hh {
                    Some((id, Some(t), false)) if self.settings.tabs.hover_switch => self.arm_tab_switch(id, t, 300),
                    _ => self.pending_tab = None,
                }
                let h = match &hit {
                    Hit::Item { key, .. } => Some(key.clone()),
                    _ => None,
                };
                if h != self.hover {
                    self.hide_item_tip();
                    unsafe {
                        match &h {
                            Some(_) if self.host.is_some() => {
                                self.hover_since = (Instant::now(), cursor_pos());
                                SetTimer(Some(self.msg_hwnd), T_HOVER, HOVER_STILL_MS, None);
                            }
                            _ => {
                                let _ = KillTimer(Some(self.msg_hwnd), T_HOVER);
                            }
                        }
                        if h.is_some() {
                            SetTimer(Some(self.msg_hwnd), T_TIP, self.tip_wait(), None);
                        }
                    }
                    self.hover = h;
                    // (Only the icons it left and came to: `App::item_parts_changed`.)
                    crate::anim::request_widgets();
                }
                if !self.tracking_leave {
                    let mut tme = TRACKMOUSEEVENT {
                        cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: self.hwnd,
                        dwHoverTime: 0,
                    };
                    self.tracking_leave = unsafe { TrackMouseEvent(&mut tme).is_ok() };
                    self.pointer_here(true);
                }
                self.set_cursor(p, &hit);
                Drag::None
            }
        };
        if starting {
            self.invalidate();
        } else if !matches!(self.drag, Drag::None) {
            self.invalidate_local();
        }
        After::None
    }

    fn set_cursor(&self, p: Pt, hit: &Hit) {
        if let Some(c) = self.pill_cursor(p) {
            unsafe {
                SetCursor(LoadCursorW(None, c).ok());
            }
            return;
        }
        let side = self.side_covers(p);
        // A folder box's back arrow and the title buttons are buttons, not the title to move; a
        // scroll bar lies on the box's resize edge.
        if self.bar_at(p).is_some() || (!side && (self.folder_back_at(p).is_some() || self.title_btn_at(p).is_some() || self.hdr_btn.is_some())) {
            unsafe {
                SetCursor(LoadCursorW(None, IDC_ARROW).ok());
            }
            return;
        }
        if !side && self.box_search_field().is_some_and(|(id, f)| f.contains(p) && menu_box(hit) == Some(id)) {
            unsafe {
                SetCursor(LoadCursorW(None, IDC_IBEAM).ok());
            }
            return;
        }
        if self.clip_find_under(p) {
            unsafe {
                SetCursor(LoadCursorW(None, IDC_IBEAM).ok());
            }
            return;
        }
        if !side && self.az_bar_at(p).is_some() {
            unsafe {
                SetCursor(LoadCursorW(None, IDC_HAND).ok());
            }
            return;
        }
        let edge = self.widget_edge_at(p).map(|(id, (l, t, r, b))| Hit::Edge { id, l, t, r, b });
        let target = edge.as_ref().unwrap_or(hit);
        let c = match target {
            Hit::Edge { l, t, r, b, .. } => match (*l || *r, *t || *b) {
                (true, true) => {
                    if (*l && *t) || (*r && *b) {
                        IDC_SIZENWSE
                    } else {
                        IDC_SIZENESW
                    }
                }
                (true, false) => IDC_SIZEWE,
                _ => IDC_SIZENS,
            },
            // The title moves the box (tabs move themselves, + adds one).
            Hit::Header { id, tab: None, add: false } if !self.locks_of(*id).position => IDC_SIZEALL,
            _ => IDC_ARROW,
        };
        unsafe {
            SetCursor(LoadCursorW(None, c).ok());
        }
    }

    fn on_lbutton_up(&mut self, p: Pt) {
        self.glass_up();
        if self.undo_bar_up(p) {
            return;
        }
        if self.field_release() {
            unsafe {
                let _ = ReleaseCapture();
            }
            return;
        }
        if self.page_button_up(false) || self.pill_moving() {
            return;
        }
        if self.pill_finish(p, false) {
            self.set_cursor(p, &self.hit_test(p));
            return;
        }
        if self.widget_up(p) {
            return;
        }
        unsafe {
            let _ = ReleaseCapture();
        }
        if let Some(be) = self.box_edit.as_mut().filter(|b| b.selecting) {
            be.selecting = false;
            return;
        }
        let drag = std::mem::replace(&mut self.drag, Drag::None);
        self.preview_loose = None;
        self.room = None;
        self.box_want = None;
        self.box_room = None;
        match drag {
            Drag::Pending { hit, ctrl, shift, .. } => match hit {
                Hit::Item { key, .. } => {
                    if ctrl && !shift {
                        self.sel.toggle(&key);
                    } else if !ctrl && !shift {
                        self.sel.select_only(&key);
                    }
                }
                Hit::Empty | Hit::BoxBody { .. } => {
                    if !ctrl {
                        self.sel.clear();
                    }
                }
                Hit::Header { id, add: true, .. } if matches!(self.hit_test(p), Hit::Header { id: over, add: true, .. } if over == id) => self.add_tab(id),
                _ => {}
            },
            Drag::Items { keys, start, cur } => self.drop_items(keys, start, cur),
            Drag::Tab { id, tab, start, cur } => self.drop_tab(id, tab, start, cur),
            Drag::MoveBox { id, cur, orig, .. } => {
                self.reveal(id);
                // Released over another box's header: combine into tabs.
                let target = if self.settings.tabs.combine && !self.locks_of(id).tabs { self.header_target(id, cur) } else { None };
                let final_rect = self.box_by_id(id).map(|b| b.rect);
                // The drag moved the box live; restore it so the change is recorded once (undo).
                if let Some(b) = self.layout.boxes.iter_mut().find(|b| b.id == id) {
                    b.rect = orig;
                }
                self.change_layout(|l, _| match target {
                    Some(dst) => {
                        layout::combine(l, id, dst);
                    }
                    None => {
                        if let Some(r) = final_rect {
                            layout::set_box_rect(l, id, r);
                        }
                    }
                });
            }
            Drag::Resize { id, orig, .. } => {
                self.reveal(id);
                let final_rect = self.box_by_id(id).map(|b| b.rect);
                if let Some(b) = self.layout.boxes.iter_mut().find(|b| b.id == id) {
                    b.rect = orig;
                }
                if let Some(r) = final_rect {
                    self.change_layout(|l, _| {
                        layout::set_box_rect(l, id, r);
                    });
                }
            }
            // (Let go away from a sidebar its bar kept out: it rolls back.)
            Drag::Bar { .. } => self.side_move(p),
            _ => {}
        }
        // (A drag that went to other pages: done.)
        self.page_dropped();
        self.page_drag_ended();
        self.invalidate();
    }

    /// Esc or a lost capture: a box being moved or resized goes back where it was.
    pub(crate) fn cancel_drag(&mut self) {
        self.cancel_pill_drag();
        match std::mem::replace(&mut self.drag, Drag::None) {
            Drag::MoveBox { id, orig, .. } | Drag::Resize { id, orig, .. } => {
                if let Some(b) = self.layout.boxes.iter_mut().find(|b| b.id == id) {
                    b.rect = orig;
                }
            }
            _ => {}
        }
        self.preview_loose = None;
        self.room = None;
        self.box_want = None;
        self.box_room = None;
        // Taken to another page: back to its own, as it was.
        if self.own_drag.is_none() {
            self.page_drag_cancelled();
            self.page_drag_ended();
        }
    }

    pub fn drop_items(&mut self, keys: Vec<ItemKey>, start: Pt, cur: Pt) {
        // Where the user drops icons is exact: no glide from where they were before the drag
        // (see `settle_dropped` for the last bit from the drag image into place).
        self.no_glide.extend(keys.iter().cloned());
        if let Some(key) = self.drop_onto_item(cur, &keys) {
            {
                // Onto a folder or program: Windows' own drop (moves or opens with).
                if let Some(t) = self.items.get(&key).map(|i| i.parsing_name.clone()) {
                    let paths: Vec<String> = keys.iter().filter_map(|k| self.items.get(k)).filter(|i| i.kind != ItemKind::Virtual).map(|i| i.parsing_name.clone()).collect();
                    if is_recycle_bin(&t) {
                        // Onto the Recycle Bin: deleted as Explorer does (Shift: permanently,
                        // with Windows' confirmation).
                        if !paths.is_empty() {
                            let _ = self.worker.send(Req::Delete { paths, recycle: !key_down(VK_SHIFT) });
                        }
                        return;
                    }
                    let paths: Vec<String> = keys.iter().filter_map(|k| self.items.get(k)).map(|i| i.parsing_name.clone()).collect();
                    let _ = self.worker.send(Req::DropOnItem {
                        target: t,
                        paths,
                        copy: key_down(VK_CONTROL),
                    });
                }
            }
            return;
        }
        // Onto a folder box: the files move into its folder (its own ones: they go where they
        // were dropped, in the order you make). Out of one, anywhere else: nothing (its files
        // are not desktop icons).
        let target = self.drop_box(cur);
        if let Some(id) = target.filter(|id| self.is_folder_box(*id)) {
            if !self.reorder_folder_box(&keys, id, cur) {
                self.drop_into_folder_box(&keys, id, key_down(VK_CONTROL));
            }
            return;
        }
        if keys.iter().any(|k| self.is_folder_item(k)) {
            log::info!("drop refused: items of a folder box");
            return;
        }
        if !self.icons_movable(&keys, target) {
            log::info!("drop refused: locked");
            return;
        }
        // Use the same geometry for the destination and the settling animation.
        // Capture it once, after rejecting drops that won't move any icons.
        let cells = self.drag_cells();
        let mut positions = HashMap::new();
        if keys.len() > 1 {
            positions.reserve(cells.len());
            for (k, r, _) in &cells {
                positions.entry(k).or_insert(*r);
            }
        }
        let position = |key: &ItemKey| {
            if positions.is_empty() {
                cells.iter().find(|(k, _, _)| k == key).map(|(_, r, _)| *r)
            } else {
                positions.get(key).copied()
            }
        };
        let let_go: Vec<_> = keys.iter()
            .filter_map(|k| position(k).map(|r| (k.clone(), Pt { x: r.x + cur.x - start.x, y: r.y + cur.y - start.y })))
            .collect();
        let room = target.and_then(|_| self.box_room_order(cur, &keys));
        let insert = if target.is_none() { self.grid_insert_at(cur, &keys) } else { None };
        match (target, room, insert) {
            (Some(id), Some((_, order)), _) => {
                // Where the others made room: before the first icon after them in that order, as
                // an index into the tab's full list (icons not on disk keep their places).
                let selected: HashSet<_> = keys.iter().collect();
                let ks: Vec<ItemKey> = order.iter().filter(|k| selected.contains(*k)).cloned().collect();
                let at = order.iter().position(|k| selected.contains(k)).unwrap_or(order.len());
                let next = order[at..].iter().find(|k| !selected.contains(*k)).cloned();
                let index = self.box_by_id(id).and_then(|b| b.active()).map(|t| next.and_then(|n| t.items.iter().position(|k| *k == n)).unwrap_or(t.items.len()));
                self.change_layout(|l, _| {
                    layout::move_to_box(l, &ks, id, index);
                });
            }
            (Some(id), None, _) => {
                // The slot under the pointer, as an index into the tab's full list (items not on
                // disk right now keep their places).
                let index = self.box_by_id(id).and_then(|b| {
                    let header = cur.y < b.rect.y + header_of(b);
                    let (i, _) = self.box_drop_slot(b, cur);
                    let tab = b.active()?;
                    (!header).then(|| {
                        tab.items
                            .iter()
                            .enumerate()
                            .filter(|(_, k)| self.items.contains_key(*k))
                            .nth(i)
                            .map(|(j, _)| j)
                            .unwrap_or(tab.items.len())
                    })
                });
                // On a tab of the title: into that tab.
                let tab = match self.hit_test(cur) {
                    Hit::Header { id: h, tab: Some(t), .. } if h == id => Some(t),
                    _ => None,
                };
                self.change_layout(|l, _| match tab {
                    Some(t) => {
                        layout::move_to_tab(l, &keys, id, t, None);
                    }
                    None => {
                        layout::move_to_box(l, &keys, id, index);
                    }
                });
            }
            (None, _, Some((at, dir))) => {
                // Onto another icon or the gap between two: in between them, in the order shown
                // (where they made room while dragged).
                let mut ks = keys;
                if ks.len() > 1 {
                    let order = self.order();
                    let rank: HashMap<_, _> = order.iter().enumerate().map(|(i, k)| (k, i)).collect();
                    ks.sort_by_key(|k| rank.get(k).copied().unwrap_or(usize::MAX));
                }
                log::info!("insert {} icon(s) at {at:?}, the others moving {dir:?}", ks.len());
                self.change_layout(|l, g| layout::insert_along(l, &ks, at, dir, g));
            }
            (None, _, None) => {
                // Loose grid: every item moves by the drag offset, so the group keeps its shape
                // (Explorer). Items not on screen (scrolled out in a box) go next to the cursor.
                let (dx, dy) = (cur.x - start.x, cur.y - start.y);
                let moves: Vec<(ItemKey, Cell)> = keys
                    .iter()
                    .map(|k| {
                        let want = match position(k) {
                            Some(r) => self.grid_cell_unclamped(Pt {
                                x: r.x + r.w / 2.0 + dx,
                                y: r.y + r.h / 2.0 + dy,
                            }),
                            None => self.grid_cell_unclamped(cur),
                        };
                        (k.clone(), want)
                    })
                    .collect();
                self.change_layout(|l, g| layout::move_to_grid_at(l, &moves, g));
            }
        }
        self.settle_dropped(&let_go);
    }

    /// Where right-dragged icons let go at `at` would go, for the drop menu: onto an item (its
    /// key), into a folder box (its id), or onto the desktop or a box (neither).
    fn drop_menu_place(&self, at: Pt, keys: &[ItemKey]) -> (Option<ItemKey>, Option<u32>) {
        if let Some(k) = self.drop_onto_item(at, keys) {
            return (Some(k), None);
        }
        (None, self.drop_box(at).filter(|id| self.is_folder_box(*id)))
    }

    /// The menu Windows shows when icons are let go after a right-drag ("Copy here", "Move
    /// here", "Create shortcuts here", "Cancel"), in our menu's look. Onto the Recycle Bin: Move
    /// here; onto a program: Open with it.
    pub fn show_drop_menu(&mut self, keys: Vec<ItemKey>, start: Pt, at: Pt) {
        let l = self.lang;
        let (onto, _) = self.drop_menu_place(at, &keys);
        let target = onto.as_ref().and_then(|k| self.items.get(k));
        let mut v = vec![];
        match target {
            Some(i) if is_recycle_bin(&i.parsing_name) => {
                v.push(json!({ "id": "dbx.rdrop:move", "text": t(l, S::DropHereMove), "glyph": "\u{E74D}" }));
            }
            Some(i) if !(i.is_folder() || i.ext.eq_ignore_ascii_case("zip") || i.parsing_name.starts_with("::")) => {
                let text = t(l, S::DropOpenWith).replace("%1", &i.display_name);
                v.push(json!({ "id": "dbx.rdrop:move", "text": text, "glyph": "\u{E8E5}" }));
            }
            _ => {
                v.push(json!({ "id": "dbx.rdrop:copy", "text": t(l, S::DropHereCopy), "glyph": "\u{E8C8}" }));
                v.push(json!({ "id": "dbx.rdrop:move", "text": t(l, S::DropHereMove), "glyph": "\u{E8DE}" }));
                v.push(json!({ "id": "dbx.rdrop:link", "text": t(l, S::DropHereLink), "glyph": "\u{E71B}" }));
            }
        }
        v.push(json!({ "separator": true }));
        v.push(json!({ "id": "dbx.rdrop:cancel", "text": t(l, S::DropHereCancel), "glyph": "\u{E711}" }));
        log::info!("right-drag of {} icon(s) let go: drop menu", keys.len());
        self.right_drop = Some((keys, start, at));
        self.pages.menu_own = Some(v);
        self.show_menu(Hit::Empty, at, false, None);
    }

    /// The entry picked in the drop menu. Move: what letting go with the left button does
    /// (`drop_items`). Copy / Create shortcuts: into the folder icon, the folder box's folder or
    /// the desktop where the icons were let go (Windows' copy engine, its shortcut names), or
    /// onto an archive or a program, its own drop with that effect.
    fn drop_menu_command(&mut self, what: &str) {
        let Some((keys, start, at)) = self.right_drop.take() else { return };
        if what == "move" {
            self.drop_items(keys, start, at);
            self.invalidate();
            return;
        }
        if what != "copy" && what != "link" {
            return;
        }
        let link = what == "link";
        let paths: Vec<String> = keys
            .iter()
            .filter_map(|k| self.items.get(k))
            .filter(|i| link || i.kind != ItemKind::Virtual)
            .map(|i| i.parsing_name.clone())
            .collect();
        if paths.is_empty() {
            return;
        }
        let (onto, fbox) = self.drop_menu_place(at, &keys);
        if let Some(t) = onto.and_then(|k| self.items.get(&k)).map(|i| i.parsing_name.clone()) {
            // Into a folder: Windows' copy engine (undoable), as a Ctrl+drop; else its drop target.
            if !link && std::path::Path::new(&t).is_dir() {
                let _ = self.worker.send(Req::DropOnItem { target: t, paths, copy: true });
            } else {
                let _ = self.worker.send(Req::DropWith { item: Some(t), folder: None, paths, link });
            }
            return;
        }
        if let Some(id) = fbox {
            let Some(folder) = self.box_by_id(id).map(|b| b.folder_now().to_string()) else { return };
            if link {
                let _ = self.worker.send(Req::DropWith { item: None, folder: Some(folder), paths, link });
            } else {
                self.drop_into_folder_box(&keys, id, true);
            }
            return;
        }
        // On the desktop (or into a box): the new icons go where they were let go.
        let bx = self.drop_box(at);
        self.await_drop(at, bx, &paths);
        let folder = self.args.desktop_dir.as_ref().map(|d| d.display().to_string());
        let _ = self.worker.send(Req::DropWith { item: None, folder, paths, link });
    }

    /// Icons just dropped glide the last bit from where they were let go (the drag image showed
    /// them there) into their places, instead of jumping; on the desktop and in boxes alike.
    fn settle_dropped(&mut self, let_go: &[(ItemKey, Pt)]) {
        if let_go.is_empty() || !crate::pages::windows_animates() {
            return;
        }
        let now = crate::beat::now();
        let cells = self.visible_cells();
        let mut any = false;
        for (k, p) in let_go {
            let Some((_, r, bx)) = cells.iter().find(|(x, _, _)| x == k) else { continue };
            // Far away (another page, scrolled out of sight) or already there: no glide.
            let (dx, dy) = (r.x - p.x, r.y - p.y);
            if dx.abs() < 0.5 && dy.abs() < 0.5 || dx.hypot(dy) > 600.0 {
                continue;
            }
            match bx {
                None => {
                    self.glide_at.insert(k.clone(), Pt { x: r.x, y: r.y });
                    self.glide.insert(k.clone(), (*p, now));
                }
                Some(id) => {
                    let Some(b) = self.box_by_id(*id) else { continue };
                    let c = Self::content_rect(b);
                    let s = self.shown_scroll(*id);
                    self.glide_boxes.insert(*id);
                    self.box_glide_at.insert(k.clone(), Pt { x: r.x - c.x, y: r.y - c.y + s });
                    self.box_glide.insert(k.clone(), (Pt { x: p.x - c.x, y: p.y - c.y + s }, now));
                }
            }
            any = true;
        }
        if any {
            self.invalidate();
        }
    }

    pub(crate) fn side_menu_pending(&self) -> bool {
        matches!(self.right_menu, Some(RightMenu::Sidebar))
    }

    fn open_right_menu(&mut self, menu: RightMenu, p: Pt) {
        match menu {
            RightMenu::Search => self.pill_menu(p),
            RightMenu::Sidebar => self.side_menu(p),
            RightMenu::Pages => self.show_pages_menu(p),
            RightMenu::Widget(id) => self.widget_menu(id, p),
            RightMenu::Surface(hit) => self.surface_menu(hit, p, None),
        }
    }

    fn surface_menu(&mut self, hit: Hit, p: Pt, rect: Option<Rect>) {
        if let Hit::Item { in_box, .. } = &hit {
            self.item_box = *in_box;
        }
        self.invalidate();
        self.show_menu(hit, p, false, rect);
    }

    fn on_rbutton_down(&mut self, p: Pt) {
        self.hide_tip();
        // Another window may have received the previous release.
        self.pages.swallow_up &= !2;
        self.right_menu = None;
        if matches!(self.drag, Drag::Pill { .. }) || self.above_click_outside(p) {
            return;
        }
        let mode = self.settings.extras.right_click;
        let mut drag = None;
        let menu = if self.on_field(p) {
            RightMenu::Search
        } else if self.side_menu_at(p) {
            RightMenu::Sidebar
        } else if self.page_pill_rect().is_some_and(|r| r.contains(p)) {
            RightMenu::Pages
        } else if self.page_rbutton_down(p) {
            return;
        } else if self.on_pill(p) || self.box_search_field().is_some_and(|(id, f)| f.contains(p) && self.drop_box(p) == Some(id)) {
            RightMenu::Surface(self.hit_test(p))
        } else if let Some(id) = self.widget_menu_at(p) {
            RightMenu::Widget(id)
        } else {
            self.end_rename(true);
            let hit = self.hit_test(p);
            drag = match &hit {
                Hit::Item { key, .. } => {
                    if !self.sel.is_selected(key) {
                        self.sel.select_only(key);
                    } else {
                        self.sel.focus = Some(key.clone());
                    }
                    // Auto checks the whole selection, including results in other boxes.
                    let movable = match mode {
                        RightClick::Auto if self.sel.set.len() == 1 => self.icons_movable(std::slice::from_ref(key), None),
                        RightClick::Auto => self.icons_movable(&self.selected_in_order(), None),
                        _ => true,
                    };
                    movable.then_some(Drag::RightPending { start: p })
                }
                Hit::Empty | Hit::BoxBody { .. } => {
                    // Even when icons are locked, dragging a band can select them.
                    self.sel.clear();
                    let scope = if let Hit::BoxBody { id } = &hit { Some(*id) } else { None };
                    Some(Drag::RightRubber { start: p, cur: p, scope })
                }
                Hit::Header { .. } | Hit::Edge { .. } => None,
            };
            RightMenu::Surface(hit)
        };
        if mode.opens_on_press(drag.is_some()) {
            self.open_right_menu(menu, p);
        } else if let Some(drag) = drag {
            if let RightMenu::Surface(hit @ Hit::Item { .. }) = &menu {
                self.prefetch(hit);
            }
            unsafe {
                SetCapture(self.hwnd);
            }
            self.drag = drag;
            self.invalidate();
        } else {
            self.right_menu = Some(menu);
        }
    }

    fn on_rbutton_up(&mut self, p: Pt) {
        let pending = self.right_menu.take();
        if self.page_button_up(true) {
            return;
        }
        if let Some(menu) = pending {
            self.open_right_menu(menu, p);
            return;
        }
        // Opening on press never armed a drag. Its release may arrive here or in the menu.
        if !matches!(self.drag, Drag::RightPending { .. } | Drag::RightRubber { .. }) {
            return;
        }
        let drag = std::mem::replace(&mut self.drag, Drag::None);
        unsafe {
            let _ = ReleaseCapture();
        }
        let mut hit = self.hit_test(p);
        let new_rect = match drag {
            Drag::RightRubber { start, cur, scope } => {
                // Icons the band selected: their menu (Explorer's). None: the menu of where it
                // started: the box's, or the desktop's with "Create box here" the band's size.
                if let Some(k) = self.selected_in_order().first().cloned() {
                    self.sel.focus = Some(k.clone());
                    hit = Hit::Item { key: k, in_box: scope };
                    None
                } else if let Some(id) = scope {
                    hit = Hit::BoxBody { id };
                    None
                } else {
                    let r = Rect::from_points(start, cur);
                    (r.w > self.grid.cell_w && r.h > header_h()).then_some(r)
                }
            }
            _ => None,
        };
        self.surface_menu(hit, p, new_rect);
    }

    pub(crate) fn on_wheel(&mut self, p: Pt, delta: i16, ctrl: bool) {
        self.hide_tip();
        if self.search_panel_wheel(p, delta) {
            return;
        }
        // Alt+wheel: the pages.
        if self.page_wheel(delta) {
            return;
        }
        // (Over the sidebar: it scrolls, whatever is under the pointer in it.)
        if self.side_wheel(p, delta, ctrl) {
            return;
        }
        if !ctrl && self.widget_wheel(p, delta, false) {
            return;
        }
        // Ctrl + wheel over a box: that box's view and icon size, a step per notch (as in a File
        // Explorer window). Elsewhere: the desktop's icon size (small, medium, large).
        if ctrl && self.settings.extras.ctrl_wheel_size && delta != 0 {
            if let Some(id) = self.drop_box(p) {
                self.wheel_box_view(id, delta);
                return;
            }
            const SIZES: [u32; 3] = [16, 32, 48];
            let cur = self.icon_dip.round() as u32;
            let i = SIZES.iter().enumerate().min_by_key(|(_, s)| s.abs_diff(cur)).map(|(i, _)| i).unwrap_or(1);
            let j = if delta > 0 { (i + 1).min(SIZES.len() - 1) } else { i.saturating_sub(1) };
            self.set_icon_size(SIZES[j]);
            return;
        }
        if let Hit::BoxBody { id } | Hit::Item { in_box: Some(id), .. } = self.hit_test(p) {
            let Some(b) = self.box_by_id(id) else { return };
            let max = self.max_scroll(b);
            let s = self.scroll.get(&id).copied().unwrap_or(0.0);
            // A row a notch (three rows of a list), as Explorer scrolls.
            let m = self.metrics(Some(b));
            let step = if m.row() { m.cell_h * 3.0 } else { m.cell_h };
            self.scroll_to(id, (s - delta as f32 / 120.0 * step).clamp(0.0, max));
            self.az_after_scroll(id);
        }
    }

    fn focus_cell(&self) -> Option<(ItemKey, Rect)> {
        let f = self.sel.focus.clone()?;
        self.visible_cells().into_iter().find(|(k, _, _)| *k == f).map(|(k, r, _)| (k, r))
    }

    fn on_key(&mut self, vk: VIRTUAL_KEY) -> bool {
        let (ctrl, shift) = (ctrl_down(), key_down(VK_SHIFT));
        if ctrl && vk.0 == b'F' as u16 {
            self.open_search(None);
            return true;
        }
        if vk == VK_ESCAPE && !self.search_query().trim().is_empty() {
            self.close_search();
            return true;
        }
        let order = self.order();
        match vk {
            VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN => {
                let cells = self.visible_cells();
                let next = match self.focus_cell() {
                    None => cells.first().map(|(k, _, _)| k.clone()),
                    Some((fk, fr)) => {
                        let (fx, fy) = (fr.x + fr.w / 2.0, fr.y + fr.h / 2.0);
                        cells
                            .iter()
                            .filter(|(k, _, _)| *k != fk)
                            .filter_map(|(k, r, _)| {
                                let (dx, dy) = (r.x + r.w / 2.0 - fx, r.y + r.h / 2.0 - fy);
                                let (main, side) = match vk {
                                    VK_LEFT => (-dx, dy),
                                    VK_RIGHT => (dx, dy),
                                    VK_UP => (-dy, dx),
                                    _ => (dy, dx),
                                };
                                (main > 1.0 && side.abs() < main * 2.0).then(|| (main + side.abs() * 3.0, k.clone()))
                            })
                            .min_by(|a, b| a.0.total_cmp(&b.0))
                            .map(|x| x.1)
                    }
                };
                if let Some(k) = next {
                    if shift {
                        self.sel.range(&k, &order, ctrl);
                    } else if ctrl {
                        self.sel.focus = Some(k);
                    } else {
                        self.sel.select_only(&k);
                    }
                }
            }
            // Tab, Shift+Tab, F6: the first icon of the next (previous) box, the desktop's own
            // icons first, then the boxes as they read, top to bottom.
            VK_TAB | VK_F6 => {
                let cells = self.visible_cells();
                let mut boxes: Vec<&BoxModel> = self.layout.boxes.iter().collect();
                boxes.sort_by(|a, b| (a.rect.y, a.rect.x).partial_cmp(&(b.rect.y, b.rect.x)).unwrap_or(std::cmp::Ordering::Equal));
                let mut groups: Vec<Option<u32>> = std::iter::once(None).chain(boxes.iter().map(|b| Some(b.id))).collect();
                groups.retain(|g| cells.iter().any(|c| c.2 == *g));
                if groups.is_empty() {
                    return true;
                }
                let cur = self.focus_cell().and_then(|(k, _)| cells.iter().find(|c| c.0 == k).map(|c| c.2));
                let n = groups.len();
                let j = match cur.and_then(|c| groups.iter().position(|g| *g == c)) {
                    None => 0,
                    Some(i) if shift => (i + n - 1) % n,
                    Some(i) => (i + 1) % n,
                };
                if let Some(k) = cells.iter().find(|c| c.2 == groups[j]).map(|c| c.0.clone()) {
                    self.sel.select_only(&k);
                }
            }
            VK_HOME | VK_END => {
                let k = if vk == VK_HOME { order.first() } else { order.last() }.cloned();
                if let Some(k) = k {
                    self.sel.select_only(&k);
                }
            }
            VK_SPACE if ctrl => {
                if let Some(f) = self.sel.focus.clone() {
                    self.sel.toggle(&f);
                }
            }
            VK_SPACE => return self.peek_toggle(),
            VK_RETURN => {
                let one = (self.sel.set.len() == 1).then(|| self.sel.set.iter().next().cloned()).flatten();
                match one.and_then(|k| self.folder_to_open(&k)) {
                    Some((id, path)) if self.folder_open(id, &path) => {}
                    _ => deskboxes_shell::open_default(self.selection_paths(), self.hwnd.0 as isize),
                }
            }
            VK_BACK => {
                // Back in the folder box with the focus (or under the pointer).
                let id = self
                    .sel
                    .focus
                    .as_ref()
                    .and_then(|k| self.layout.boxes.iter().find(|b| b.is_folder() && b.contains(k).is_some()).map(|b| b.id))
                    .or_else(|| self.drop_box(self.cursor_dip()).filter(|id| self.is_folder_box(*id)));
                match id {
                    Some(id) => self.folder_back(id),
                    None => return false,
                }
            }
            VK_F2 => {
                if let Some(f) = self.sel.focus.clone().filter(|f| self.sel.is_selected(f)) {
                    self.begin_rename(RenameTarget::Item(f));
                }
            }
            VK_F5 => {
                let _ = self.worker.send(Req::Scan);
            }
            VK_F12 if ctrl && shift => {
                self.diag = !self.diag;
            }
            VK_DELETE => self.delete_selection(!shift),
            _ if ctrl => match vk.0 as u8 {
                b'A' => {
                    self.sel.set = order.iter().cloned().collect();
                }
                b'Z' => self.undo(),
                b'Y' => self.redo(),
                b'C' | b'X' => self.copy_items(self.selection_paths(), vk.0 as u8 == b'X'),
                b'V' => {
                    let at = self.focus_cell().map(|(_, r)| Pt { x: r.x, y: r.bottom() }).unwrap_or(Pt {
                        x: self.work.x + 10.0,
                        y: self.work.y + 10.0,
                    });
                    // Where one is working: the box with the focus, or the desktop.
                    let bx = self.sel.focus.as_ref().and_then(|k| self.layout.boxes.iter().find(|b| b.contains(k).is_some())).map(|b| b.id);
                    let hit = bx.map_or(Hit::Empty, |id| Hit::BoxBody { id });
                    self.on_command("paste", Some(MenuCtx { at, hit, new_rect: None }));
                }
                _ => return false,
            },
            _ => return false,
        }
        self.desk_used();
        self.invalidate();
        true
    }

    // ---------------------------------------------------------------- lifecycle

    fn on_explorer_restart(&mut self) {
        if !self.desktop_mode {
            return;
        }
        // Its first taskbar (Deskboxes came up before it), or the main screen has another scale:
        // the desktop our window is in is still there.
        let now = hide::host();
        if !now.is_invalid() && unsafe { IsWindow(Some(self.hwnd)).as_bool() && GetParent(self.hwnd).is_ok_and(|p| p == now) } {
            log::info!("TaskbarCreated: the same desktop");
            self.over_icons();
            self.on_display_change();
            return;
        }
        self.live_soon(1000);
        log::info!("TaskbarCreated: Explorer restarted; recreating the surface");
        self.set_above(false);
        self.front_forget();
        // (A dialog over the old desktop went with it, unanswered: the next one may come.)
        if let Some((_, ask)) = self.pages.dialog.take() {
            log::info!("dialog {ask:?} closed with Explorer");
        }
        // (A frame drawn while the desktop was gone found no live glass: tried again on the new windows.)
        self.live.windows_anew(self.gpu.software);
        self.watch_keys();
        if self.multi_screen() || !self.screens.is_empty() {
            let ms = self.find_monitors();
            if !ms.is_empty() {
                // (None made: the old windows went with Explorer.)
                if !self.rebuild_screens(ms) {
                    log::error!("no frame after the Explorer restart: restoring icons, exiting for a restart");
                    hide::restore();
                    unsafe { PostQuitMessage(4) };
                }
                return;
            }
        }
        unsafe {
            if IsWindow(Some(self.hwnd)).as_bool() {
                let _ = DestroyWindow(self.hwnd);
            }
            let (mon, _) = primary_monitor();
            match create_surface_window(true, mon, None) {
                Ok((h, o)) => {
                    self.hwnd = h;
                    self.origin_px = o;
                    let (w, hh) = ((mon.right - mon.left) as u32, (mon.bottom - mon.top) as u32);
                    self.surf = Surface::new(&self.gpu, h, w, hh, self.over_wallpaper).map_err(|e| log::error!("surface: {e}")).ok();
                    let _ = windows::Win32::System::Ole::RegisterDragDrop(h, &crate::droptarget::DropTarget::create(h));
                    self.draw();
                    if self.all_frames_ready() {
                        if !self.args.no_hide && (self.scanned_once || self.stats.snapshot_items > 0) {
                            hide::set_hidden(true);
                        }
                    } else {
                        // Nothing on screen to show the icons: Explorer's own stay, and the
                        // watchdog starts a fresh core (a nonzero exit is a crash to it).
                        log::error!("no frame after the Explorer restart: restoring icons, exiting for a restart");
                        hide::restore();
                        PostQuitMessage(4);
                    }
                }
                Err(e) => {
                    log::error!("cannot recreate the surface after an Explorer restart: {e}; restoring icons, exiting for a restart");
                    hide::restore();
                    PostQuitMessage(4);
                }
            }
        }
    }

    /// Apply only the latest copied display state, and coalesce clock/resume refreshes.
    fn apply_system_changes(&mut self) {
        let changes = events::take_system_changes();
        if changes.clock_changed {
            crate::widgets::data::reset_tz();
        }
        if changes.check_energy {
            let plain = plain_glass();
            if std::mem::replace(&mut self.glass_plain, plain) != plain {
                self.invalidate();
            }
        }
        if let Some(off) = changes.display_off {
            crate::anim::on_display_power(off);
            if off {
                unsafe { let _ = KillTimer(Some(self.msg_hwnd), crate::screens::T_GRID_METRICS); }
                self.gpu.trim();
            }
        }
        if changes.resumed || changes.display_off == Some(false) {
            self.grid_metrics_soon(250);
            self.draw_all_again();
        }
        if changes.clock_changed || changes.resumed {
            self.widget_tick();
        } else if changes.display_off.is_some() {
            self.widgets_look();
        }
    }

    /// Another window came to the front.
    /// - The desktop itself: after "Show desktop", Windows can put the desktop window above the
    ///   taskbar when it gets the front back from a window that closed (our menu), and the
    ///   taskbar stays hidden until Start is opened (seen 2026-11-20). Put the taskbar back on top.
    /// - Another app: the desktop's selection goes, as the user asked.
    pub fn on_foreground(&mut self, fg: HWND) {
        let class = unsafe {
            let mut b = [0u16; 64];
            let n = GetClassNameW(fg, &mut b) as usize;
            String::from_utf16_lossy(&b[..n])
        };
        let desktop = matches!(class.as_str(), "Progman" | "WorkerW");
        if desktop && self.desktop_mode && unsafe { GetForegroundWindow() } == fg {
            if self.above_drag.is_none() {
                self.set_above(false);
            }
            // Correct the ordering before refreshing widgets or the live wallpaper.
            self.check_taskbar();
            // Let Explorer finish rearranging its children before checking their order.
            self.live_soon(100);
            // After Show Desktop the compositor may still show an old picture. Repaint all
            // screens once, including the boxes and sidebar that a clock tick would skip.
            self.draw_all_again();
            self.keys_soon();
        } else {
            self.live_foreground();
        }
        // (It may have covered, or uncovered, what moves.)
        self.widgets_look();
        self.watch_again();
        if desktop || fg.0.is_null() {
            return;
        }
        let mut pid = 0u32;
        unsafe {
            GetWindowThreadProcessId(fg, Some(&mut pid));
        }
        let ours = pid == std::process::id() || self.host_child.as_ref().map(|c| c.id() == pid).unwrap_or(false);
        if !ours && (self.menu_wait.is_some() || self.menu_replay.is_some()) && unsafe { GetForegroundWindow() } == fg {
            self.cancel_menu();
        }
        // The taskbar, Start, search, the tray, task switching: not "another app".
        let shell = matches!(
            class.as_str(),
            "Shell_TrayWnd" | "Shell_SecondaryTrayWnd" | "NotifyIconOverflowWindow" | "TopLevelWindowForOverflowXamlIsland" | "XamlExplorerHostIslandWindow" | "Windows.UI.Core.CoreWindow" | "ForegroundStaging" | "MultitaskingViewFrame" | "TaskSwitcherWnd" | "XamlExplorerHostIslandWindow_WASDK"
        );
        if ours || shell || !matches!(self.drag, Drag::None) {
            return;
        }
        // Every search ends with it. (Not one opened since then.)
        if unsafe { GetForegroundWindow() != GetAncestor(self.hwnd, GA_ROOT) } {
            self.close_search();
            self.clip_find_close();
        }
        if self.sel.set.is_empty() {
            return;
        }
        self.sel.set.clear();
        self.invalidate();
    }

    /// `take_keys` when Explorer's icons get the keyboard, too.
    pub fn watch_keys(&mut self) {
        if self.desktop_mode && !self.args.no_hide {
            events::watch_keys(unsafe { GetAncestor(hide::host(), GA_ROOT) });
            // (They have it from the start, and nothing tells of that, nor when the desktop first comes to the front.)
            self.keys_tries = 600;
            unsafe {
                let _ = SetTimer(Some(self.msg_hwnd), T_KEYS, 1000, None);
            }
        }
    }

    /// After the start once a second until it is with ours, ten minutes at most.
    fn keys_due(&mut self) {
        self.keys_tries = if self.take_keys() { 0 } else { self.keys_tries.saturating_sub(1) };
        if self.keys_tries > 0 {
            unsafe {
                let _ = SetTimer(Some(self.msg_hwnd), T_KEYS, 1000, None);
            }
        }
    }

    /// `take_keys` now and a little later: Explorer can give the keyboard to its icons twice, and tells of it once.
    fn keys_soon(&self) {
        self.take_keys();
        unsafe {
            let _ = SetTimer(Some(self.msg_hwnd), T_KEYS, 200, None);
        }
    }

    /// The desktop is in front without a click on it (Start closed, Win+D): Explorer gives the keyboard to its own
    /// icons, which are hidden. It comes to ours, so that arrows, Delete and typing to search work.
    /// Whether it is with ours now.
    fn take_keys(&self) -> bool {
        if !self.desktop_mode || self.args.no_hide || self.above.is_some() || self.menu.is_some() || self.rename.is_some() {
            return false;
        }
        unsafe {
            // Our surface is a child of Explorer's desktop. Avoid searching all WorkerW
            // windows on every focus notification from any Explorer window.
            let desk = GetAncestor(self.hwnd, GA_ROOT);
            if desk.is_invalid() || GetForegroundWindow() != desk {
                return false;
            }
            let mut info = GUITHREADINFO { cbSize: std::mem::size_of::<GUITHREADINFO>() as u32, ..Default::default() };
            let mut explorer = 0u32;
            let thread = GetWindowThreadProcessId(desk, Some(&mut explorer));
            if GetGUIThreadInfo(thread, &mut info).is_err() || info.flags.contains(GUI_INMENUMODE) {
                return false;
            }
            let mut of = 0u32;
            GetWindowThreadProcessId(info.hwndFocus, Some(&mut of));
            let theirs = info.hwndFocus.is_invalid() || of == explorer;
            !theirs || windows::Win32::UI::Input::KeyboardAndMouse::SetFocus(Some(self.hwnd)).is_ok()
        }
    }

    fn check_taskbar(&self) {
        keep_taskbar_on_top();
        unsafe {
            let _ = SetTimer(Some(self.msg_hwnd), T_TASKBAR, 300, None);
        }
    }

    /// At session end: if the autostart would not bring Deskboxes back, show the native icons
    /// now so the next logon is never an empty desktop (ARCHITECTURE §5).
    fn on_query_end_session(&mut self) {
        if !self.desktop_mode || self.args.no_hide {
            return;
        }
        let intact = autostart::intact();
        log::info!("session end: autostart intact={intact} ({:?})", autostart::target());
        if !intact {
            hide::restore();
        }
    }

    /// The session is ending (WM_ENDSESSION): everything saved, and Explorer's icons left hidden
    /// when Deskboxes starts again at sign-in (so Explorer never shows them first), or shown
    /// when it would not (`on_query_end_session`).
    fn on_end_session(&mut self) {
        let back = self.desktop_mode && !self.args.no_hide && autostart::intact();
        log::info!("session ends: saving; Explorer's icons {}", if back { "stay hidden" } else { "shown" });
        if back {
            // (If HKCU stays loaded across sign-out, a stale volatile flag must not defeat --after.)
            autostart::forget_came_up();
        }
        self.keep_hidden = back;
        self.shutdown();
    }

    pub fn shutdown(&mut self) {
        if self.quitting {
            return;
        }
        self.widget_edit_close(true);
        // (Our other windows ask for the app as they go: while it is still there.)
        (self.quick, self.peek) = (None, None);
        self.set_above(false);
        self.live_stop();
        // (Closed while COM is still up: at the very end it would never be.)
        self.front_forget();
        crate::seen::unwatch_display();
        deskboxes_shell::icons::unwatch_types(std::mem::take(&mut self.types_watch));
        self.quitting = true;
        if self.desktop_mode && self.args.desktop_dir.is_none() {
            // (Explorer then makes no more menus of ours; registered again at the next start.)
            nilesoft::unregister();
        }
        crate::anim::stop();
        crate::widgets::media::watch(false);
        self.stop_widget_services();
        self.end_rename(false);
        self.flush_settings();
        self.save();
        // The layout and the snapshot are written on a thread of their own: finished before the
        // process goes.
        if let Err(e) = crate::saver::flush_result(std::time::Duration::from_secs(15)) {
            log::error!("quit: could not finish saving: {e}");
        }
        if let Some(h) = &self.host {
            let _ = h.send("quit", json!({}));
        }
        if let Some(mut c) = self.host_child.take() {
            let _ = c.wait_timeout_ms(1500);
        }
        if self.desktop_mode && !self.args.no_hide && self.keep_hidden {
            log::info!("exit: Explorer's icons stay hidden (Deskboxes starts again)");
        } else if self.desktop_mode && !self.args.no_hide {
            let s = hide::restore();
            log::info!("exit: native icons restored {s:?}");
        }
        self.write_stats();
        log::info!("exit");
    }

    /// Explorer's icons have come back (something else turned them on): they would show through the
    /// desktop, under ours.
    pub fn hide_if_shown(&mut self) {
        if !self.desktop_mode || self.args.no_hide || self.quitting || self.hide_after_scan || self.hide_tries > 0 || !self.scanned_once || !self.all_frames_ready() {
            return;
        }
        if unsafe { IsWindowVisible(hide::listview()).as_bool() } {
            log::info!("Explorer's icons are on screen again: hidden");
            let s = hide::set_hidden(true);
            self.hide_again_if(&s);
        }
    }

    /// Explorer's icons not hidden yet (its desktop view was not there): tried again each second,
    /// for half a minute.
    pub(crate) fn hide_again_if(&mut self, s: &hide::IconState) {
        if s.view_hidden == Some(true) {
            self.hide_tries = 0;
            return;
        }
        if self.hide_tries == 0 {
            self.hide_tries = 30;
        }
        self.hide_tries -= 1;
        if self.hide_tries > 0 {
            unsafe {
                SetTimer(Some(self.msg_hwnd), T_HIDE_RETRY, 1000, None);
            }
        } else {
            log::warn!("Explorer's icons could not be hidden: {s:?}");
        }
    }

    fn write_stats(&mut self) {
        (self.stats.private_mb, self.stats.working_set_mb) = mem_mb();
        fn pct4(v: &[f32]) -> (f64, f64, f64, f64) {
            if v.is_empty() {
                return (0.0, 0.0, 0.0, 0.0);
            }
            let mut v = v.to_vec();
            v.sort_by(|a, b| a.total_cmp(b));
            let q = |p: f64| v[((v.len() - 1) as f64 * p).round() as usize] as f64;
            (q(0.5), q(0.95), q(0.99), q(1.0))
        }
        fn pct(v: &[f32]) -> (f64, f64, f64) {
            let (a, b, _, d) = pct4(v);
            (a, b, d)
        }
        self.stats.screens = self.screens.len().max(1);
        self.stats.frame_count = self.frame_times.len();
        (self.stats.frame_ms_p50, self.stats.frame_ms_p95, self.stats.frame_ms_p99, self.stats.frame_ms_max) = pct4(&self.frame_times);
        self.stats.input_count = self.input_times.len();
        (self.stats.input_ms_p50, self.stats.input_ms_p95, self.stats.input_ms_p99, self.stats.input_ms_max) = pct4(&self.input_times);
        self.stats.draw_count = self.draw_times.len();
        (self.stats.draw_ms_p50, self.stats.draw_ms_p95, self.stats.draw_ms_max) = pct(&self.draw_times);
        self.stats.drag_frames = self.drag_draw_times.len();
        (self.stats.drag_draw_ms_p50, self.stats.drag_draw_ms_p95, self.stats.drag_draw_ms_max) = pct(&self.drag_draw_times);
        (self.stats.drag_interval_ms_p50, self.stats.drag_interval_ms_p95, self.stats.drag_interval_ms_max) = pct(&self.drag_intervals);
        log::info!("stats {}", serde_json::to_string(&self.stats).unwrap_or_default());
        if let Some(p) = &self.args.stats_out {
            let _ = std::fs::write(p, serde_json::to_string_pretty(&self.stats).unwrap_or_default());
        }
    }
}

/// A file's name as a drop's files are known by (`App::await_drop`): lowercase, no extension.
fn drop_stem(path: &str) -> String {
    let name = path.trim_end_matches('\\').rsplit('\\').next().unwrap_or("").to_lowercase();
    match name.rfind('.') {
        Some(i) if i > 0 => name[..i].to_string(),
        _ => name,
    }
}

fn drop_names(paths: &[String]) -> Vec<String> {
    paths.iter().map(|p| drop_stem(p)).filter(|n| !n.is_empty()).collect()
}

/// Is the file at `path` one of the files `names` just dropped, or Windows' copy of or shortcut to one?
fn dropped_name(path: &str, names: &[String]) -> bool {
    let stem = drop_stem(path);
    names.iter().any(|n| stem.strip_prefix(n.as_str()).is_some_and(|rest| rest.is_empty() || rest.starts_with([' ', '.'])))
}

#[cfg(test)]
mod drop_name_tests {
    use super::*;

    #[test]
    fn a_drop_takes_only_its_own_files() {
        let names = vec![drop_stem(r"C:\Users\x\Report.docx"), drop_stem(r"D:\Photos\")];
        assert_eq!(names, ["report", "photos"]);
        for ours in [r"C:\d\Report.docx", r"C:\d\Report - Copy.docx", r"C:\d\Report (2).docx", r"C:\d\Report.docx - Shortcut.lnk", r"C:\d\Photos"] {
            assert!(dropped_name(ours, &names), "{ours}");
        }
        for other in [r"C:\d\setup.exe", r"C:\d\Reporter.txt", r"C:\d\My report.docx"] {
            assert!(!dropped_name(other, &names), "{other}");
        }
    }
}

trait WaitTimeout {
    fn wait_timeout_ms(&mut self, ms: u64) -> bool;
}
impl WaitTimeout for std::process::Child {
    fn wait_timeout_ms(&mut self, ms: u64) -> bool {
        let end = Instant::now() + std::time::Duration::from_millis(ms);
        while Instant::now() < end {
            if let Ok(Some(_)) = self.try_wait() {
                return true;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let _ = self.kill();
        false
    }
}

extern "system" fn wndproc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        let asked = crate::anim::requests();
        let r = dispatch(h, m, w, l);
        // An input that changed nothing on screen: not timed (else the next frame, for anything,
        // would count the wait since).
        if crate::anim::requests() == asked && matches!(m, WM_MOUSEMOVE | WM_LBUTTONDOWN | WM_LBUTTONUP | WM_RBUTTONDOWN | WM_RBUTTONUP | WM_MOUSEWHEEL | WM_KEYDOWN | WM_CHAR) {
            with(|app| {
                if app.input_at.is_some_and(|(_, n)| n == asked) {
                    app.input_at = None;
                }
            });
        }
        match r {
            Some(Some(v)) => v,
            _ => DefWindowProcW(h, m, w, l),
        }
    }
}

/// `None` = App busy (re-entered) or unhandled → DefWindowProc.
unsafe fn dispatch(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> Option<Option<LRESULT>> {
    // A native editor frame can arrive inside a modal loop, while App is borrowed.
    let _frame = (m == WM_APP_DRAW).then(crate::beat::frame);
    if events::is_system_notification(m, w) {
        // Snapshot the synchronous notification before attempting to borrow App. No raw
        // lParam is allowed to outlive this callback. The ordinary defer/resume path
        // delivers it after a nested loop releases the borrow.
        events::defer(m, w, l);
        return with(|app| {
            app.apply_system_changes();
            None
        });
    }
    if m == WM_APP_DRAW && w.0 == crate::anim::EDITOR {
        if crate::anim::take_editor_frame() {
            crate::widgets::widget_edit_frame();
        }
        return Some(Some(LRESULT(0)));
    }
    if m == WM_APP_DRAW && w.0 == crate::anim::PANE {
        if crate::anim::take_pane_frame() {
            with(|app| app.panes_frame());
        }
        return Some(Some(LRESULT(0)));
    }
    // (Windows calls the window for this, at any time: the App may be borrowed. An installer tells
    // several times on end: looked at once it is quiet.)
    if m == crate::events::WM_APP_TYPES {
        deskboxes_shell::icons::types_told(w.0, l.0);
        SetTimer(Some(h), T_TYPES, 1500, None);
        return Some(Some(LRESULT(0)));
    }
    // The folder picker for a folder box: modal, so outside the App's borrow (our windows keep
    // drawing and answering meanwhile).
    if m == crate::events::WM_APP_PICKFOLDER && w.0 == 2 {
        let req = with(|app| app.wid.pick.take().map(|id| (id, app.hwnd, deskboxes_i18n::t(app.lang, deskboxes_i18n::S::WChooseAFolderWithPictures).to_string(), app.widget_pick_start(id)))).flatten();
        if let Some((id, owner, title, start)) = req {
            if let Some(p) = crate::folderbox::pick_folder(owner, &title, &start) {
                with(|app| app.widget_folder_picked(id, &p));
            }
        }
        return Some(Some(LRESULT(0)));
    }
    if m == crate::events::WM_APP_PICKFOLDER {
        let req = with(|app| app.pick_req.take().map(|r| (r, app.hwnd, t(app.lang, S::FolderBoxChoose).trim_end_matches('…').to_string(), app.pick_start(&r)))).flatten();
        if let Some((r, owner, title, start)) = req {
            if let Some(p) = crate::folderbox::pick_folder(owner, &title, &start) {
                with(|app| app.apply_pick(r, &p));
            }
        }
        return Some(Some(LRESULT(0)));
    }
    // A screen reader asking for the window's elements (`uia`): answered from their copy, never
    // waiting for the App.
    if m == WM_GETOBJECT {
        if let Some(r) = crate::uia::get_object(h, w, l) {
            return Some(Some(r));
        }
    }
    // Settings › Export / Import: Windows' file dialog, modal, outside the App's borrow too.
    if m == crate::events::WM_APP_TRANSFER {
        let import = w.0 == 1;
        let req = with(|app| {
            let l = app.lang;
            let title = t(l, if import { S::ImportPickTitle } else { S::ExportPickTitle }).to_string();
            let name = format!("Deskboxes {}", &crate::saved::shown(crate::saved::local_stamp())[..10]);
            (app.hwnd, title, t(l, S::ExportFileType).to_string(), name)
        });
        if let Some((owner, title, kind, name)) = req {
            if import {
                if let Some(p) = crate::transfer::pick_open(owner, &title, &kind) {
                    with(|app| app.ask_import(p));
                }
            } else if let Some(p) = crate::transfer::pick_save(owner, &title, &kind, &name) {
                with(|app| app.exported(&p));
            }
        }
        return Some(Some(LRESULT(0)));
    }
    let mut after = After::None;
    let r = with(|app| {
        // Several screens: a message for another screen's window makes that screen the one in
        // use (the wheel goes to the screen under the pointer, whichever window has the focus).
        if app.multi_screen() {
            let target = match m {
                WM_MOUSEWHEEL | WM_MOUSEHWHEEL => {
                    let (x, y) = lparam_pt(l);
                    app.screen_at(x, y).filter(|_| app.screen_of_hwnd(h).is_some())
                }
                WM_MOUSEACTIVATE | WM_MOUSEMOVE | WM_LBUTTONDOWN | WM_LBUTTONDBLCLK | WM_LBUTTONUP | WM_RBUTTONDOWN | WM_RBUTTONDBLCLK | WM_RBUTTONUP | WM_MBUTTONDOWN | WM_MBUTTONDBLCLK | WM_MBUTTONUP | WM_KEYDOWN | WM_SYSKEYDOWN | WM_CHAR | WM_SETFOCUS => app.screen_of_hwnd(h),
                _ => None,
            };
            if let Some(k) = target {
                app.enter_screen(k);
            }
            // A box carried over to another screen goes along with the pointer.
            if m == WM_MOUSEMOVE && h == app.hwnd {
                app.carry_box_across();
            }
        }
        let is_surface = h == app.hwnd;
        if is_surface && m == WM_MOUSEMOVE && plain_drag() {
            TEST_POINTER.store(l.0, std::sync::atomic::Ordering::Relaxed);
        }
        // (Input reaching the window: timed to the end of the frame that shows it.)
        if is_surface && m == WM_MOUSEMOVE && w.0 & 1 == 0 && app.glass_held() {
            app.glass_up();
            app.invalidate();
        }
        if is_surface && app.input_at.is_none() && matches!(m, WM_MOUSEMOVE | WM_LBUTTONDOWN | WM_LBUTTONUP | WM_RBUTTONDOWN | WM_RBUTTONUP | WM_MOUSEWHEEL | WM_KEYDOWN | WM_CHAR) {
            app.input_at = Some((Instant::now(), crate::anim::requests()));
        }
        if is_surface && (m == WM_SETFOCUS || m == WM_KILLFOCUS) {
            app.set_desk_active(m == WM_SETFOCUS);
        }
        if m == crate::events::WM_APP_FOCUS && w.0 == 1 {
            app.keys_soon();
            return Some(LRESULT(0));
        }
        if m == crate::events::WM_APP_FOCUS {
            let on = windows::Win32::UI::Input::KeyboardAndMouse::GetFocus();
            app.set_desk_active(on == app.hwnd || app.screen_of_hwnd(on).is_some());
            return Some(LRESULT(0));
        }
        if m == app.taskbar_created && m != 0 {
            // (Explorer is who tells: the one asked before is gone, or was not there yet.)
            deskboxes_shell::icons::unwatch_types(app.types_watch);
            app.types_watch = deskboxes_shell::icons::watch_types(app.msg_hwnd.0 as isize, crate::events::WM_APP_TYPES);
            app.on_explorer_restart();
            return Some(LRESULT(0));
        }
        match m {
            WM_NCHITTEST if is_surface => Some(LRESULT(HTCLIENT as isize)),
            // A right press closes the old menu, but the next one may wait for release.
            // Deliver the button without activating our parent (Explorer would raise the
            // entire desktop over the taskbar). The host activates the menu itself.
            WM_MOUSEACTIVATE if is_surface && !app.is_above() && matches!(l.0 as u32 >> 16, WM_RBUTTONDOWN | WM_RBUTTONDBLCLK) => {
                Some(LRESULT(MA_NOACTIVATE as isize))
            }
            // Keep Explorer from raising the desktop over the taskbar. Forward the press
            // even if the host is still building the menu and has no mouse hook yet.
            WM_MOUSEACTIVATE if is_surface && (app.menu.is_some() || app.menu_replay.is_some()) && !app.pill_moving() && (l.0 as u32 >> 16) == WM_LBUTTONDOWN => {
                app.cancel_menu();
                Some(LRESULT(MA_NOACTIVATEANDEAT as isize))
            }
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK if is_surface && (app.menu.is_some() || app.menu_replay.is_some()) && !app.pill_moving() => {
                app.cancel_menu();
                app.pages.swallow_up |= 1;
                Some(LRESULT(0))
            }
            WM_KEYDOWN if is_surface && w.0 == VK_ESCAPE.0 as usize && (app.menu_wait.is_some() || app.menu_replay.is_some()) => {
                app.cancel_menu();
                Some(LRESULT(0))
            }
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK if is_surface => {
                let (x, y) = lparam_pt(l);
                app.on_lbutton_down(app.client_dip(x, y), m == WM_LBUTTONDBLCLK);
                Some(LRESULT(0))
            }
            WM_MOUSEMOVE if is_surface => {
                let (x, y) = lparam_pt(l);
                after = app.on_mouse_move(app.client_dip(x, y));
                Some(LRESULT(0))
            }
            WM_LBUTTONUP if is_surface => {
                let (x, y) = lparam_pt(l);
                app.on_lbutton_up(app.client_dip(x, y));
                Some(LRESULT(0))
            }
            WM_RBUTTONDOWN | WM_RBUTTONDBLCLK if is_surface => {
                let (x, y) = lparam_pt(l);
                app.on_rbutton_down(app.client_dip(x, y));
                Some(LRESULT(0))
            }
            WM_RBUTTONUP if is_surface => {
                let (x, y) = lparam_pt(l);
                app.on_rbutton_up(app.client_dip(x, y));
                Some(LRESULT(0))
            }
            WM_MOUSEWHEEL if is_surface => {
                let (x, y) = lparam_pt(l);
                let p = app.screen_to_dip(x, y);
                app.on_wheel(p, ((w.0 >> 16) & 0xffff) as i16, w.0 & 0x0008 != 0);
                Some(LRESULT(0))
            }
            // A touchpad's two-finger swipe (or a tilt wheel): the pages.
            WM_MOUSEHWHEEL if is_surface => {
                app.page_hwheel(((w.0 >> 16) & 0xffff) as i16);
                Some(LRESULT(0))
            }
            WM_MBUTTONDOWN | WM_MBUTTONDBLCLK if is_surface => {
                let (x, y) = lparam_pt(l);
                app.page_mbutton(true, app.client_dip(x, y));
                Some(LRESULT(0))
            }
            WM_MBUTTONUP if is_surface => {
                let (x, y) = lparam_pt(l);
                app.page_mbutton(false, app.client_dip(x, y));
                Some(LRESULT(0))
            }
            WM_CAPTURECHANGED if is_surface && app.pages.gesture.is_some() => {
                if l.0 != app.hwnd.0 as isize {
                    app.page_gesture_lost();
                }
                Some(LRESULT(0))
            }
            WM_CAPTURECHANGED if is_surface => {
                if !matches!(app.drag, Drag::None) && l.0 != app.hwnd.0 as isize {
                    app.cancel_drag();
                    app.invalidate();
                }
                if l.0 != app.hwnd.0 as isize {
                    app.field_release();
                    app.widget_press_lost();
                }
                Some(LRESULT(0))
            }
            // Esc puts a widget being moved or resized back, as a box.
            WM_KEYDOWN if is_surface && w.0 == VK_ESCAPE.0 as usize && app.widget_held() => {
                let _ = ReleaseCapture();
                app.widget_press_lost();
                let p = app.cursor_dip();
                app.set_cursor(p, &app.hit_test(p));
                Some(LRESULT(0))
            }
            WM_KEYDOWN | WM_SYSKEYDOWN | WM_CHAR if is_surface && matches!(app.drag, Drag::Pill { .. }) => {
                if m != WM_CHAR && w.0 == VK_ESCAPE.0 as usize {
                    app.cancel_pill_drag();
                    let p = app.cursor_dip();
                    app.set_cursor(p, &app.hit_test(p));
                }
                Some(LRESULT(0))
            }
            WM_KEYDOWN if is_surface && app.clip_typing() => {
                app.clip_find_key(VIRTUAL_KEY(w.0 as u16));
                Some(LRESULT(0))
            }
            WM_CHAR if is_surface && app.clip_typing() => {
                app.clip_find_char(w.0 as u32);
                Some(LRESULT(0))
            }
            WM_KILLFOCUS if is_surface && app.clip_typing() => {
                app.clip_find_leave();
                Some(LRESULT(0))
            }
            WM_KEYDOWN if is_surface && app.search.focused => {
                app.search_key(VIRTUAL_KEY(w.0 as u16));
                Some(LRESULT(0))
            }
            WM_CHAR if is_surface && app.search.focused => {
                app.search_char(w.0 as u32);
                Some(LRESULT(0))
            }
            WM_KILLFOCUS if is_surface && app.search.focused => {
                app.blur_search();
                if app.box_edit.is_some() {
                    app.end_rename(true);
                }
                Some(LRESULT(0))
            }
            // Keys that reach the surface while an icon's name is edited (Windows kept the
            // foreground elsewhere): the name field's, which takes the focus back.
            WM_KEYDOWN | WM_CHAR if is_surface && app.rename.is_some() => {
                if let Some(r) = app.rename.as_ref() {
                    let (frame, edit) = (r.frame, r.edit);
                    let _ = SendMessageW(edit, m, Some(w), Some(l));
                    take_foreground(frame, edit);
                }
                Some(LRESULT(0))
            }
            WM_KEYDOWN if is_surface && app.box_edit.is_some() => {
                app.box_edit_key(VIRTUAL_KEY(w.0 as u16));
                Some(LRESULT(0))
            }
            WM_CHAR if is_surface && app.box_edit.is_some() => {
                app.box_edit_char(w.0 as u32);
                Some(LRESULT(0))
            }
            WM_KILLFOCUS if is_surface && app.box_edit.is_some() => {
                app.end_rename(true);
                Some(LRESULT(0))
            }
            WM_APP_RENAME_END => {
                // The name field lost the focus just after it opened (after "New", Windows' own
                // handler may take the focus for a moment): it keeps the focus instead of closing.
                // (From the field open now: one that closed lost the focus as it went.)
                let open = app.rename.as_ref().filter(|r| r.edit.0 as isize == l.0).map(|r| r.since.elapsed().as_millis() < 500);
                match (w.0, open) {
                    (_, None) => {}
                    (2, Some(true)) => {
                        let _ = PostMessageW(Some(h), WM_APP_REFOCUS, WPARAM(0), LPARAM(0));
                    }
                    (3 | 4, _) => {
                        let next = app.rename_beside(w.0 == 4);
                        app.end_rename(true);
                        // (A question about this name comes first.)
                        if let Some(k) = next.filter(|_| app.pages.dialog.is_none()) {
                            app.sel.select_only(&k);
                            app.begin_rename(RenameTarget::Item(k));
                        }
                    }
                    (how, _) => app.end_rename(how != 0),
                }
                Some(LRESULT(0))
            }
            crate::events::WM_APP_WEDIT_END => {
                app.widget_edit_end(w.0, l.0);
                Some(LRESULT(0))
            }
            WM_APP_REFOCUS => {
                if let Some(r) = app.rename.as_ref() {
                    take_foreground(r.frame, r.edit);
                }
                Some(LRESULT(0))
            }
            WM_CHAR if is_surface => {
                if app.type_to_search(w.0 as u32) {
                    Some(LRESULT(0))
                } else {
                    None
                }
            }
            WM_KEYDOWN | WM_SYSKEYDOWN if is_surface => {
                if w.0 == VK_ESCAPE.0 as usize && !matches!(app.drag, Drag::None) {
                    let _ = ReleaseCapture();
                    app.cancel_drag();
                    app.invalidate();
                    return Some(LRESULT(0));
                }
                // (Space held down: the preview it opened stays.)
                if w.0 == VK_SPACE.0 as usize && l.0 & (1 << 30) != 0 && app.peek.is_some() {
                    return Some(LRESULT(0));
                }
                if w.0 == VK_ESCAPE.0 as usize && app.side_escape() {
                    return Some(LRESULT(0));
                }
                if w.0 == VK_ESCAPE.0 as usize && app.is_above() {
                    app.set_above(false);
                    return Some(LRESULT(0));
                }
                if m == WM_SYSKEYDOWN && app.page_key(VIRTUAL_KEY(w.0 as u16)) {
                    return Some(LRESULT(0));
                }
                if (w.0 == VK_F10.0 as usize && key_down(VK_SHIFT)) || w.0 == VK_APPS.0 as usize {
                    let (hit, at) = match app.focus_cell().filter(|(k, _)| app.sel.is_selected(k)) {
                        Some((k, r)) => (
                            Hit::Item { key: k, in_box: None },
                            Pt {
                                x: r.x + r.w / 2.0,
                                y: r.y + r.h / 2.0,
                            },
                        ),
                        None => (
                            Hit::Empty,
                            Pt {
                                x: app.work.x + 20.0,
                                y: app.work.y + 20.0,
                            },
                        ),
                    };
                    app.show_menu(hit, at, true, None);
                    return Some(LRESULT(0));
                }
                app.on_key(VIRTUAL_KEY(w.0 as u16)).then_some(LRESULT(0))
            }
            WM_SETCURSOR if is_surface => Some(LRESULT(1)),
            // (A test only says where its pointer is: Windows finds the real one elsewhere.)
            WM_MOUSELEAVE if is_surface && app.args.watched => Some(LRESULT(0)),
            WM_MOUSELEAVE if is_surface => {
                app.tracking_leave = false;
                app.pointer_here(false);
                app.undo_bar_pointer(None);
                app.no_reveal = None;
                app.update_hdr_btn(Pt { x: -1.0e6, y: -1.0e6 }, None);
                app.hide_tip();
                app.search_hover(Pt { x: -1.0e6, y: -1.0e6 });
                app.widget_leave();
                app.bar_hover(None);
                app.side_leave();
                // Into another window: boxes the pointer was on blend into the wallpaper again.
                app.blend_pointer(Pt { x: -1.0e6, y: -1.0e6 });
                let on_title = app.hover_hdr.is_some();
                app.set_hover_hdr(None);
                app.title_btn_hover = None;
                if app.hover.take().is_some() || on_title {
                    app.invalidate();
                }
                Some(LRESULT(0))
            }
            WM_DESTROY if is_surface => {
                if !app.quitting {
                    log::warn!("surface window destroyed (Explorer exit?)");
                }
                Some(LRESULT(0))
            }
            WM_APP_EVENTS => {
                for ev in events::take() {
                    match ev {
                        Ev::GridMetrics(pitch) => app.grid_metrics_ready(pitch),
                        Ev::Scanned {
                            items,
                            icons,
                            native,
                            ms,
                            first,
                            complete,
                            resolved,
                            keep,
                        } => {
                            app.stats.scan_resolved = resolved;
                            app.apply_scan(items, icons, native, ms, first, complete);
                            app.evict_icons(&keep);
                            if first && app.icons_rebuilding == "reading" {
                                app.icon_cache_step("");
                            }
                        }
                        Ev::DirChanged(d) => {
                            app.fs_dirty.1.insert(crate::worker::dir_key(&d));
                            SetTimer(Some(app.msg_hwnd), T_FS, 75, None);
                        }
                        Ev::Rescan => {
                            app.fs_dirty.0 = true;
                            SetTimer(Some(app.msg_hwnd), T_FS, 75, None);
                        }
                        Ev::HostStarted(r) => {
                            app.host_starting = false;
                            match r {
                                Ok(c) => app.host_child = Some(c),
                                // (Tried again, at most five times a minute: `start_host`.)
                                Err(_) => {
                                    SetTimer(Some(app.msg_hwnd), T_HOST_RETRY, 2000, None);
                                }
                            }
                        }
                        Ev::HostReady(n, _) if n != app.host_count => log::info!("shell host {n} connected after it was replaced: let go"),
                        Ev::HostReady(_, c) => {
                            app.host = Some(c);
                            // The menu the stuck host never showed, if it was asked for just now.
                            if let Some((t0, ask)) = app.menu_replay.take() {
                                if t0.elapsed().as_secs() < 20 {
                                    log::info!("showing the menu the old shell host did not");
                                    if ask.screen < app.screens.len() && ask.screen != app.cur {
                                        app.use_screen(ask.screen);
                                    }
                                    app.replaying_menu = true;
                                    app.show_menu(ask.hit, ask.at, ask.keyboard, ask.new_rect);
                                    app.replaying_menu = false;
                                }
                            }
                            // Settings asked for while there was no host, or of one that ended
                            // right after.
                            if let Some((t0, fb, page)) = app.settings_asked.take() {
                                if app.settings_open_request.is_none() && t0.elapsed().as_secs() < 15 {
                                    log::info!("opening the settings the old shell host did not");
                                    app.settings_page = page;
                                    app.settings_again = Some(Instant::now());
                                    app.send_settings(true, fb);
                                    // (Once: one that ends the host must not go round.)
                                    app.settings_asked = None;
                                }
                            }
                            if let Some((t0, tab_id)) = app.color_pick_pending.take() {
                                if t0.elapsed().as_secs() < 15 {
                                    app.open_color_picker(tab_id);
                                }
                            }
                            if let Some((t0, ask, body)) = app.pages.dialog_pending.take() {
                                if t0.elapsed().as_secs() < 15 {
                                    app.open_dialog(ask, body);
                                }
                            }
                        }
                        Ev::HostMsg(v) => app.on_host_msg(v),
                        Ev::DropFiles(paths) if app.pending_drop.is_some() => app.pending_drop_names = drop_names(&paths),
                        Ev::DropFiles(_) => {}
                        Ev::FocusIcon(h, key) => app.focus_icon(HWND(h as _), &key),
                        Ev::InfoTip { key, text } => app.on_info_tip(key, text),
                        Ev::NameTaken { path, taken, free } => app.ask_free_name(path, &taken, free),
                        Ev::FileDone { op } => app.on_file_done(op),
                        Ev::FileStepDone { op, undo, gone } => app.on_file_step_done(op, undo, gone),
                        Ev::IconsAt { px, map, icons } => app.apply_sized_icons(px, map, icons),
                        Ev::Covers(v) => app.apply_covers(v),
                        Ev::Widget(g) => app.widget_got(g),
                        Ev::Peek(gen, got) => app.peek_got(gen, got),
                        Ev::Installing { started: false, failed: false, .. } => app.send_settings(false, None),
                        Ev::Installing { started: false, .. } => {
                            // (The downloaded file was gone, changed, or wouldn't start: said, so
                            // Restart now doesn't just do nothing.)
                            let l = app.lang;
                            app.info_dialog(t(l, S::UpdateFailedTitle), t(l, S::UpdateFailedBody));
                            app.send_settings(false, None);
                        }
                        Ev::Installing { started: true, relaunch, .. } => {
                            // The installer starts Deskboxes again: Explorer's icons stay hidden
                            // through it (it shows them if the update fails).
                            app.keep_hidden = relaunch;
                            let _ = PostMessageW(Some(app.msg_hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
                        }
                        Ev::Pictures { items, icons } => app.apply_pictures(items, icons),
                        Ev::IconCacheRebuilt(r) => app.icon_cache_rebuilt(r),
                        Ev::IconCacheStep(s) => app.icon_cache_step(s),
                        Ev::PicturesPending(on) => {
                            app.pictures_pending = on;
                            if !on { app.views.picture_keys = None; }
                            app.pictures_asked = 0;
                            if on {
                                app.invalidate();
                            }
                        }
                        Ev::Update if app.settings_open_request.is_none() => {}
                        Ev::Update => {
                            // (The update status is compared on its own too: a setting applied from
                            // the window notes the whole state as sent without sending it.)
                            let upd = serde_json::to_string(&crate::update::status()).unwrap_or_default();
                            if app.host.is_some() && (app.settings_sig() != app.settings_sent || upd != app.update_sent) {
                                app.send_settings(false, None);
                            }
                        }
                        Ev::HostGone(n) if n != app.host_count => {}
                        Ev::HostGone(_) => {
                            if !app.quitting {
                                log::warn!("shell host disconnected; restarting it");
                                app.host = None;
                                // Settings was open in it (a menu it never showed had it ended, or
                                // it failed): opened again where it was by the next host. Once in
                                // ten minutes: one that Settings itself ends must not go round.
                                let shown = app.settings_shown.take();
                                let settings_open = shown.is_some();
                                let asked_now = app.settings_asked.as_ref().is_some_and(|(t, ..)| t.elapsed().as_secs() < 15);
                                if app.settings_open_request.take().is_some() && !asked_now && app.settings_again.is_none_or(|t| t.elapsed().as_secs() > 600) {
                                    app.settings_asked = Some((Instant::now(), None, shown));
                                }
                                app.settings_static_sent = None;
                                // A dialog it showed is gone unanswered: the next one may come.
                                if let Some((_, ask)) = app.pages.dialog.take() {
                                    log::info!("dialog {ask:?} closed with the shell host");
                                }
                                app.menu = None;
                                app.menu_wait = None;
                                app.menu_last_ask = None;
                                let _ = KillTimer(Some(app.msg_hwnd), T_MENU_WAIT);
                                // (Ended if it still runs: `wait_timeout_ms` kills it.)
                                let status = app.host_child.take().and_then(|mut c| if c.wait_timeout_ms(200) { c.try_wait().ok().flatten() } else { None });
                                let clean = status.is_some_and(|s| s.success());
                                if !clean {
                                    log::warn!("the shell host ended with {}", status.map_or("no exit code in time".into(), |s| format!("{:#010X}", s.code().unwrap_or(0) as u32)));
                                    // (Told by a beta's ping: see `telemetry::count_crash`.)
                                    let part = if settings_open { deskboxes_shell::telemetry::Part::Settings } else { deskboxes_shell::telemetry::Part::Menus };
                                    deskboxes_shell::telemetry::count_crash(&app.paths.update, part);
                                }
                                // A host that made way on purpose (RecycleWhenIdle: after a sleep,
                                // Settings closed) is followed at once: there was a second with no
                                // context menus. One that failed, a moment later (and at most five
                                // in a minute: `start_host`).
                                SetTimer(Some(app.msg_hwnd), T_HOST_RETRY, if clean { 50 } else { 1000 }, None);
                            }
                        }
                    }
                }
                Some(LRESULT(0))
            }
            WM_APP_DRAW => {
                crate::anim::PENDING.store(false, std::sync::atomic::Ordering::Release);
                app.draw_requested();
                Some(LRESULT(0))
            }
            crate::events::WM_APP_DEVICE_LOST => {
                #[cfg(debug_assertions)]
                if w.0 == 2 && !app.desktop_mode {
                    // (Tests: the next frames run into an error.)
                    deskboxes_render::FAIL_DRAWS.store(l.0 as u32, std::sync::atomic::Ordering::SeqCst);
                    if let Some(s) = &app.surf {
                        s.forget();
                    }
                    app.invalidate();
                    return Some(LRESULT(0));
                }
                #[cfg(debug_assertions)]
                if w.0 == 3 && !app.desktop_mode {
                    // (Tests: a widget is removed, as from its menu.)
                    app.remove_widget(l.0 as u32);
                    return Some(LRESULT(0));
                }
                app.device_gone(w.0 == 1 && !app.desktop_mode);
                Some(LRESULT(0))
            }
            crate::events::WM_APP_DRAGWHEEL => {
                let xy = l.0 as u64;
                app.drag_wheel((xy & 0xffff_ffff) as u32 as i32, (xy >> 32) as u32 as i32, w.0 as u16 as i16);
                Some(LRESULT(0))
            }
            crate::events::WM_APP_FOREGROUND => {
                app.on_foreground(HWND(l.0 as _));
                Some(LRESULT(0))
            }
            crate::events::WM_APP_NILESOFT => {
                app.nilesoft_done(w.0 != 0);
                Some(LRESULT(0))
            }
            // A pick in a menu made in Explorer (`nilesoft::show_menu`): handled once Explorer,
            // which waits for this answer, goes on.
            WM_COPYDATA => match unsafe { nilesoft::pick_of(l) } {
                Some(p) => {
                    let p = Box::into_raw(Box::new(p));
                    if unsafe { PostMessageW(Some(app.msg_hwnd), crate::events::WM_APP_EXPLORER_PICK, WPARAM(0), LPARAM(p as isize)) }.is_err() {
                        drop(unsafe { Box::from_raw(p) });
                    }
                    Some(LRESULT(1))
                }
                None => None,
            },
            crate::events::WM_APP_EXPLORER_PICK => {
                // Boxed by the menu's pick callback (`App::nilesoft_menu`).
                let p = unsafe { Box::from_raw(l.0 as *mut nilesoft::Pick) };
                app.explorer_pick(*p);
                Some(LRESULT(0))
            }
            // wParam 1: a changed wallpaper decoded (`start_wallpaper_change`).
            crate::events::WM_APP_WALLPAPER if w.0 == 1 => {
                app.wallpaper_ready();
                Some(LRESULT(0))
            }
            crate::events::WM_APP_WALLPAPER => {
                SetTimer(Some(app.msg_hwnd), T_WALLPAPER, 400, None);
                Some(LRESULT(0))
            }
            WM_TIMER => {
                let id = w.0;
                let _ = KillTimer(Some(h), id);
                match id {
                    T_HOST_RETRY => app.start_host(),
                    T_PREFETCH => app.prefetch_selection(),
                    T_HOVER => app.prefetch_hover(),
                    T_REVEAL => app.reveal_pending(),
                    T_ROLLCHECK => app.roll_check(),
                    T_TABHOVER => app.tab_switch_pending(),
                    T_ROOM => app.room_due(),
                    T_DRAGNUDGE => app.drag_nudge(),
                    T_HDRCHECK => app.hdr_check(),
                    T_TIP => app.tip_due(),
                    crate::scrollbar::T_BARSTEP => app.bar_step_again(),
                    T_BTNTIP => app.btn_tip_due(),
                    crate::undobar::T_UNDOBAR => app.undo_bar_due(),
                    T_ABOVE => {
                        app.corner_tick();
                        app.above_check_foreground();
                        app.above_poll();
                    }
                    T_ABOVE_DRAG => app.above_drag_tick(),
                    crate::pages::T_PAGE_EDGE | crate::pages::T_PAGE_SWIPE | crate::pages::T_PAGE_PILL => app.page_timer(id),
                    T_MENU_WAIT => app.menu_wait_due(),
                    T_CARET => {
                        if let Some(be) = app.box_edit.as_mut() {
                            be.caret_on = !be.caret_on;
                            SetTimer(Some(h), T_CARET, GetCaretBlinkTime().clamp(250, 1200), None);
                            app.invalidate_local();
                        } else if app.search_caret_tick() || app.clip_find_tick() {
                            SetTimer(Some(h), T_CARET, GetCaretBlinkTime().clamp(250, 1200), None);
                        }
                    }
                    T_SAVE => app.save(),
                    crate::widgets::T_WIDGET => app.widget_timer(false),
                    crate::widgets::T_WIDGET_VISIBILITY => app.widget_timer(true),
                    crate::widgets::T_SIDEBAR => app.side_timer(),
                    T_SETTINGS_SYNC => app.settings_sync(),
                    T_PRIORITY => {
                        let _ = KillTimer(Some(h), T_PRIORITY);
                        let p = &app.paths;
                        let dirs: Vec<std::path::PathBuf> = [p.settings.parent(), Some(&*p.layouts), p.snapshot.parent()].into_iter().flatten().map(Into::into).collect();
                        std::thread::spawn(move || {
                            let n = persist::sweep_tmp(&dirs.iter().map(|d| d.as_path()).collect::<Vec<_>>());
                            if n > 0 {
                                log::info!("{n} file(s) left half written removed");
                            }
                        });
                        use windows::Win32::System::Threading::*;
                        let _ = SetPriorityClass(GetCurrentProcess(), NORMAL_PRIORITY_CLASS);
                    }
                    T_PREP => {
                        let _ = KillTimer(Some(h), T_PREP);
                        app.prep_more();
                    }
                    T_SAVE_SETTINGS => app.flush_settings(),
                    T_TASKBAR => keep_taskbar_on_top(),
                    T_KEYS => app.keys_due(),
                    T_OVER_ICONS => app.over_icons(),
                    T_LIVE => app.live_check(),
                    T_WATCH => {
                        let _ = KillTimer(Some(app.msg_hwnd), T_WATCH);
                        app.watch_wallpaper();
                    }
                    T_FRONT => {
                        let _ = KillTimer(Some(app.msg_hwnd), T_FRONT);
                        app.front_gone = None;
                    }
                    T_GLASS => {
                        let _ = KillTimer(Some(app.msg_hwnd), T_GLASS);
                        app.glass_late();
                    }
                    T_WALL_PRE => app.wallpaper_pending(),
                    T_HIDE_RETRY => {
                        let _ = KillTimer(Some(h), T_HIDE_RETRY);
                        if !app.quitting && !app.hide_after_scan && app.all_frames_ready() && (app.scanned_once || app.stats.snapshot_items > 0) {
                            let s = hide::set_hidden(true);
                            app.hide_again_if(&s);
                        }
                    }
                    T_WALLPAPER => {
                        let _ = KillTimer(Some(h), T_WALLPAPER);
                        let mons = wallpaper::monitors();
                        app.for_each_screen(|a| a.wallpaper_check(&mons));
                    }
                    crate::screens::T_SCREENS => app.screens_due(),
                    crate::screens::T_GRID_METRICS => app.grid_metrics_due(),
                    crate::device::T_DEVICE => app.device_retry(),
                    crate::device::T_REDRAW => app.draw_again(),
                    T_TYPES => {
                        let _ = KillTimer(Some(h), T_TYPES);
                        let _ = app.worker.send(Req::TypesChanged);
                        // (And menus built ahead: a program installed now adds its entries.)
                        if let Some(host) = &app.host {
                            let _ = host.send("typesChanged", json!({}));
                        }
                    }
                    T_FS => {
                        // Only the folders that changed, unless something asked for everything.
                        let (all, dirs) = std::mem::take(&mut app.fs_dirty);
                        let _ = app.worker.send(if all || dirs.is_empty() { Req::Scan } else { Req::ScanDirs(dirs.into_iter().collect()) });
                    }
                    T_EXIT => {
                        #[cfg(all(debug_assertions, feature = "settings-check"))]
                        if let Some(dir) = app.args.profile.clone().filter(|d| app.args.window && d.join("combos.json").is_file()) {
                            app.check_combos(&dir);
                        }
                        #[cfg(all(debug_assertions, feature = "settings-art"))]
                        if app.args.window && app.args.desktop_dir.is_some() {
                            if let Some(dir) = app.args.profile.clone().filter(|d| d.join("frames.json").is_file()) {
                                if let Err(e) = app.render_art(&dir) {
                                    log::error!("Settings artwork: {e}");
                                }
                            }
                        }
                        let _ = PostMessageW(Some(app.msg_hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
                    }
                    _ => {}
                }
                Some(LRESULT(0))
            }
            0x0320 /* WM_DWMCOLORIZATIONCOLORCHANGED */ => {
                reset_accent();
                app.invalidate();
                None
            }
            crate::events::WM_APP_GLASS => {
                app.glass_asked = false;
                app.glass_late_n = 0;
                let _ = KillTimer(Some(app.msg_hwnd), T_GLASS);
                if !app.glass_up {
                    app.glass_up = true;
                    log::info!("live glass on screen");
                    // (The blurred copies under it go, and the frames are drawn without them.)
                    if app.multi_screen() {
                        app.for_each_screen(|a| a.ensure_backdrops());
                    } else {
                        app.ensure_backdrops();
                    }
                    app.invalidate();
                }
                Some(LRESULT(0))
            }
            crate::events::WM_APP_LIQUID => {
                if w.0 == 1 { app.front_clear() } else { app.wall_moved() }
                Some(LRESULT(0))
            }
            crate::events::WM_APP_LIVE => {
                #[cfg(debug_assertions)]
                if w.0 == 9 && !app.desktop_mode {
                    // (Tests: one comes, or goes.)
                    app.wall_live = l.0 != 0;
                    app.live_changed();
                    return Some(LRESULT(0));
                }
                // (A few come together; what it does to the windows is done by then. Twice more after:
                // a window shown small may be given the screen later.)
                app.live.again = 2;
                app.live_soon(150);
                Some(LRESULT(0))
            }
            WM_SETTINGCHANGE => {
                reset_accent();
                app.glass_plain = plain_glass();
                crate::widgets::data::reset_locale();
                app.live_soon(500);
                app.invalidate();
                let light = reg::apps_use_light_theme();
                if light != app.light {
                    app.light = light;
                    app.for_each_screen(|a| a.load_wallpaper());
                    app.fx_cache.borrow_mut().clear();
                    app.invalidate();
                    app.send_settings(false, None);
                } else if w.0 as u32 == SPI_SETDESKWALLPAPER.0 || w.0 == 0 {
                    SetTimer(Some(app.msg_hwnd), T_WALLPAPER, 250, None);
                }
                // The taskbar moved (top, left, right, bottom), auto-hide turned on or off: the
                // work area changed, and the boxes, icons and search go with it (`screens.rs`).
                // Third-party docks can send generic notifications, or reserve first and
                // update Explorer spacing later. Read both; a cheap heartbeat covers silence.
                app.grid_metrics_soon(180);
                None
            }
            // Deferred time/resume/display changes are owned state, not replayed Windows pointers.
            events::WM_APP_SYSTEM_STATE => {
                app.apply_system_changes();
                Some(LRESULT(0))
            }
            WM_DISPLAYCHANGE | WM_DPICHANGED => {
                crate::anim::refresh_display();
                // A monitor plugged in or out, another resolution or scale: the screens are made
                // anew once Windows has settled (`screens.rs`).
                app.on_display_change();
                None
            }
            WM_CLOSE if !app.desktop_mode && app.screen_of_hwnd(h).is_some_and(|k| k != 0 || app.cur != 0) && Some(h) != app.screens.first().map(|s| s.hwnd).filter(|_| app.cur != 0) && h != app.main_hwnd() => {
                // (Fixture screens: closing one is unplugging it.)
                app.fixture_screen_closed(h);
                Some(LRESULT(0))
            }
            WM_HOTKEY if w.0 as i32 == crate::quickpaste::HK_QUICK => {
                app.quick_paste_toggle();
                Some(LRESULT(0))
            }
            WM_HOTKEY if w.0 as i32 == crate::above::HK_ABOVE => {
                // Only over an app: on the desktop the boxes are already in front.
                if app.above.is_some() || !app.desktop_in_front() {
                    // (Several screens: the boxes of the screen the pointer is on come up.)
                    if app.above.is_none() && app.multi_screen() {
                        if let Some(k) = app.screen_under_cursor() {
                            app.enter_screen(k);
                        }
                    }
                    app.toggle_above();
                } else {
                    log::info!("boxes above windows: shortcut ignored (the desktop is in front)");
                }
                Some(LRESULT(0))
            }
            WM_QUERYENDSESSION => {
                app.on_query_end_session();
                Some(LRESULT(1))
            }
            // wParam 0: the end was called off.
            WM_ENDSESSION if w.0 != 0 => {
                app.on_end_session();
                PostQuitMessage(0);
                Some(LRESULT(0))
            }
            WM_CLOSE if h == app.msg_hwnd => {
                app.shutdown();
                PostQuitMessage(0);
                Some(LRESULT(0))
            }
            _ => None,
        }
    });
    if r.is_none() {
        // SetFocus tells the window at once, inside the App's own call.
        if matches!(m, WM_SETFOCUS | WM_KILLFOCUS) {
            events::defer(events::WM_APP_FOCUS, WPARAM(0), LPARAM(0));
        } else {
            events::defer(m, w, l);
        }
    }
    if let After::OleDrag(paths, ghost) = after {
        with(|app| app.above_drag_begin());
        ole_drag(h, paths, ghost);
    }
    r
}

#[cfg(test)]
mod dispatch_tests {
    use super::*;
    use crate::events::{resume, WM_APP_FOREGROUND, WM_APP_LIQUID, WM_APP_FOCUS};

    #[test]
    fn a_nested_loop_keeps_one_wake_per_source() {
        unsafe {
            let h = CreateWindowExW(WINDOW_EX_STYLE(0), windows::core::w!("STATIC"), None, WS_POPUP, 0, 0, 1, 1, None, None, None, None).unwrap();
            let next = || {
                let mut m = MSG::default();
                PeekMessageW(&mut m, Some(h), WM_APP, WM_APP + 100, PM_REMOVE).as_bool().then_some((m.message, m.wParam.0, m.lParam.0))
            };
            APP.with_borrow_mut(|_| {
                for i in 1..=100 {
                    for (m, w, l) in [
                        (WM_APP_EVENTS, 0, 0), (WM_APP_DRAW, 0, 0),
                        (WM_APP_LIQUID, 1, 0), (WM_APP_LIQUID, 0, 0),
                        (WM_APP_FOREGROUND, 0, i), (WM_SETFOCUS, 0, 0), (WM_LBUTTONDOWN, 0, i),
                    ] {
                        assert!(dispatch(h, m, WPARAM(w), LPARAM(l)).is_none());
                    }
                }
            });
            assert_eq!(next(), None);
            resume(h);
            resume(h);
            assert_eq!(next(), Some((WM_APP_EVENTS, 0, 0)));
            assert_eq!(next(), Some((WM_APP_DRAW, 0, 0)));
            assert_eq!(next(), Some((WM_APP_LIQUID, 1, 0)));
            assert_eq!(next(), Some((WM_APP_LIQUID, 0, 0)));
            assert_eq!(next(), Some((WM_APP_FOREGROUND, 0, 100)));
            assert_eq!(next(), Some((WM_APP_FOCUS, 0, 0)));
            assert_eq!(next(), None);
            assert!(!PeekMessageW(&mut MSG::default(), Some(h), WM_LBUTTONDOWN, WM_LBUTTONDOWN, PM_REMOVE).as_bool());
            DestroyWindow(h).unwrap();
        }
    }
}

/// Give a drag our own image (the in-app ghost), in place of the generic one Windows makes.
/// Windows owns the bitmap once it accepts it.
unsafe fn set_drag_image(obj: &windows::Win32::System::Com::IDataObject, ghost: (u32, u32, Vec<u8>, (i32, i32))) -> windows::core::Result<()> {
    use windows::Win32::Graphics::Gdi::*;
    use windows::Win32::UI::Shell::*;
    let (w, h, px, (ox, oy)) = ghost;
    let helper: IDragSourceHelper = windows::Win32::System::Com::CoCreateInstance(&CLSID_DragDropHelper, None, windows::Win32::System::Com::CLSCTX_INPROC_SERVER)?;
    // Keep Windows' "Move to …" / "Copy to …" captions under the image.
    if let Ok(h2) = windows::core::Interface::cast::<IDragSourceHelper2>(&helper) {
        let _ = h2.SetFlags(DSH_ALLOWDROPDESCRIPTIONTEXT.0 as u32);
    }
    let bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w as i32,
            biHeight: -(h as i32),
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut bits = std::ptr::null_mut();
    let hbm = CreateDIBSection(None, &bmi, DIB_RGB_COLORS, &mut bits, None, 0)?;
    std::ptr::copy_nonoverlapping(px.as_ptr(), bits as *mut u8, px.len().min((w * h * 4) as usize));
    let img = SHDRAGIMAGE {
        sizeDragImage: SIZE { cx: w as i32, cy: h as i32 },
        ptOffset: POINT { x: ox, y: oy },
        hbmpDragImage: hbm,
        crColorKey: COLORREF(0xFFFF_FFFF),
    };
    if let Err(e) = helper.InitializeFromBitmap(&img, obj) {
        let _ = DeleteObject(hbm.into());
        return Err(e);
    }
    Ok(())
}

/// Drag items out to another window: Windows' own shell data object and drag loop, with our drag
/// image.
unsafe fn ole_drag(h: HWND, paths: Vec<String>, ghost: Option<(u32, u32, Vec<u8>, (i32, i32))>) {
    match deskboxes_shell::fileops::data_object(&paths) {
        Ok(obj) => {
            use windows::Win32::System::Ole::*;
            if let Some(g) = ghost {
                if let Err(e) = set_drag_image(&obj, g) {
                    log::warn!("drag image: {e}");
                }
            }
            let r = windows::Win32::UI::Shell::SHDoDragDrop(Some(h), &obj, None, DROPEFFECT_COPY | DROPEFFECT_MOVE | DROPEFFECT_LINK);
            log::info!("OLE drag of {} item(s) -> {r:?}", paths.len());
            with(|app| {
                // Let go with the right button on our surface: the drop menu, now that Windows'
                // drag is over. (Only after a right-drag: a drop menu closed by clicking outside
                // it leaves its icons behind, which must not come back after a left drag.)
                if std::mem::take(&mut app.right_drag) {
                    if let Some((keys, start, at)) = app.right_drop.clone() {
                        app.show_drop_menu(keys, start, at);
                    }
                } else {
                    app.right_drop = None;
                }
                app.own_drag = None;
                app.ole_drag_over(None, None);
                app.above_drag_end();
                app.page_drag_ended();
                let _ = app.worker.send(Req::Scan);
            });
        }
        Err(e) => {
            // (Items Windows can't drag:) our own drag on the surface instead.
            log::warn!("drag data object: {e}");
            with(|app| {
                // (A right-drag has no drag of our own to fall back on: it is called off.)
                if std::mem::take(&mut app.right_drag) {
                    app.own_drag = None;
                    return;
                }
                if let Some((keys, start)) = app.own_drag.take() {
                    app.ole_fallback = true;
                    app.drag = Drag::Items { keys, start, cur: app.cursor_dip() };
                    let _ = SetCapture(h);
                }
            });
        }
    }
}

/// The Recycle Bin's parsing name (`::{645FF040-5081-101B-9F08-00AA002F954E}`).
pub fn is_recycle_bin(parsing: &str) -> bool {
    parsing.to_ascii_uppercase().contains("645FF040-5081-101B-9F08-00AA002F954E")
}

/// "Turn on Deskboxes" in Windows' classic desktop menu while Deskboxes is off (Windows 11's main
/// menu gets it from the installer's menu package).
fn add_turn_on_verb(settings: &deskboxes_core::Settings) {
    let lang = Lang::pick(&settings.language, unsafe { windows::Win32::Globalization::GetUserDefaultUILanguage() });
    let exe = std::env::current_exe().unwrap_or_default();
    turnon::add_verb(t(lang, S::TurnOn), &exe.with_file_name("deskboxes-watchdog.exe"), &exe);
    turnon::pin_modern_verb();
}

/// Settings › Use Windows' classic menus: our DLL registered as Explorer's (so menus are made in
/// Explorer, with pictures) and loaded there ahead of the first menu, or not (off). At start, a
/// few seconds later: Explorer's desktop is busy with us then.
fn sync_explorer_menus(on: bool, at_start: bool) {
    if !on {
        nilesoft::unregister();
        return;
    }
    std::thread::spawn(move || {
        let dll = std::env::current_exe().ok().and_then(|e| e.parent().map(|d| d.join(nilesoft::DLL)));
        if dll.map(|d| nilesoft::register(&d)).unwrap_or(false) {
            if at_start {
                std::thread::sleep(std::time::Duration::from_secs(5));
            }
            let _com = deskboxes_shell::com_sta_guard();
            nilesoft::prepare();
        }
    });
}

/// Our own menu's entries with no divider first, last or twice in a row (a section left empty,
/// say the music widget's with nothing playing, would leave two), in its submenus too.
pub(crate) fn tidy_menu(v: Vec<Value>) -> Vec<Value> {
    let mut out: Vec<Value> = Vec::with_capacity(v.len());
    for mut e in v {
        let sep = e["separator"].as_bool().unwrap_or(false);
        if sep && out.last().is_none_or(|l| l["separator"].as_bool().unwrap_or(false)) {
            continue;
        }
        if let Some(ch) = e.get_mut("children").and_then(|c| c.as_array_mut()) {
            *ch = tidy_menu(std::mem::take(ch));
        }
        out.push(e);
    }
    while out.last().is_some_and(|l| l["separator"].as_bool().unwrap_or(false)) {
        out.pop();
    }
    out
}

/// "Remove [title]" in a box's menu. In a group: only the box whose tab was clicked, else the one
/// shown, never the whole group. A title that is empty, hidden or long is left out ("Remove box").
fn remove_entry(l: Lang, b: &BoxModel, at_tab: Option<usize>, tabs_locked: bool, hide_title: bool) -> Option<Value> {
    const LONGEST: usize = 32;
    let grouped = b.tabs.len() > 1;
    if grouped && tabs_locked {
        return None;
    }
    let title = b.tabs.get(at_tab.unwrap_or(b.active_tab)).map(|t| t.title.split_whitespace().collect::<Vec<_>>().join(" ")).unwrap_or_default();
    let text = if hide_title || title.is_empty() || title.chars().count() > LONGEST {
        t(l, S::RemoveBoxShort).to_string()
    } else {
        // (One & in a menu marks its shortcut key; two are the character.)
        t(l, S::RemoveNamed).replace("{name}", &title.replace('&', "&&"))
    };
    Some(json!({ "id": if grouped { "dbx.removetab" } else { "dbx.removebox" }, "text": text, "glyph": "\u{E74D}", "placement": "top" }))
}

#[cfg(test)]
mod remove_entry_tests {
    use super::*;

    fn a_box(titles: &[&str]) -> BoxModel {
        let mut l = MonitorLayout::default();
        let id = layout::create_box(&mut l, Rect::new(0.0, 0.0, 300.0, 200.0), titles[0], BoxStyle::default());
        for title in &titles[1..] {
            layout::add_tab(&mut l, id, title, BoxStyle::default());
        }
        l.boxes.remove(0)
    }

    fn entry(b: &BoxModel, at_tab: Option<usize>) -> (String, String) {
        let v = remove_entry(Lang::En, b, at_tab, false, false).unwrap();
        assert_eq!(v["glyph"], "\u{E74D}");
        (v["id"].as_str().unwrap().into(), v["text"].as_str().unwrap().into())
    }

    #[test]
    fn only_the_box_clicked_is_removed() {
        assert_eq!(entry(&a_box(&["Projects"]), None), ("dbx.removebox".into(), "Remove Projects".into()));
        let group = a_box(&["Projects", "Games"]);
        assert_eq!(entry(&group, Some(0)), ("dbx.removetab".into(), "Remove Projects".into()));
        assert_eq!(entry(&group, None), ("dbx.removetab".into(), "Remove Games".into()));
        assert!(remove_entry(Lang::En, &group, Some(0), true, false).is_none());
        assert!(remove_entry(Lang::En, &a_box(&["Projects"]), None, true, false).is_some());
    }

    #[test]
    fn a_title_that_cannot_be_shown_is_left_out() {
        let text = |title: &str| entry(&a_box(&[title]), None).1;
        assert_eq!(text("R&D"), "Remove R&&D");
        assert_eq!(text("  "), "Remove box");
        assert_eq!(text(&"a".repeat(32)), format!("Remove {}", "a".repeat(32)));
        assert_eq!(text(&"a".repeat(33)), "Remove box");
        assert_eq!(remove_entry(Lang::En, &a_box(&["Projects"]), None, false, true).unwrap()["text"], "Remove box");
        assert_eq!(remove_entry(Lang::Pl, &a_box(&["Projekty"]), None, false, false).unwrap()["text"], "Usuń Projekty");
    }
}

#[cfg(test)]
mod tidy_menu_tests {
    use super::tidy_menu;
    use serde_json::json;

    #[test]
    fn no_divider_first_last_or_twice() {
        let s = || json!({ "separator": true });
        let a = |id: &str| json!({ "id": id });
        let v = tidy_menu(vec![s(), a("size"), s(), s(), a("toside"), s(), json!({ "id": "sub", "children": [s(), a("x"), s()] }), s()]);
        assert_eq!(v, vec![a("size"), s(), a("toside"), s(), json!({ "id": "sub", "children": [a("x")] })]);
    }
}

/// Menu entries as the shell host gets them (JSON) → as Explorer's menu gets them.
fn menu_items(v: &Value) -> Vec<nilesoft::Item> {
    v.as_array()
        .map(|a| {
            a.iter()
                .map(|e| nilesoft::Item {
                    id: e["id"].as_str().unwrap_or("").into(),
                    text: e["text"].as_str().unwrap_or("").into(),
                    checked: e["checked"].as_bool().unwrap_or(false),
                    radio: e["radio"].as_bool().unwrap_or(false),
                    disabled: e["enabled"] == false,
                    separator: e["separator"].as_bool().unwrap_or(false),
                    children: menu_items(&e["children"]),
                    glyph: e["glyph"].as_str().unwrap_or("").into(),
                    icon: e["icon"].as_str().unwrap_or("").into(),
                    color: e["color"].as_str().unwrap_or("").into(),
                })
                .collect()
        })
        .unwrap_or_default()
}

/// The box a menu was opened on (or in), if any.
fn menu_box(hit: &Hit) -> Option<u32> {
    match hit {
        Hit::Header { id, .. } | Hit::BoxBody { id } | Hit::Edge { id, .. } | Hit::Item { in_box: Some(id), .. } => Some(*id),
        _ => None,
    }
}

/// A verb of Windows' "New" submenu: a file type (".txt", ".docx"), a folder or a shortcut.
fn is_new_verb(v: &str) -> bool {
    v == "new" || (v.starts_with('.') && v.len() > 1) || v.eq_ignore_ascii_case("NewFolder") || v.eq_ignore_ascii_case("NewLink") || v.eq_ignore_ascii_case("NewShortcut")
}

/// The taskbar(s) back above the desktop window if the desktop got above them (see
/// `App::on_foreground`). No activation, no move: only the z-order, and only when it is wrong.
fn keep_taskbar_on_top() {
    unsafe {
        let Ok(progman) = FindWindowW(w!("Progman"), None) else { return };
        let host = hide::host();
        let desktop = if host.0.is_null() { progman } else { GetAncestor(host, GA_ROOT) };
        let foreground = GetAncestor(GetForegroundWindow(), GA_ROOT);
        if foreground != progman && foreground != desktop {
            return;
        }
        let mut trays = vec![];
        if let Ok(t) = FindWindowW(w!("Shell_TrayWnd"), None) {
            trays.push(t);
        }
        let mut prev: Option<HWND> = None;
        while let Ok(t) = FindWindowExW(None, prev, w!("Shell_SecondaryTrayWnd"), None) {
            trays.push(t);
            prev = Some(t);
        }
        for t in trays {
            // Is the desktop window above this taskbar?
            let mut h = GetWindow(t, GW_HWNDPREV).unwrap_or_default();
            let mut n = 0;
            let mut above = false;
            while !h.0.is_null() && n < 400 {
                if h == progman || h == desktop {
                    above = true;
                    break;
                }
                h = GetWindow(h, GW_HWNDPREV).unwrap_or_default();
                n += 1;
            }
            if above && SetWindowPos(t, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS).is_ok() {
                log::info!("the desktop window was above the taskbar: taskbar put back on top");
            }
        }
    }
}

thread_local! {
    static RENAME_OLD_PROC: std::cell::Cell<isize> = const { std::cell::Cell::new(0) };
    /// The surface window the name field reports to. (Not the frame's owner: on the desktop the
    /// surface is a child of Progman, so Windows makes Explorer's Progman the owner.)
    static RENAME_OWNER: std::cell::Cell<isize> = const { std::cell::Cell::new(0) };
    /// The name field's colors and its background brush (one field at a time).
    static RENAME_LOOK: RefCell<Option<(RenameLook, HBRUSH)>> = const { RefCell::new(None) };
    /// What the tip says when a character a file name can't have is typed or pasted.
    static RENAME_TIP: RefCell<Vec<u16>> = const { RefCell::new(Vec::new()) };
}

/// The name field's padding around its text (DIPs: sides, top, bottom with the accent line),
/// as Windows 11's text boxes have, scaled to the icon labels' smaller font.
const RENAME_PAD: (f32, f32, f32) = (7.0, 4.0, 6.0);

/// The name field's colors, as Windows 11's text box in focus (COLORREF: 0x00BBGGRR).
#[derive(Clone, Copy)]
struct RenameLook {
    bg: u32,
    fg: u32,
    stroke: u32,
    accent: u32,
    /// The accent line's height, px.
    line: i32,
}

impl RenameLook {
    fn new(dark: bool, scale: f32) -> Self {
        let rgb = |r: u8, g: u8, b: u8| (b as u32) << 16 | (g as u32) << 8 | r as u32;
        // The accent as Windows' controls use it: from the system's accent palette (light 3, 2,
        // 1, the color, dark 1, 2, 3), its second lighter shade in the dark theme and first darker
        // one in the light theme; made from the accent where there is no palette.
        let pal = reg::get_binary(r"Software\Microsoft\Windows\CurrentVersion\Explorer\Accent", "AccentPalette").filter(|p| p.len() >= 28);
        let accent = match pal {
            Some(p) => {
                let i = if dark { 4 } else { 16 };
                rgb(p[i], p[i + 1], p[i + 2])
            }
            None => {
                let (r, g, b) = accent();
                let mix = |c: u8, to: u8, k: f32| (c as f32 + (to as f32 - c as f32) * k).round() as u8;
                if dark { rgb(mix(r, 255, 0.45), mix(g, 255, 0.45), mix(b, 255, 0.45)) } else { rgb(mix(r, 0, 0.12), mix(g, 0, 0.12), mix(b, 0, 0.12)) }
            }
        };
        RenameLook {
            bg: if dark { rgb(0x1F, 0x1F, 0x1F) } else { rgb(0xFF, 0xFF, 0xFF) },
            fg: if dark { rgb(0xFF, 0xFF, 0xFF) } else { rgb(0x1A, 0x1A, 0x1A) },
            stroke: if dark { rgb(0x3A, 0x3A, 0x3A) } else { rgb(0xD9, 0xD9, 0xD9) },
            accent,
            // Two pixels at 100% over the outline's own bottom pixel (DWM draws it on top).
            line: (2.0 * scale).round().max(1.0) as i32 + 1,
        }
    }
}

/// The name field's frame: its background, the accent line along the bottom (the outline and
/// the rounded corners are DWM's), and the text box's colors.
extern "system" fn rename_frame_proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        let look = RENAME_LOOK.with(|v| *v.borrow());
        match m {
            WM_ERASEBKGND => return LRESULT(1),
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let dc = BeginPaint(h, &mut ps);
                if let Some((lk, brush)) = look {
                    let mut r = RECT::default();
                    let _ = GetClientRect(h, &mut r);
                    FillRect(dc, &r, brush);
                    let line = CreateSolidBrush(COLORREF(lk.accent));
                    let lr = RECT { top: r.bottom - lk.line, ..r };
                    FillRect(dc, &lr, line);
                    let _ = DeleteObject(line.into());
                }
                let _ = EndPaint(h, &ps);
                return LRESULT(0);
            }
            WM_CTLCOLOREDIT => {
                if let Some((lk, brush)) = look {
                    let hdc = HDC(w.0 as _);
                    SetTextColor(hdc, COLORREF(lk.fg));
                    SetBkColor(hdc, COLORREF(lk.bg));
                    return LRESULT(brush.0 as isize);
                }
            }
            // Alt+F4: named as typed. (Closed by Windows, the field was gone and still taken for
            // open: the desktop's keys went nowhere.)
            WM_CLOSE => {
                if let Ok(e) = GetWindow(h, GW_CHILD) {
                    SendMessageW(e, WM_KEYDOWN, Some(WPARAM(VK_RETURN.0 as usize)), Some(LPARAM(0)));
                }
                return LRESULT(0);
            }
            // A click on the padding: the caret stays in the text.
            WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
            WM_LBUTTONDOWN => {
                if let Some(e) = GetWindow(h, GW_CHILD).ok() {
                    let _ = SetFocus(Some(e));
                }
                return LRESULT(0);
            }
            _ => {}
        }
        DefWindowProcW(h, m, w, l)
    }
}

/// The name field (and its frame) as tall as its lines (one at least, twelve at most), as
/// Explorer's grows.
fn fit_rename(edit: HWND, line_px: i32) {
    unsafe {
        let lines = SendMessageW(edit, EM_GETLINECOUNT, None, None).0.clamp(1, 12) as i32;
        let Ok(frame) = GetParent(edit) else { return };
        let scale = GetDpiForWindow(frame).max(96) as f32 / 96.0;
        let (pt, pb) = ((RENAME_PAD.1 * scale).round() as i32, (RENAME_PAD.2 * scale).round() as i32);
        let mut er = RECT::default();
        let mut fr = RECT::default();
        let _ = GetWindowRect(edit, &mut er);
        let _ = GetWindowRect(frame, &mut fr);
        let h = lines * line_px;
        if er.bottom - er.top != h {
            let _ = SetWindowPos(edit, None, 0, 0, er.right - er.left, h, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE);
        }
        let fh = pt + h + pb;
        if fr.bottom - fr.top != fh {
            let _ = SetWindowPos(frame, None, 0, 0, fr.right - fr.left, fh, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE);
            let _ = InvalidateRect(Some(frame), None, true);
        }
    }
}

/// Explorer's tip under the caret: the characters a file name can't have.
fn rename_tip(edit: HWND) {
    use windows::Win32::UI::Controls::{EDITBALLOONTIP, EM_SHOWBALLOONTIP, TTI_NONE};
    unsafe {
        let _ = windows::Win32::System::Diagnostics::Debug::MessageBeep(MB_OK);
        RENAME_TIP.with(|t| {
            let t = t.borrow();
            if t.is_empty() {
                return;
            }
            let empty = [0u16];
            let tip = EDITBALLOONTIP { cbStruct: std::mem::size_of::<EDITBALLOONTIP>() as u32, pszTitle: PCWSTR(empty.as_ptr()), pszText: PCWSTR(t.as_ptr()), ttiIcon: TTI_NONE };
            SendMessageW(edit, EM_SHOWBALLOONTIP, None, Some(LPARAM(&tip as *const _ as isize)));
        });
    }
}

/// What may go into a name from pasted text: its first line, without the characters a file
/// name can't have (and whether any were left out).
fn rename_paste_text(s: &str) -> (String, bool) {
    let line = s.split(['\r', '\n']).find(|l| !l.trim().is_empty()).unwrap_or("");
    let mut bad = false;
    let out = line
        .chars()
        .filter(|c| {
            let ok = !"\\/:*?\"<>|".contains(*c) && !c.is_control();
            bad |= !ok;
            ok
        })
        .collect();
    (out, bad)
}

/// Windows' text box for an icon's name: Enter keeps the name, Esc goes back, no line breaks, no
/// characters a file name can't have, Ctrl+A and Ctrl+Backspace as in Explorer; it grows with
/// its lines and tells the core when it is done.
extern "system" fn rename_proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        let owner = HWND(RENAME_OWNER.with(|o| o.get()) as _);
        let ctrl = ctrl_down();
        let end = |how: usize| {
            let _ = PostMessageW(Some(owner), WM_APP_RENAME_END, WPARAM(how), LPARAM(h.0 as isize));
        };
        match m {
            WM_KEYDOWN if w.0 == VK_RETURN.0 as usize => {
                end(1);
                return LRESULT(0);
            }
            WM_KEYDOWN if w.0 == VK_ESCAPE.0 as usize => {
                end(0);
                return LRESULT(0);
            }
            // The next icon's name (Shift: the one before).
            WM_KEYDOWN if w.0 == VK_TAB.0 as usize => {
                end(if key_down(VK_SHIFT) { 4 } else { 3 });
                return LRESULT(0);
            }
            WM_KEYDOWN if ctrl && w.0 == b'A' as usize => {
                SendMessageW(h, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(-1)));
                return LRESULT(0);
            }
            // Ctrl+Backspace: delete the previous word (the plain text box types a box char).
            WM_KEYDOWN if ctrl && w.0 == VK_BACK.0 as usize => {
                let n = GetWindowTextLengthW(h);
                let mut buf = vec![0u16; n as usize + 1];
                let got = GetWindowTextW(h, &mut buf) as usize;
                let (mut a, mut b) = (0u32, 0u32);
                SendMessageW(h, EM_GETSEL, Some(WPARAM(&mut a as *mut u32 as usize)), Some(LPARAM(&mut b as *mut u32 as isize)));
                if a == b {
                    let ed = TextEdit::new(&String::from_utf16_lossy(&buf[..got]));
                    let from = ed.utf16_pos(ed.prev_word(ed.char_pos(b)));
                    SendMessageW(h, EM_SETSEL, Some(WPARAM(from as usize)), Some(LPARAM(b as isize)));
                }
                let empty = [0u16];
                SendMessageW(h, EM_REPLACESEL, Some(WPARAM(1)), Some(LPARAM(empty.as_ptr() as isize)));
                fit_rename(h, rename_line_px(h));
                return LRESULT(0);
            }
            // Control characters are no part of a name (Tab, Ctrl+I); these are keys of the text box:
            // Ctrl+C, Backspace, Ctrl+V, X and Z.
            WM_CHAR if (w.0 < 32 && !matches!(w.0, 3 | 8 | 22 | 24 | 26)) || w.0 == 0x7F => return LRESULT(0),
            // Characters no file name can have: refused with Explorer's tip.
            WM_CHAR if char::from_u32(w.0 as u32).map(|c| "\\/:*?\"<>|".contains(c)).unwrap_or(false) => {
                rename_tip(h);
                return LRESULT(0);
            }
            // Pasted: one line, without those characters (the tip says why some went).
            WM_PASTE => {
                if let Some(s) = deskboxes_shell::view::clipboard_text(owner.0 as isize) {
                    let (text, bad) = rename_paste_text(&s);
                    let wt: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
                    SendMessageW(h, EM_REPLACESEL, Some(WPARAM(1)), Some(LPARAM(wt.as_ptr() as isize)));
                    if bad {
                        rename_tip(h);
                    }
                    fit_rename(h, rename_line_px(h));
                }
                return LRESULT(0);
            }
            WM_KILLFOCUS => {
                // (The click went to the field's own frame: still editing.)
                let to = HWND(w.0 as _);
                if GetParent(h).map(|f| f == to).unwrap_or(false) {
                    let _ = SetFocus(Some(h));
                    return LRESULT(0);
                }
                SendMessageW(h, EM_HIDEBALLOONTIP, None, None);
                end(2);
            }
            _ => {}
        }
        let old = RENAME_OLD_PROC.with(|o| o.get());
        let f: WNDPROC = std::mem::transmute(old);
        let r = CallWindowProcW(f, h, m, w, l);
        if matches!(m, WM_CHAR | WM_KEYDOWN | WM_PASTE | WM_CUT | WM_CLEAR | WM_UNDO | EM_UNDO) {
            fit_rename(h, rename_line_px(h));
        }
        r
    }
}

/// Make `frame` the foreground window with the keyboard focus in `edit`. Windows refuses a plain
/// SetForegroundWindow when another process (the shell host's menu, Explorer) had the last input,
/// and the keys then went to the desktop (arrows moved the selection, typing searched): joined to
/// the foreground thread's input for the moment, it is allowed.
fn take_foreground(frame: HWND, edit: HWND) {
    use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
    unsafe {
        let fg = GetForegroundWindow();
        let fg_thread = if fg.0.is_null() { 0 } else { GetWindowThreadProcessId(fg, None) };
        let me = GetCurrentThreadId();
        let joined = fg_thread != 0 && fg_thread != me && AttachThreadInput(me, fg_thread, true).as_bool();
        let _ = BringWindowToTop(frame);
        let _ = SetForegroundWindow(frame);
        let _ = SetFocus(Some(edit));
        if joined {
            let _ = AttachThreadInput(me, fg_thread, false);
        }
    }
}

/// The name field's line height (kept on the window when it was made).
fn rename_line_px(h: HWND) -> i32 {
    let v = unsafe { GetWindowLongPtrW(h, GWLP_USERDATA) } as i32;
    if v > 0 { v } else { 16 }
}

#[cfg(all(debug_assertions, feature = "settings-check"))]
mod combos {
    include!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../tools/checks/combos.rs"));
}

/// Typing with right Alt held, as Windows sends it (Ctrl+Alt), into a hidden text box.
#[cfg(test)]
pub(crate) mod right_alt {
    use super::*;

    pub fn hold(on: bool) {
        let mut keys = [0u8; 256];
        for vk in [VK_CONTROL, VK_LCONTROL, VK_MENU, VK_RMENU] {
            keys[vk.0 as usize] = if on { 0x80 } else { 0 };
        }
        // (This thread's own table: the keyboard itself is left alone.)
        unsafe { SetKeyboardState(&keys).unwrap() };
    }

    /// A text box with `text`, its first `sel` characters selected, and its window procedure `f`.
    pub fn field(class: PCWSTR, style: i32, text: &str, sel: isize, f: *const ()) -> (HWND, HWND, isize) {
        unsafe {
            let frame = CreateWindowExW(WINDOW_EX_STYLE(0), w!("STATIC"), w!(""), WS_POPUP, 0, 0, 300, 100, None, None, None, None).unwrap();
            let edit = CreateWindowExW(WINDOW_EX_STYLE(0), class, &windows::core::HSTRING::from(text), WS_CHILD | WINDOW_STYLE(style as u32), 0, 0, 280, 80, Some(frame), None, None, None).unwrap();
            SendMessageW(edit, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(sel)));
            let old = SetWindowLongPtrW(edit, GWLP_WNDPROC, f as isize);
            (frame, edit, old)
        }
    }

    /// The letter `c`, on key `vk`, typed into `edit`; what the box has then.
    pub fn letter(edit: HWND, vk: u8, c: char) -> String {
        unsafe {
            hold(true);
            SendMessageW(edit, WM_KEYDOWN, Some(WPARAM(vk as usize)), Some(LPARAM(1)));
            SendMessageW(edit, WM_CHAR, Some(WPARAM(c as usize)), Some(LPARAM(1)));
            hold(false);
            let mut buf = [0u16; 200];
            let n = GetWindowTextW(edit, &mut buf) as usize;
            String::from_utf16_lossy(&buf[..n])
        }
    }

    #[test]
    fn polish_letters_leave_the_rest_of_a_name() {
        // As renaming starts: the name selected, not its extension.
        let (frame, edit, old) = field(w!("EDIT"), ES_MULTILINE | ES_AUTOVSCROLL, "New Text Document.txt", 17, rename_proc as *const ());
        RENAME_OLD_PROC.with(|o| o.set(old));
        assert_eq!(letter(edit, b'A', 'ą'), "ą.txt");
        assert_eq!(letter(edit, b'C', 'ć'), "ąć.txt");
        assert_eq!(letter(edit, b'A', 'ą'), "ąćą.txt");
        unsafe {
            let _ = DestroyWindow(frame);
        }
    }
}

#[cfg(test)]
mod roll_prep_tests {
    use super::{header_h, layout, roll_height, roll_prep_bottom, roll_stack, BoxStyle, MonitorLayout, Rect};

    #[test]
    fn expanded_boxes_paint_last_and_receive_input_first() {
        let mut l = MonitorLayout::default();
        let ids = ["Apps", "Other roll", "New box"].map(|name| layout::create_box(&mut l, Rect::new(0.0, 0.0, 320.0, 200.0), name, BoxStyle::default()));
        let [apps, other, ordinary] = ids;
        let stack = roll_stack(&l.boxes, Some(apps), |b| b.id != ordinary);
        assert_eq!(stack.rev().map(|b| b.id).collect::<Vec<_>>(), [apps, other, ordinary]);
        let closing = roll_stack(&l.boxes, None, |b| b.id == apps);
        assert_eq!(closing.map(|b| b.id).collect::<Vec<_>>(), [other, ordinary, apps]);
        let closed = roll_stack(&l.boxes, None, |_| false);
        assert_eq!(closed.map(|b| b.id).collect::<Vec<_>>(), ids);
    }

    #[test]
    fn first_hover_prepares_the_painted_rows_and_at_most_one_more() {
        let row = 48.0;
        for y in [0.0, 620.0] {
            let b = Rect::new(0.0, y, 360.0, header_h() + 8.0 * row);
            for step in 1..=100 {
                let open = step as f32 / 100.0;
                let visible_end = b.y + roll_height(header_h(), b.h, open);
                let end = roll_prep_bottom(header_h(), b, b.h, open, row);
                assert!(end >= visible_end && end <= b.bottom());
                assert!((end - (visible_end + row).min(b.bottom())).abs() < 0.001);
            }
            assert!(roll_prep_bottom(header_h(), b, b.h, 0.02, row) < b.y + header_h() + 2.0 * row);
        }
    }
}

#[cfg(test)]
mod privacy_tests {
    use super::{privacy_weights, PrivacyFade};
    use std::time::{Duration, Instant};

    #[test]
    fn privacy_overlaps_without_extending_the_time_names_are_visible() {
        let start = Instant::now();
        let mut fade = PrivacyFade { phase: 0.0, last: start };
        assert_eq!(privacy_weights(fade.phase), (1.0, 0.0));
        for ms in 1..=255 {
            fade.step(start + Duration::from_millis(ms), true);
            let (name, bar) = privacy_weights(fade.phase);
            assert!(name + bar > 0.65);
            if ms >= 90 {
                assert!(name <= 0.00001);
            }
        }
        assert_eq!(privacy_weights(fade.phase), (0.0, 1.0));
    }

    #[test]
    fn privacy_reverses_from_the_last_frame() {
        let start = Instant::now();
        let mut fade = PrivacyFade { phase: 0.0, last: start };
        let turn = start + Duration::from_millis(55);
        assert!(fade.step(turn, true));
        let before = privacy_weights(fade.phase);
        assert!(fade.step(turn, false));
        assert_eq!(before, privacy_weights(fade.phase));
        assert!(!fade.step(turn + Duration::from_millis(60), false));
        assert_eq!(privacy_weights(fade.phase), (1.0, 0.0));
    }
}

impl App {
    /// Came up before Explorer had: its icon view (empty, but it takes the mouse) can come over our
    /// windows while it goes on starting. Back under them, for the first half minute.
    pub fn over_icons(&mut self) {
        self.over_icons_checks = self.over_icons_checks.saturating_sub(1);
        if self.over_icons_checks == 0 {
            unsafe {
                let _ = KillTimer(Some(self.msg_hwnd), T_OVER_ICONS);
            }
        }
        if !self.desktop_mode || self.is_above() {
            return;
        }
        let others = self.screens.iter().enumerate().filter(|(k, _)| *k != self.cur).map(|(_, s)| s.hwnd);
        for h in others.chain([self.hwnd]).filter(|h| !h.is_invalid()) {
            unsafe {
                if under_icons(hide::host(), h) {
                    log::info!("Explorer's icon view came over the desktop: back under it");
                    let _ = SetWindowPos(h, Some(HWND_TOP), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
                }
            }
        }
    }
}

/// Explorer's icon view is above `ours` in `parent`.
unsafe fn under_icons(parent: HWND, ours: HWND) -> bool {
    let view = hide::defview();
    let mut h = GetWindow(parent, GW_CHILD).unwrap_or_default();
    while !h.is_invalid() && h != ours {
        if h == view {
            return true;
        }
        h = GetWindow(h, GW_HWNDNEXT).unwrap_or_default();
    }
    false
}

fn matching_menu<T>(menu: Option<&(u32, T)>, id: Option<f64>) -> Option<&T> {
    menu.filter(|(active, _)| Some(f64::from(*active)) == id).map(|(_, ctx)| ctx)
}

#[cfg(test)]
mod audit_menu {
    use super::matching_menu;
    #[test]
    fn audit_late_menu_cannot_act_on_new_box() {
        let active = Some(&(42, "Games"));
        assert_eq!(matching_menu(active, Some(41.0)), None);
        assert_eq!(matching_menu(active, None), None);
        assert_eq!(matching_menu(active, Some(42.0)), Some(&"Games"));
    }
}
