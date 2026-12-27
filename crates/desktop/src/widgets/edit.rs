//! Typing into a widget on the desktop: a text box laid over it in the widget's colors and font,
//! so the caret, selecting with the mouse, Ctrl+Z and the clipboard all work. It tells the
//! widget's window when it is done (`WM_APP_WEDIT_END`).
//!
//! A note gets a compact formatting row over Windows' rich text box. It shows formatting
//! as it is typed and keeps it as a few marks (notefmt) when it closes, including when it loses
//! the focus or Esc is pressed. A to-do row or a note's title gets a one-line box: kept on
//! Enter (and a new task opens after a new one), dropped on Esc.

use super::motion::Tween;
use super::notefmt::{Ink, Kind, Line, Run};
use super::{Look, Widget};
use crate::app::App;
use crate::events::WM_APP_WEDIT_END;
use deskboxes_core::Rect;
use deskboxes_render as render;
use windows::Win32::Graphics::Direct2D::{self as d2, Common as com};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows_numerics::Vector2;
use std::cell::{Cell, RefCell};
use std::time::Instant;
use windows::core::{w, HSTRING, PCSTR, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::Controls::RichEdit::*;
use windows::Win32::UI::Controls::{EM_CHARFROMPOS, EM_LINEFROMCHAR, EM_LINEINDEX, EM_POSFROMCHAR, EM_REPLACESEL, EM_SETMARGINS, EM_SETSEL, NMHDR};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

/// What is being typed.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum EditWhat {
    Note,
    /// A task: the one at this index, or a new one (None).
    Task(Option<usize>),
    /// A note's title.
    Title,
}

pub struct WEdit {
    pub frame: HWND,
    pub edit: HWND,
    pub id: u32,
    pub what: EditWhat,
    field: Rect,
    font: HFONT,
    brush: HBRUSH,
}

/// The field's colors (COLORREF 0x00BBGGRR): its background, text, accent, text on the accent,
/// the button row's background, and the accent line's thickness.
#[derive(Clone, Copy)]
struct Colors {
    bg: u32,
    fg: u32,
    accent: u32,
    on_accent: u32,
    head: u32,
    light: bool,
    motion: bool,
    line: i32,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Btn {
    Bold,
    Italic,
    Strike,
    Heading,
    Bullets,
    Checks,
    Color,
    Swatch(Option<Ink>),
    More,
    Back,
    Done,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Page {
    Main,
    More,
    Colors,
}

const OPEN_S: f32 = 0.255;
const CLOSE_S: f32 = 0.215;

// Give the toolbar and the returning title separate turns on the same baseline.
fn exit_phases(t: f32) -> (f32, f32, f32) {
    let remaining = 1.0 - focus_extent(t);
    let slide = focus_extent((t * 2.0).min(1.0));
    let title = crate::app::ease_out(t * 2.0 - 1.0);
    (remaining, slide, title)
}

// Only the chrome survives focus loss. No window, caret, or user text is retained.
pub(super) struct EditExit {
    pub(super) id: u32,
    field: Rect,
    colors: Colors,
    line_width: f32,
    scale: f32,
    tools: Vec<ToolPaint>,
}

enum ToolPaint {
    Fill(render::RectF, f32, u32, f32),
    Glyph(Vector2, render::TextLayout, u32, f32),
}

fn rgb(v: u32) -> render::Color {
    render::rgba(v as u8, (v >> 8) as u8, (v >> 16) as u8, 1.0)
}


// One horizontal entrance, with the rightmost tool leading by up to 45 ms.
// Only paint moves; pointer targets and the caret are available immediately.
fn tool_entry(phase: f32, index: usize, count: usize) -> (f32, f32) {
    let delay = 0.18 * (count - 1 - index) as f32 / count.saturating_sub(1).max(1) as f32;
    let t = ((phase - delay) / 0.82).clamp(0.0, 1.0);
    (18.0 * (1.0 - crate::app::ease_out(t)), (t * 1.6).min(1.0))
}

fn focus_extent(phase: f32) -> f32 {
    phase * phase * (3.0 - 2.0 * phase)
}

#[derive(Clone, Copy)]
struct EditorPaint {
    frame: HWND,
    colors: Colors,
    brush: HBRUSH,
    monitor: isize,
    focus: Focus,
    painted_width: i32,
    /// A note's text, scrolled by the wheel (px), a notch's way and the time it takes.
    scroll: crate::glide::Glide,
    /// It was on its way in the last frame (one more puts it right there).
    scrolling: bool,
    notch: f32,
    scroll_s: f32,
}

/// The wheel over a note being written: its text glides, as the note itself does. (Left to it,
/// the text box jumps by lines.)
unsafe fn wheel(edit: HWND, notches: f32) {
    let mut at = POINT::default();
    SendMessageW(edit, EM_GETSCROLLPOS, None, Some(LPARAM(&mut at as *mut _ as isize)));
    let mut i = SCROLLINFO { cbSize: std::mem::size_of::<SCROLLINFO>() as u32, fMask: SIF_RANGE | SIF_PAGE, ..Default::default() };
    let most = if GetScrollInfo(edit, SB_VERT, &mut i).is_ok() { (i.nMax - i.nPage as i32).max(0) } else { 0 };
    let Some(state) = EDITOR.with(|v| {
        let mut v = v.borrow_mut();
        let e = v.as_mut()?;
        if !e.scroll.moving() {
            e.scroll = crate::glide::Glide::at(at.y as f32);
        }
        let to = (e.scroll.to() + notches * e.notch).clamp(0.0, most as f32);
        e.scroll.go(to, e.scroll_s);
        Some(*e)
    }) else { return };
    if state.scroll.moving() {
        crate::anim::editor_frames(state.monitor);
    } else {
        scroll_text(edit, state.scroll.to());
    }
}

unsafe fn scroll_text(edit: HWND, y: f32) {
    let to = POINT { x: 0, y: y.round() as i32 };
    SendMessageW(edit, EM_SETSCROLLPOS, None, Some(LPARAM(&to as *const _ as isize)));
    crate::glide::drawn("editor", to.y as f32);
}

#[derive(Clone, Copy, Default)]
enum Focus {
    #[default]
    Pending,
    Opening(Instant),
    Done,
}

impl Focus {
    fn moving(self) -> bool {
        !matches!(self, Self::Done)
    }

    /// Advance only when painting the strip, so its final frame cannot be
    /// consumed by a toolbar-only update. Return the inset at each end.
    fn inset(&mut self, now: Instant, motion: bool, width: i32) -> i32 {
        let start = match *self {
            Self::Pending => now,
            Self::Opening(start) => start,
            Self::Done => return 0,
        };
        let phase = now.saturating_duration_since(start).as_secs_f32() / OPEN_S;
        if !motion || phase >= 1.0 {
            *self = Self::Done;
            return 0;
        }
        *self = Self::Opening(start);
        (width as f32 * 0.5 * (1.0 - focus_extent(phase))).round() as i32
    }
}

struct ButtonMotion {
    hot: Tween,
    selected: Tween,
}

struct Bar {
    width: i32,
    head: i32,
    scale: f32,
    page: Page,
    btns: Vec<(RECT, Btn)>,
    hover: Option<usize>,
    motion: Vec<ButtonMotion>,
    painted: Vec<ToolPaint>,
    selection_dirty: bool,
    ink: Option<Ink>,
    reveal: Option<Instant>,
    tracking: bool,
    base: i32, // RichEdit text size in twips
    factory: d2::ID2D1Factory1,
    target: Option<d2::ID2D1DCRenderTarget>,
    icons: Vec<(Btn, render::TextLayout, render::RectF)>,
}

thread_local! {
    static OLD_PROC: Cell<isize> = const { Cell::new(0) };
    static EDITOR: RefCell<Option<EditorPaint>> = const { RefCell::new(None) };
    static BAR: RefCell<Option<Bar>> = const { RefCell::new(None) };
}

const CLASS: PCWSTR = w!("DeskboxesWidgetEdit");
/// A note's check box in its text box: ☐ and ☑, at a line's start.
const BOX: u16 = 0x2610;
const TICKED: u16 = 0x2611;
const CR: u16 = 13;
/// How much larger a heading is than the note's text.
pub const H1: f32 = 1.42;
pub const H2: f32 = 1.18;

fn colorref(c: deskboxes_render::Color) -> u32 {
    let b = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u32;
    b(c.b) << 16 | b(c.g) << 8 | b(c.r)
}

fn mixref(a: u32, b: u32, t: f32) -> u32 {
    let ch = |s: u32| {
        let (x, y) = ((a >> s) & 255, (b >> s) & 255);
        ((x as f32 + (y as f32 - x as f32) * t).round() as u32) << s
    };
    ch(0) | ch(8) | ch(16)
}

fn register() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| unsafe {
        let hinst = windows::Win32::System::LibraryLoader::GetModuleHandleW(None).unwrap_or_default();
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(frame_proc),
            hInstance: hinst.into(),
            lpszClassName: CLASS,
            hCursor: LoadCursorW(None, IDC_IBEAM).unwrap_or_default(),
            ..Default::default()
        };
        RegisterClassExW(&wc);
        let _ = windows::Win32::System::LibraryLoader::LoadLibraryW(w!("Msftedit.dll"));
    });
}

/// Paint only the native editor chrome on a display tick. The child edit
/// control owns its text, caret and selection; leave all three alone.
pub(crate) fn widget_edit_frame() {
    let Some(state) = EDITOR.with(|v| *v.borrow()) else { return };
    unsafe {
        let scrolls = state.scroll.moving();
        if scrolls || state.scrolling {
            if let Ok(edit) = GetWindow(state.frame, GW_CHILD) {
                scroll_text(edit, state.scroll.shown());
            }
            EDITOR.with(|v| {
                if let Some(e) = v.borrow_mut().as_mut() {
                    e.scrolling = scrolls;
                }
            });
        }
        // Toolbar hover never owns the bottom edge of the editor.
        if state.focus.moving() {
            let mut r = RECT::default();
            let _ = GetClientRect(state.frame, &mut r);
            r.top = r.bottom - state.colors.line;
            let _ = InvalidateRect(Some(state.frame), Some(&r), false);
        }
        if BAR.with(|bar| bar.borrow().is_some()) {
            bar_redraw(state.frame, false);
        }
        // A hidden editor can have no paintable region. Never spin on it.
        if !IsWindowVisible(state.frame).as_bool() || !UpdateWindow(state.frame).as_bool() {
            crate::anim::editor_frames(0);
        }
    }
}

impl App {
    /// Open the text box over widget `id`'s `at` (DIPs on this screen) with `text`, its text
    /// `size` DIPs high in the widget's font, starting `pad` in from the sides (a note's below
    /// its button row).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn widget_edit_open(&mut self, w: &Widget, what: EditWhat, at: Rect, pad: (f32, f32), text: &str, size: f32, look: &Look) {
        self.finish_editor(true, true);
        let origin = self.widget_rect(w);
        let field = at.offset(-origin.x, -origin.y);
        register();
        let multi = what == EditWhat::Note;
        let s = self.scale;
        let (x, y) = self.to_screen(deskboxes_core::Pt { x: at.x, y: at.y });
        let (fw, fh) = ((at.w * s).round() as i32, (at.h * s).round() as i32);
        // Its background: the widget's own glass as one solid color, a little lifted (a sticky
        // note: its paper).
        let base = if look.light { deskboxes_render::rgba(0xFB, 0xFB, 0xFB, 1.0) } else { deskboxes_render::rgba(0x1F, 0x1F, 0x1F, 1.0) };
        let paper = super::notes::paper(w);
        let tinted = match paper {
            Some(p) => p,
            None if look.bg == super::Bg::None => base,
            None => super::gfx::mix(base, deskboxes_render::Color { a: 1.0, ..look.tint }, (look.opacity * 0.55).min(0.55)),
        };
        let fg = deskboxes_render::Color { a: 1.0, ..look.fg };
        let fgref = colorref(if look.bg == super::Bg::None && !look.light && paper.is_none() { deskboxes_render::rgba(255, 255, 255, 1.0) } else { fg });
        let head = match paper {
            Some(p) => colorref(super::gfx::mix(p, deskboxes_render::rgba(0, 0, 0, 1.0), 0.05)),
            None => mixref(colorref(tinted), fgref, 0.05),
        };
        let motion = self.moves(w);
        let colors = Colors {
            motion,
            bg: colorref(tinted),
            fg: fgref,
            accent: colorref(look.accent),
            on_accent: colorref(look.on_accent),
            head,
            light: paper.is_some() || look.light,
            line: (2.0 * s).round().max(1.0) as i32,
        };
        let fam = if w.opt("font").is_empty() { "Segoe UI Variable Text".to_string() } else { w.opt("font").to_string() };
        unsafe {
            let Ok(frame) = CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_TOPMOST, CLASS, w!(""), WS_POPUP | WS_CLIPCHILDREN, x, y, fw, fh, Some(self.hwnd), None, None, None) else { return };
            let weight = match (what, w.opt("weight")) {
                (EditWhat::Note, "light") => 300,
                (EditWhat::Note, "semibold") => 600,
                (EditWhat::Note, "bold") => 700,
                (EditWhat::Title, _) => 400,
                _ => 400,
            };
            let font = CreateFontW(-((size * s).round() as i32), 0, 0, 0, weight, 0, 0, 0, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, CLEARTYPE_QUALITY, 0, &HSTRING::from(fam.as_str()));
            let line_px = {
                let dc = GetDC(Some(frame));
                let old = SelectObject(dc, font.into());
                let mut tm = TEXTMETRICW::default();
                let _ = GetTextMetricsW(dc, &mut tm);
                SelectObject(dc, old);
                ReleaseDC(Some(frame), dc);
                tm.tmHeight.max(1)
            };
            let (px, py) = ((pad.0 * s).round() as i32, (pad.1 * s).round() as i32);
            let head_px = if multi { (super::notes::HEAD_H * s).round() as i32 } else { 0 };
            // One line: in the row's middle. Many: under the buttons, to the bottom less the
            // accent line.
            let (ey, eh) = if multi { (head_px + py, (fh - head_px - py - colors.line - (6.0 * s) as i32).max(line_px)) } else { (((fh - line_px) / 2).max(0), line_px) };
            let ew = (fw - 2 * px).max(8);
            let edit = if multi {
                let align = match w.opt("align") {
                    "center" => ES_CENTER,
                    "right" => ES_RIGHT,
                    _ => ES_LEFT,
                };
                let es = align | ES_MULTILINE | ES_AUTOVSCROLL | ES_WANTRETURN | ES_NOHIDESEL;
                CreateWindowExW(WINDOW_EX_STYLE(0), w!("RICHEDIT50W"), w!(""), WS_CHILD | WS_VISIBLE | WS_VSCROLL | WINDOW_STYLE(es as u32 | ES_NOOLEDRAGDROP), px, ey, ew, eh, Some(frame), None, None, None)
            } else {
                let wt: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
                CreateWindowExW(WINDOW_EX_STYLE(0), w!("EDIT"), PCWSTR(wt.as_ptr()), WS_CHILD | WS_VISIBLE | WINDOW_STYLE(ES_AUTOHSCROLL as u32), px, ey, ew, eh, Some(frame), None, None, None)
            };
            let Ok(edit) = edit else {
                let _ = DestroyWindow(frame);
                let _ = DeleteObject(font.into());
                return;
            };
            SendMessageW(edit, WM_SETFONT, Some(WPARAM(font.0 as usize)), Some(LPARAM(0)));
            // The frame already supplies the padding. RichEdit's own left margin can select
            // an entire line and show a reverse arrow like a word processor.
            SendMessageW(edit, EM_SETMARGINS, Some(WPARAM(3)), Some(LPARAM(0)));
            if multi {
                SendMessageW(edit, EM_SETOPTIONS, Some(WPARAM(ECOOP_AND as usize)), Some(LPARAM(!ECO_SELECTIONBAR as isize)));
                SendMessageW(edit, EM_SETBKGNDCOLOR, Some(WPARAM(0)), Some(LPARAM(colors.bg as isize)));
                let mut cf = cf2();
                cf.Base.dwMask = CFM_COLOR;
                cf.Base.crTextColor = COLORREF(colors.fg);
                SendMessageW(edit, EM_SETCHARFORMAT, Some(WPARAM(SCF_DEFAULT as usize)), Some(LPARAM(&cf as *const _ as isize)));
                let base = default_height(edit);
                rich_load(edit, &super::notefmt::lines(text), base, &colors);
                SendMessageW(edit, 0x00C5 /* EM_LIMITTEXT */, Some(WPARAM(20_000)), Some(LPARAM(0)));
                let n = rich_text(edit).len() as i32;
                set_sel(edit, n, n);
                SendMessageW(edit, 0x00CD /* EM_EMPTYUNDOBUFFER */, None, None);
                SendMessageW(edit, EM_SETEVENTMASK, None, Some(LPARAM(ENM_SELCHANGE as isize)));
                BAR.with(|b| *b.borrow_mut() = Some(Bar::new(&self.gpu, fw, head_px, s, base)));
            } else {
                SendMessageW(edit, 0x00C5 /* EM_LIMITTEXT */, Some(WPARAM(300)), Some(LPARAM(0)));
                // Its text all picked.
                let n = text.encode_utf16().count() as isize;
                SendMessageW(edit, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(n)));
            }
            let brush = CreateSolidBrush(COLORREF(colors.bg));
            SetWindowLongPtrW(edit, GWLP_USERDATA, if multi { 1 } else { 2 });
            // Where "done" goes: our message window. (A popup's owner is the top-level window
            // over its parent: on the desktop that is Explorer's, which would drop it.)
            SetWindowLongPtrW(frame, GWLP_USERDATA, self.msg_hwnd.0 as isize);
            // A dark field: Windows' dark scroll bar.
            if super::gfx::lum(tinted) < 0.5 {
                let _ = windows::Win32::UI::Controls::SetWindowTheme(edit, w!("DarkMode_Explorer"), PCWSTR::null());
            }
            OLD_PROC.with(|o| o.set(SetWindowLongPtrW(edit, GWLP_WNDPROC, edit_proc as *const () as isize)));
            let monitor = crate::anim::monitor_of(frame);
            EDITOR.with(|c| *c.borrow_mut() = Some(EditorPaint { frame, colors, brush, monitor, focus: Focus::Pending, painted_width: 0, scroll: Default::default(), scrolling: false, notch: 48.0 * s, scroll_s: self.scroll_s() }));
            let corner = windows::Win32::Graphics::Dwm::DWMWCP_ROUND;
            let _ = windows::Win32::Graphics::Dwm::DwmSetWindowAttribute(frame, windows::Win32::Graphics::Dwm::DWMWA_WINDOW_CORNER_PREFERENCE, &corner as *const _ as _, 4);
            self.wid.edit = Some(WEdit { frame, edit, id: w.id, what, field, font, brush });
            let _ = ShowWindow(frame, SW_SHOWNOACTIVATE);
            // Present the native text and frame together, before the next desktop frame.
            let _ = RedrawWindow(Some(frame), None, None, RDW_UPDATENOW | RDW_ALLCHILDREN | RDW_INVALIDATE);
            let _ = SetForegroundWindow(frame);
            let _ = SetFocus(Some(edit));
        }
        log::info!("widget {}: typing ({what:?})", w.id);
        self.invalidate_local();
    }

    /// What the text box holds: a note's lines as its marks, else the text.
    fn widget_edit_text(e: &WEdit) -> String {
        unsafe {
            if e.what == EditWhat::Note {
                let base = BAR.with(|b| b.borrow().as_ref().map(|b| b.base)).unwrap_or_else(|| default_height(e.edit));
                let colors = EDITOR.with(|v| v.borrow().as_ref().expect("open note editor").colors);
                return super::notefmt::markup(&rich_read(e.edit, base, &colors));
            }
            let n = GetWindowTextLengthW(e.edit);
            let mut buf = vec![0u16; n as usize + 1];
            let got = GetWindowTextW(e.edit, &mut buf);
            String::from_utf16_lossy(&buf[..got as usize]).replace("\r\n", "\n").replace('\r', "\n")
        }
    }

    /// Close the text box: what was typed kept (`keep`) or dropped. Returns what it was for and
    /// the text.
    pub fn widget_edit_close(&mut self, keep: bool) -> Option<(u32, EditWhat, String)> {
        self.finish_editor(keep, false)
    }

    fn finish_editor(&mut self, keep: bool, animate: bool) -> Option<(u32, EditWhat, String)> {
        let e = self.wid.edit.take()?;
        let text = Self::widget_edit_text(&e);
        let state = EDITOR.with(|v| *v.borrow());
        let exit = state.filter(|s| animate && s.colors.motion && self.widget_by_id(e.id).is_some_and(|w| self.moves(w)))
            .map(|s| EditExit {
                id: e.id, field: e.field, colors: s.colors, scale: self.scale,
                line_width: s.painted_width as f32 / self.scale,
                tools: BAR.with(|v| v.borrow_mut().as_mut().map(|b| std::mem::take(&mut b.painted)).unwrap_or_default()),
            });
        unsafe {
            let _ = DestroyWindow(e.frame);
            BAR.with(|b| *b.borrow_mut() = None);
            let _ = DeleteObject(e.font.into());
            let _ = DeleteObject(e.brush.into());
        }
        self.invalidate_local();
        if keep {
            self.widget_typed(e.id, e.what, &text);
        }
        if let Some(exit) = exit {
            self.wid.edit_exit = Some(exit);
            self.anim_start(e.id, "edit_exit", CLOSE_S);
        }
        Some((e.id, e.what, text))
    }

    /// The text box is done: `how` 1 Enter (a task) or Done (a note), 0 Esc, 2 it lost the focus.
    pub fn widget_edit_end(&mut self, how: usize, source: isize) {
        let Some(e) = self.wid.edit.as_ref() else { return };
        // A posted focus loss can outlive the field that sent it, especially
        // when clicking straight into a different task. Never take focus back.
        if e.edit.0 as isize != source || (how == 2 && unsafe { GetFocus() } == e.edit) {
            return;
        }
        let what = e.what;
        let keep = how != 0 || what == EditWhat::Note;
        let id = e.id;
        let typed = self.finish_editor(keep, true);
        // Enter on a new task: another new one, as in a to-do list.
        if how == 1 && what == EditWhat::Task(None) && typed.map(|t| !t.2.trim().is_empty()).unwrap_or(false) {
            self.todo_add(id);
        } else if how != 2 {
            // Done or Escape can uncover the controls under a stationary mouse.
            self.update_widget_hover_at(self.cursor_dip());
        }
    }

    /// Draw under the saved content and return the opacity of the note header.
    pub(super) fn paint_editor_exit(&self, dc: &render::Dc, w: &Widget) -> render::R<f32> {
        use super::gfx::{alpha, rf};
        let Some(e) = self.wid.edit_exit.as_ref().filter(|e| e.id == w.id) else { return Ok(1.0) };
        let t = self.anim_t(w.id, "edit_exit");
        if t >= 1.0 {
            return Ok(1.0);
        }
        let field = e.field;
        let (remaining, slide, title) = exit_phases(t);
        render::fill_round(dc, rf(field), 8.0, alpha(rgb(e.colors.bg), remaining))?;
        let width = e.line_width.min(field.w - 10.0) * remaining;
        let h = e.colors.line as f32 / e.scale;
        if width > 0.0 {
            let line = render::rect(field.x + (field.w - width) * 0.5, field.bottom() - h, width, h);
            render::fill_round(dc, line, h * 0.5, alpha(rgb(e.colors.accent), 1.0 - t * t))?;
        }
        if e.tools.is_empty() {
            return Ok(1.0);
        }
        if slide >= 1.0 {
            return Ok(title);
        }
        let fade = 1.0 - slide;
        super::gfx::round_clipped(dc, &self.gpu.factory, field, 8.0, || {
            render::fill_rect(dc, render::rect(field.x, field.y, field.w, super::notes::HEAD_H), alpha(rgb(e.colors.head), fade))?;
            // (The line under it, as at rest.)
            render::fill_rect(dc, render::rect(field.x, field.y + super::notes::HEAD_H - 1.0, field.w, 1.0), alpha(rgb(e.colors.fg), 0.08 * fade))?;
            render::translated(dc, field.x + 16.0 * slide, field.y, || {
                render::scaled(dc, 0.0, 0.0, 1.0 / e.scale, || {
                    for op in &e.tools {
                        match op {
                            ToolPaint::Fill(rect, radius, color, a) => render::fill_round(dc, *rect, *radius, alpha(rgb(*color), a * fade))?,
                            ToolPaint::Glyph(p, layout, color, a) => render::draw_text(dc, layout, p.X, p.Y, alpha(rgb(*color), a * fade))?,
                        }
                    }
                    Ok(())
                })
            })
        })?;
        Ok(title)
    }

    /// Whether widget `id`'s `what` is being typed into now (it is not drawn under the box).
    pub(super) fn editing(&self, id: u32) -> Option<EditWhat> {
        self.wid.edit.as_ref().filter(|e| e.id == id).map(|e| e.what)
    }
}

// ---------------------------------------------------------------- the rich text box

fn cf2() -> CHARFORMAT2W {
    let mut cf = CHARFORMAT2W::default();
    cf.Base.cbSize = std::mem::size_of::<CHARFORMAT2W>() as u32;
    cf
}

fn pf2() -> PARAFORMAT2 {
    let mut pf = PARAFORMAT2::default();
    pf.Base.cbSize = std::mem::size_of::<PARAFORMAT2>() as u32;
    pf
}

unsafe fn set_sel(e: HWND, a: i32, b: i32) {
    let r = CHARRANGE { cpMin: a, cpMax: b };
    SendMessageW(e, EM_EXSETSEL, None, Some(LPARAM(&r as *const _ as isize)));
}

unsafe fn sel(e: HWND) -> (i32, i32) {
    let mut r = CHARRANGE::default();
    SendMessageW(e, EM_EXGETSEL, None, Some(LPARAM(&mut r as *mut _ as isize)));
    (r.cpMin.min(r.cpMax), r.cpMin.max(r.cpMax))
}

/// The box's text, paragraphs ended by "\r" (places as the box counts them).
unsafe fn rich_text(e: HWND) -> Vec<u16> {
    let gl = GETTEXTLENGTHEX { flags: GTL_NUMCHARS | GTL_PRECISE, codepage: 1200 };
    let n = SendMessageW(e, EM_GETTEXTLENGTHEX, Some(WPARAM(&gl as *const _ as usize)), None).0.max(0) as usize;
    let mut buf = vec![0u16; n + 1];
    let gt = GETTEXTEX { cb: ((n + 1) * 2) as u32, flags: GT_DEFAULT, codepage: 1200, lpDefaultChar: PCSTR::null(), lpUsedDefChar: std::ptr::null_mut() };
    let got = SendMessageW(e, EM_GETTEXTEX, Some(WPARAM(&gt as *const _ as usize)), Some(LPARAM(buf.as_mut_ptr() as isize))).0.max(0) as usize;
    buf.truncate(got.min(n));
    // (A line break typed with Shift+Enter: a line of its own here.)
    for c in buf.iter_mut() {
        if *c == 11 || *c == 10 {
            *c = CR;
        }
    }
    buf
}

/// The paragraphs over `a`..`b`: (start, end before its "\r").
fn paras(t: &[u16], a: i32, b: i32) -> Vec<(i32, i32)> {
    let mut v = vec![];
    let mut start = 0i32;
    for (i, c) in t.iter().chain(std::iter::once(&CR)).enumerate() {
        if *c == CR {
            let end = i as i32;
            if end >= a && start <= b {
                v.push((start, end));
            }
            start = end + 1;
        }
    }
    v
}

unsafe fn sel_fmt(e: HWND) -> CHARFORMAT2W {
    let mut cf = cf2();
    SendMessageW(e, EM_GETCHARFORMAT, Some(WPARAM(SCF_SELECTION as usize)), Some(LPARAM(&mut cf as *mut _ as isize)));
    cf
}

unsafe fn set_fmt(e: HWND, mask: CFM_MASK, effects: u32, height: Option<i32>) {
    let mut cf = cf2();
    cf.Base.dwMask = mask;
    cf.Base.dwEffects = CFE_EFFECTS(effects);
    if let Some(h) = height {
        cf.Base.dwMask = CFM_MASK(mask.0 | CFM_SIZE.0);
        cf.Base.yHeight = h;
    }
    SendMessageW(e, EM_SETCHARFORMAT, Some(WPARAM(SCF_SELECTION as usize)), Some(LPARAM(&cf as *const _ as isize)));
}

impl Colors {
    fn ink(&self, ink: Option<Ink>) -> u32 {
        let Some(ink) = ink else { return self.fg };
        let color = colorref(super::notes::ink_color(ink, self.light));
        // Keep a custom widget foreground distinguishable from an explicit ink in RichEdit.
        if color == self.fg { color ^ 1 } else { color }
    }

    fn ink_of(&self, cf: &CHARFORMAT2W) -> Option<Ink> {
        Ink::ALL.into_iter().find(|i| self.ink(Some(*i)) == cf.Base.crTextColor.0)
    }
}

unsafe fn set_ink(e: HWND, color: u32) {
    let mut cf = cf2();
    cf.Base.dwMask = CFM_COLOR;
    cf.Base.crTextColor = COLORREF(color);
    SendMessageW(e, EM_SETCHARFORMAT, Some(WPARAM(SCF_SELECTION as usize)), Some(LPARAM(&cf as *const _ as isize)));
}

unsafe fn para_fmt(e: HWND) -> PARAFORMAT2 {
    let mut pf = pf2();
    SendMessageW(e, EM_GETPARAFORMAT, None, Some(LPARAM(&mut pf as *mut _ as isize)));
    pf
}

unsafe fn set_bullets(e: HWND, on: bool, base: i32) {
    let mut pf = pf2();
    pf.Base.dwMask = PARAFORMAT_MASK(PFM_NUMBERING.0 | PFM_OFFSET.0);
    pf.Base.wNumbering = if on { PFN_BULLET } else { PARAFORMAT_NUMBERING(0) };
    pf.Base.dxOffset = if on { base * 6 / 5 } else { 0 };
    SendMessageW(e, EM_SETPARAFORMAT, None, Some(LPARAM(&pf as *const _ as isize)));
}

unsafe fn replace(e: HWND, a: i32, b: i32, with: &str) {
    set_sel(e, a, b);
    let w: Vec<u16> = with.encode_utf16().chain(std::iter::once(0)).collect();
    SendMessageW(e, EM_REPLACESEL, Some(WPARAM(1)), Some(LPARAM(w.as_ptr() as isize)));
}

/// The note's text size in the box (twips), as it took the note's font.
unsafe fn default_height(e: HWND) -> i32 {
    let mut cf = cf2();
    SendMessageW(e, EM_GETCHARFORMAT, Some(WPARAM(SCF_DEFAULT as usize)), Some(LPARAM(&mut cf as *mut _ as isize)));
    cf.Base.yHeight.max(100)
}

fn head_height(base: i32, level: u8) -> i32 {
    (base as f32 * if level == 1 { H1 } else { H2 }).round() as i32
}

/// A heading's level from its text size.
fn level_of(height: i32, base: i32) -> u8 {
    let k = height as f32 / base.max(1) as f32;
    if k > (H1 + H2) / 2.0 {
        1
    } else if k > (1.0 + H2) / 2.0 {
        2
    } else {
        0
    }
}

/// Styled words' places in the box.
type Spans<'a> = Vec<(i32, i32, &'a Run)>;

/// A note's lines into the box, formatted.
unsafe fn rich_load(e: HWND, v: &[Line], base: i32, colors: &Colors) {
    let mut text: Vec<u16> = vec![];
    // (Each line: where it starts and ends, and its styled words.)
    let mut at: Vec<(i32, i32, Spans)> = vec![];
    for (n, l) in v.iter().enumerate() {
        if n > 0 {
            text.push(CR);
        }
        let start = text.len() as i32;
        if let Kind::Check(d) = l.kind {
            text.extend([if d { TICKED } else { BOX }, 32]);
        }
        let mut runs = vec![];
        for r in &l.runs {
            let a = text.len() as i32;
            text.extend(r.text.encode_utf16());
            runs.push((a, text.len() as i32, r));
        }
        at.push((start, text.len() as i32, runs));
    }
    text.push(0);
    SendMessageW(e, WM_SETTEXT, None, Some(LPARAM(text.as_ptr() as isize)));
    for (l, (start, end, runs)) in v.iter().zip(&at) {
        for (a, b, r) in runs {
            let fx = (if r.b { CFE_BOLD.0 } else { 0 }) | (if r.i { CFE_ITALIC.0 } else { 0 }) | (if r.s { CFE_STRIKEOUT.0 } else { 0 });
            if r.ink.is_some() {
                set_sel(e, *a, *b);
                set_ink(e, colors.ink(r.ink));
            }
            if fx != 0 {
                set_sel(e, *a, *b);
                set_fmt(e, CFM_MASK(CFM_BOLD.0 | CFM_ITALIC.0 | CFM_STRIKEOUT.0), fx, None);
            }
        }
        match l.kind {
            Kind::H1 | Kind::H2 => {
                set_sel(e, *start, *end);
                set_fmt(e, CFM_BOLD, CFE_BOLD.0, Some(head_height(base, if l.kind == Kind::H1 { 1 } else { 2 })));
            }
            Kind::Bullet => {
                set_sel(e, *start, *start);
                set_bullets(e, true, base);
            }
            _ => {}
        }
    }
}

/// The box's text as a note's lines.
unsafe fn rich_read(e: HWND, base: i32, colors: &Colors) -> Vec<Line> {
    let keep = sel(e);
    SendMessageW(e, EM_SETEVENTMASK, None, Some(LPARAM(0)));
    let t = rich_text(e);
    let mut out = vec![];
    for (ps, pe) in paras(&t, 0, t.len() as i32) {
        let units = &t[ps as usize..pe as usize];
        set_sel(e, ps, ps);
        let bullet = para_fmt(e).Base.wNumbering == PFN_BULLET;
        // Each letter's style: the paragraph's when all of it has one (asked once), else letter
        // by letter.
        let style = |cf: &CHARFORMAT2W| {
            let fx = cf.Base.dwEffects.0;
            (fx & CFE_BOLD.0 != 0, fx & CFE_ITALIC.0 != 0, fx & CFE_STRIKEOUT.0 != 0, cf.Base.yHeight, colors.ink_of(cf))
        };
        set_sel(e, ps, pe);
        let whole = sel_fmt(e);
        let same = CFM_BOLD.0 | CFM_ITALIC.0 | CFM_STRIKEOUT.0 | CFM_SIZE.0 | CFM_COLOR.0;
        let mut styles = vec![];
        if pe > ps && whole.Base.dwMask.0 & same == same {
            styles = vec![style(&whole); (pe - ps) as usize];
        } else {
            for k in ps..pe {
                set_sel(e, k, k + 1);
                styles.push(style(&sel_fmt(e)));
            }
        }
        let (kind, skip) = match units.first() {
            Some(&c) if c == BOX || c == TICKED => (Kind::Check(c == TICKED), if units.get(1) == Some(&32) { 2 } else { 1 }),
            _ if bullet => (Kind::Bullet, 0),
            _ => match styles.first().map(|s| level_of(s.3, base)) {
                Some(1) => (Kind::H1, 0),
                Some(2) => (Kind::H2, 0),
                _ => (Kind::Plain, 0),
            },
        };
        let head = matches!(kind, Kind::H1 | Kind::H2);
        let mut runs = Vec::new();
        let mut start = skip;
        while start < units.len() {
            let (b, i, s, _, ink) = styles[start];
            let mut end = start + 1;
            while end < units.len() && styles[end] == styles[start] {
                end += 1;
            }
            runs.push(Run { text: String::from_utf16_lossy(&units[start..end]), b: b && !head, i, s, ink });
            start = end;
        }
        out.push(Line { kind, runs });
    }
    // (No empty lines left at the end.)
    while out.last().is_some_and(|l: &Line| l.kind == Kind::Plain && l.text().trim().is_empty()) {
        out.pop();
    }
    set_sel(e, keep.0, keep.1);
    out
}

/// Whether button `b` is on for what is picked now.
unsafe fn active(e: HWND, b: Btn, base: i32) -> bool {
    active_format(e, b, base, &sel_fmt(e))
}

unsafe fn active_format(e: HWND, b: Btn, base: i32, cf: &CHARFORMAT2W) -> bool {
    let has = |m: CFM_MASK, f: CFE_EFFECTS| cf.Base.dwMask.0 & m.0 != 0 && cf.Base.dwEffects.0 & f.0 != 0;
    match b {
        Btn::Bold => has(CFM_BOLD, CFE_BOLD),
        Btn::Italic => has(CFM_ITALIC, CFE_ITALIC),
        Btn::Strike => has(CFM_STRIKEOUT, CFE_STRIKEOUT),
        Btn::Heading => cf.Base.dwMask.0 & CFM_SIZE.0 != 0 && level_of(cf.Base.yHeight, base) > 0,
        Btn::Bullets => para_fmt(e).Base.wNumbering == PFN_BULLET,
        Btn::Checks => {
            let t = rich_text(e);
            let (a, b) = sel(e);
            paras(&t, a, b).first().is_some_and(|(s, _)| matches!(t.get(*s as usize), Some(&c) if c == BOX || c == TICKED))
        }
        _ => false,
    }
}

/// What button `b` does to the box `e`.
unsafe fn act(e: HWND, b: Btn, base: i32) {
    let (a, z) = sel(e);
    match b {
        Btn::Bold | Btn::Italic | Btn::Strike => {
            let (m, f) = match b {
                Btn::Bold => (CFM_BOLD, CFE_BOLD),
                Btn::Italic => (CFM_ITALIC, CFE_ITALIC),
                _ => (CFM_STRIKEOUT, CFE_STRIKEOUT),
            };
            let on = active(e, b, base);
            set_fmt(e, m, if on { 0 } else { f.0 }, None);
        }
        Btn::Heading => {
            // Plain, a heading, a smaller one, plain again.
            let t = rich_text(e);
            let ps = paras(&t, a, z);
            let now = {
                set_sel(e, ps.first().map(|p| p.0).unwrap_or(a), ps.first().map(|p| p.1.max(p.0 + 1)).unwrap_or(a));
                let cf = sel_fmt(e);
                level_of(cf.Base.yHeight, base)
            };
            let next = match now {
                0 => 1,
                1 => 2,
                _ => 0,
            };
            for (s, en) in &ps {
                set_sel(e, *s, *en);
                set_fmt(e, CFM_BOLD, if next > 0 { CFE_BOLD.0 } else { 0 }, Some(if next > 0 { head_height(base, next) } else { base }));
            }
            set_sel(e, a, z);
            // (An empty line: what is typed next is the heading.)
            if a == z {
                set_fmt(e, CFM_BOLD, if next > 0 { CFE_BOLD.0 } else { 0 }, Some(if next > 0 { head_height(base, next) } else { base }));
            }
        }
        Btn::Bullets => {
            let on = active(e, b, base);
            set_bullets(e, !on, base);
        }
        Btn::Checks => {
            let t = rich_text(e);
            let ps = paras(&t, a, z);
            let has = |s: i32| matches!(t.get(s as usize), Some(&c) if c == BOX || c == TICKED);
            let all = ps.iter().all(|(s, _)| has(*s));
            let mut shift = 0i32;
            for (s, _) in ps.iter().rev() {
                if all {
                    let n = if t.get(*s as usize + 1) == Some(&32) { 2 } else { 1 };
                    replace(e, *s, *s + n, "");
                    shift -= n;
                } else if !has(*s) {
                    replace(e, *s, *s, "\u{2610} ");
                    shift += 2;
                }
            }
            if !all {
                let first_s = ps.first().map(|p| p.0).unwrap_or(a);
                let last_e = (ps.last().map(|p| p.1).unwrap_or(z) + shift).max(first_s);
                set_sel(e, first_s, last_e);
                set_bullets(e, false, base);
            }
            let nz = (z + shift).max(0);
            let na = (a + if all { -2 } else { 2 }).max(0).min(nz);
            set_sel(e, na, nz);
        }
        _ => {}
    }
}

/// Keep the main tools easy to hit on a small note by moving secondary commands under More.
fn buttons(width: i32, head: i32, scale: f32, page: Page) -> Vec<(RECT, Btn)> {
    use Btn::*;
    let px = |n: f32| (n * scale).round() as i32;
    let narrow = width < px(228.0);
    let list: &[Btn] = match page {
        Page::Main if narrow => &[Bold, Color, More, Done],
        Page::Main => &[Bold, Italic, Color, Checks, More, Done],
        Page::More if narrow => &[Back, Italic, Strike, Heading, Bullets, Checks],
        Page::More => &[Back, Strike, Heading, Bullets],
        Page::Colors => &[Back, Swatch(None), Swatch(Some(Ink::Red)), Swatch(Some(Ink::Amber)), Swatch(Some(Ink::Green)), Swatch(Some(Ink::Blue))],
    };
    let n = list.len() as i32;
    let margin = px(if narrow { 6.0 } else { 10.0 });
    let gap = px(if narrow { 1.0 } else { 3.0 });
    let bw = px(32.0).min((width - 2 * margin - (n - 1) * gap) / n);
    let bh = px(30.0);
    let top = (head - bh) / 2;
    list.iter().enumerate().map(|(i, btn)| {
        let left = if *btn == Done { width - margin - bw } else { margin + (bw + gap) * i as i32 };
        (RECT { left, top, right: left + bw, bottom: top + bh }, *btn)
    }).collect()
}

impl Bar {
    fn new(gpu: &render::Gpu, width: i32, head: i32, scale: f32, base: i32) -> Self {
        let mut icons = vec![];
        for (btn, glyph) in [
            (Btn::Bold, "\u{E8DD}"), (Btn::Italic, "\u{E8DB}"), (Btn::Color, "A"),
            (Btn::Strike, "\u{EDE0}"), (Btn::Heading, "H"), (Btn::Bullets, "\u{E8FD}"),
            (Btn::Checks, "\u{E9D5}"), (Btn::More, "\u{E712}"), (Btn::Back, "\u{E72B}"), (Btn::Done, "\u{E73E}"),
        ] {
            let letter = matches!(btn, Btn::Color | Btn::Heading);
            let font = if letter { gpu.text_format_weight("Segoe UI Variable Text", 15.0 * scale, 650) }
                else { gpu.text_format("Segoe Fluent Icons", 15.0 * scale, false) };
            if let Ok(layout) = font.and_then(|tf| gpu.label_uncached(&tf, glyph, head as f32, head as f32, 1, false)) {
                if let Some(ink) = render::ink_rect(&layout) {
                    icons.push((btn, layout, ink));
                }
            }
        }
        Self {
            width, head, scale, base, icons, page: Page::Main, btns: buttons(width, head, scale, Page::Main),
            motion: Vec::new(), painted: Vec::new(), selection_dirty: true, ink: None,
            reveal: None,
            hover: None, tracking: false, factory: gpu.factory.clone(), target: None,
        }
    }

    fn show(&mut self, page: Page) {
        self.page = page;
        self.btns = buttons(self.width, self.head, self.scale, page);
        self.hover = None;
        self.motion.clear();
        self.selection_dirty = true;
        self.reveal = None;
    }

    // Reading the checklist state can scan the whole note. Do this on a
    // selection/format change only, never on a frame of the hover animation.
    unsafe fn sync_buttons(&mut self, edit: HWND, c: &Colors, now: Instant) {
        if !self.selection_dirty {
            return;
        }
        self.selection_dirty = false;
        let cf = sel_fmt(edit);
        self.ink = c.ink_of(&cf);
        for (i, (_, btn)) in self.btns.iter().enumerate() {
            let on = match btn {
                Btn::Swatch(color) => cf.Base.dwMask.0 & CFM_COLOR.0 != 0 && *color == self.ink,
                Btn::Bold | Btn::Italic | Btn::Strike | Btn::Heading | Btn::Bullets | Btn::Checks => active_format(edit, *btn, self.base, &cf),
                _ => false,
            };
            let target = if on { 1.0 } else { 0.0 };
            if let Some(state) = self.motion.get_mut(i) {
                state.selected.retarget(target, now, if c.motion { super::HOVER_S } else { 0.0 });
            } else {
                self.motion.push(ButtonMotion {
                    hot: Tween::new(0.0, 0.0, now, 0.0),
                    selected: Tween::new(target, target, now, 0.0),
                });
            }
        }
    }

    unsafe fn paint(&mut self, dc: HDC, edit: HWND, c: &Colors) -> render::R<bool> {
        let now = Instant::now();
        self.sync_buttons(edit, c, now);
        if self.target.is_none() {
            self.target = Some(self.factory.CreateDCRenderTarget(&d2::D2D1_RENDER_TARGET_PROPERTIES {
                pixelFormat: com::D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: com::D2D1_ALPHA_MODE_IGNORE },
                dpiX: 96.0, dpiY: 96.0, ..Default::default()
            })?);
        }
        let rt = self.target.as_ref().unwrap();
        rt.BindDC(dc, &RECT { left: 0, top: 0, right: self.width, bottom: self.head })?;
        let brush = rt.CreateSolidColorBrush(&rgb(c.fg), None)?;
        let painted = &mut self.painted;
        painted.clear();
        let s = self.scale;
        let ink = self.ink;
        rt.BeginDraw();
        rt.SetTextAntialiasMode(d2::D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
        rt.Clear(Some(&rgb(c.head)));
        brush.SetColor(&rgb(mixref(c.head, c.fg, 0.12)));
        rt.FillRectangle(&render::rect(0.0, (self.head - 1) as f32, self.width as f32, 1.0), &brush);
        // Start after the render target and text layouts are ready.
        let phase = if c.motion { self.reveal.get_or_insert_with(Instant::now).elapsed().as_secs_f32() / OPEN_S } else { 1.0 };
        let mut moving = phase < 1.0;
        for (i, (r, btn)) in self.btns.iter().enumerate() {
            let (offset, opacity) = tool_entry(phase, i, self.btns.len());
            let mut fill = |rect, radius, color| painted.push(ToolPaint::Fill(rect, radius, color, opacity));
            let dx = offset * s;
            let (x, y) = ((r.left + r.right) as f32 * 0.5 + dx, (r.top + r.bottom) as f32 * 0.5);
            let rect = render::rect(r.left as f32 + dx, r.top as f32, (r.right - r.left) as f32, (r.bottom - r.top) as f32);
            let motion = &mut self.motion[i];
            motion.hot.retarget(if self.hover == Some(i) { 1.0 } else { 0.0 }, now, if c.motion { super::HOVER_S } else { 0.0 });
            let hot = motion.hot.at(now);
            let selected = motion.selected.at(now);
            moving |= motion.hot.phase(now) < 1.0 || motion.selected.phase(now) < 1.0;
            let fg = if *btn == Btn::Done {
                fill(rect, 8.0 * s, mixref(c.accent, c.fg, 0.15 * hot));
                c.on_accent
            } else {
                if selected + hot > 0.0 {
                    let hover = mixref(c.head, c.fg, 0.1 * hot);
                    let active = mixref(c.head, c.accent, 0.26 + 0.12 * hot);
                    fill(rect, 8.0 * s, mixref(hover, active, selected));
                }
                c.fg
            };
            if let Btn::Swatch(color) = btn {
                let radius = (6.0 + opacity + 0.8 * hot) * s;
                fill(render::rect(x - radius, y - radius, 2.0 * radius, 2.0 * radius), radius, c.ink(*color));
                if selected > 0.0 {
                    let dot = 2.5 * s * selected;
                    fill(render::rect(x - dot, y - dot, 2.0 * dot, 2.0 * dot), dot, c.head);
                }
                continue;
            }
            if *btn == Btn::Color {
                if ink.is_some() {
                    fill(render::rect(x - 7.0 * s, y + 5.0 * s, 14.0 * s, 3.0 * s), 1.5 * s, c.ink(ink));
                } else {
                    for (n, sample) in Ink::ALL.into_iter().enumerate() {
                        fill(render::rect(x + (n as f32 * 4.0 - 8.0) * s, y + 5.0 * s, 4.0 * s, 3.0 * s), s, c.ink(Some(sample)));
                    }
                }
            }
            if let Some((_, layout, bounds)) = self.icons.iter().find(|(k, ..)| k == btn) {
                // Align the visible ink, including asymmetric bearings in Segoe Fluent Icons.
                let origin = Vector2 {
                    X: x - (bounds.left + bounds.right) * 0.5,
                    Y: y - (bounds.top + bounds.bottom) * 0.5 - if *btn == Btn::Color { 2.0 * s } else { 0.0 },
                };
                painted.push(ToolPaint::Glyph(origin, layout.clone(), fg, opacity));
            }
        }
        // Keep the last frame for the handoff, even midway through opening or switching palettes.
        for op in painted.iter() {
            match op {
                ToolPaint::Fill(rect, radius, color, a) => {
                    brush.SetOpacity(*a);
                    brush.SetColor(&rgb(*color));
                    rt.FillRoundedRectangle(&d2::D2D1_ROUNDED_RECT { rect: *rect, radiusX: *radius, radiusY: *radius }, &brush);
                }
                ToolPaint::Glyph(origin, layout, color, a) => {
                    brush.SetOpacity(*a);
                    brush.SetColor(&rgb(*color));
                    rt.DrawTextLayout(*origin, layout, &brush, d2::D2D1_DRAW_TEXT_OPTIONS_NO_SNAP);
                }
            }
        }
        rt.EndDraw(None, None)?;
        Ok(moving)
    }
}

unsafe fn paint_bar(dc: HDC, frame: HWND, c: &Colors) -> bool {
    let Ok(edit) = GetWindow(frame, GW_CHILD) else { return false };
    BAR.with(|bb| {
        let mut bar = bb.borrow_mut();
        let Some(bar) = bar.as_mut() else { return false };
        match bar.paint(dc, edit, c) {
            Ok(moving) => moving,
            Err(err) => {
                bar.target = None;
                log::warn!("Drawing note toolbar: {err}");
                false
            }
        }
    })
}

fn show_page(page: Page) {
    BAR.with(|bb| {
        if let Some(bar) = bb.borrow_mut().as_mut() {
            bar.show(page);
        }
    });
}

fn bar_hit(x: i32, y: i32) -> Option<(usize, Btn)> {
    BAR.with(|b| {
        let b = b.borrow();
        let b = b.as_ref()?;
        b.btns.iter().enumerate().find(|(_, (r, _))| x >= r.left && x < r.right && y >= r.top && y < r.bottom).map(|(i, (_, k))| (i, *k))
    })
}

fn in_bar(y: i32) -> bool {
    BAR.with(|b| b.borrow().as_ref().is_some_and(|b| y < b.head))
}

unsafe fn bar_redraw(frame: HWND, selection_dirty: bool) {
    let head = BAR.with(|b| b.borrow_mut().as_mut().map(|b| {
        b.selection_dirty |= selection_dirty;
        b.head
    })).unwrap_or(0);
    let mut r = RECT::default();
    let _ = GetClientRect(frame, &mut r);
    r.bottom = head;
    let _ = InvalidateRect(Some(frame), Some(&r), false);
}

extern "system" fn frame_proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        let state = EDITOR.with(|v| *v.borrow());
        let (mx, my) = ((l.0 & 0xFFFF) as i16 as i32, ((l.0 >> 16) & 0xFFFF) as i16 as i32);
        match m {
            WM_ERASEBKGND => return LRESULT(1),
            // Alt+F4: kept, as when it loses the focus.
            WM_CLOSE => {
                let owner = HWND(GetWindowLongPtrW(h, GWLP_USERDATA) as _);
                if let Ok(e) = GetWindow(h, GW_CHILD) {
                    let _ = PostMessageW(Some(owner), WM_APP_WEDIT_END, WPARAM(1), LPARAM(e.0 as isize));
                }
                return LRESULT(0);
            }
            WM_NCDESTROY => {
                crate::anim::editor_frames(0);
                EDITOR.with(|state| *state.borrow_mut() = None);
            }
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let dc = BeginPaint(h, &mut ps);
                if let Some(EditorPaint { colors: c, brush, monitor, mut focus, scroll, scrolling, .. }) = state {
                    let mut r = RECT::default();
                    let _ = GetClientRect(h, &mut r);
                    // The toolbar, field background and focus strip own disjoint pixels.
                    // Never clear the strip ahead of a Direct2D toolbar blit.
                    let head = BAR.with(|b| b.borrow().as_ref().map_or(0, |bar| bar.head));
                    let strip = RECT { top: r.bottom - c.line, ..r };
                    if ps.rcPaint.bottom > head && ps.rcPaint.top < strip.top {
                        FillRect(dc, &RECT { top: head, bottom: strip.top, ..r }, brush);
                    }
                    if ps.rcPaint.bottom > strip.top {
                        let inset = focus.inset(Instant::now(), c.motion, r.right);
                        EDITOR.with(|v| {
                            if let Some(editor) = v.borrow_mut().as_mut() {
                                editor.focus = focus;
                                editor.painted_width = r.right - 2 * inset;
                            }
                        });
                        if inset > 0 {
                            FillRect(dc, &RECT { right: inset, ..strip }, brush);
                            FillRect(dc, &RECT { left: r.right - inset, ..strip }, brush);
                        }
                        let line = CreateSolidBrush(COLORREF(c.accent));
                        FillRect(dc, &RECT { left: inset, right: r.right - inset, ..strip }, line);
                        let _ = DeleteObject(line.into());
                    }
                    let moving = paint_bar(dc, h, &c);
                    crate::anim::editor_frames(if moving || focus.moving() || scrolling || scroll.moving() { monitor } else { 0 });
                }
                let _ = EndPaint(h, &ps);
                return LRESULT(0);
            }
            // (Over its buttons or edges.)
            WM_MOUSEWHEEL => {
                if let Ok(e) = GetWindow(h, GW_CHILD) {
                    return SendMessageW(e, m, Some(w), Some(l));
                }
            }
            WM_CTLCOLOREDIT => {
                if let Some(EditorPaint { colors: c, brush, .. }) = state {
                    let hdc = HDC(w.0 as _);
                    SetTextColor(hdc, COLORREF(c.fg));
                    SetBkColor(hdc, COLORREF(c.bg));
                    return LRESULT(brush.0 as isize);
                }
            }
            WM_NOTIFY => {
                let n = &*(l.0 as *const NMHDR);
                if n.code == EN_SELCHANGE {
                    bar_redraw(h, true);
                }
            }
            WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
            WM_SETCURSOR if (l.0 & 0xFFFF) as u32 == HTCLIENT => {
                let mut p = POINT::default();
                let _ = GetCursorPos(&mut p);
                let _ = ScreenToClient(h, &mut p);
                if BAR.with(|b| b.borrow().is_some()) {
                    SetCursor(LoadCursorW(None, if in_bar(p.y) { IDC_ARROW } else { IDC_IBEAM }).ok());
                    return LRESULT(1);
                }
            }
            WM_MOUSEMOVE => {
                let hit = bar_hit(mx, my).map(|(i, _)| i);
                let (changed, track) = BAR.with(|b| {
                    let mut b = b.borrow_mut();
                    let Some(b) = b.as_mut() else { return (false, false) };
                    let changed = b.hover != hit;
                    b.hover = hit;
                    let track = !b.tracking;
                    b.tracking = true;
                    (changed, track)
                });
                if track {
                    let mut t = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 };
                    let _ = TrackMouseEvent(&mut t);
                }
                if changed {
                    bar_redraw(h, false);
                }
                return LRESULT(0);
            }
            0x02A3 /* WM_MOUSELEAVE */ => {
                BAR.with(|b| {
                    if let Some(b) = b.borrow_mut().as_mut() {
                        b.hover = None;
                        b.tracking = false;
                    }
                });
                bar_redraw(h, false);
                return LRESULT(0);
            }
            WM_LBUTTONDOWN => {
                let edit = GetWindow(h, GW_CHILD).ok();
                if let (Some((_, b)), Some(e)) = (bar_hit(mx, my), edit) {
                    if b == Btn::Done {
                        let owner = HWND(GetWindowLongPtrW(h, GWLP_USERDATA) as _);
                        let _ = PostMessageW(Some(owner), WM_APP_WEDIT_END, WPARAM(1), LPARAM(e.0 as isize));
                        return LRESULT(0);
                    }
                    let base = BAR.with(|bb| bb.borrow().as_ref().map(|bb| bb.base)).unwrap_or(200);
                    match b {
                        Btn::Color => show_page(Page::Colors),
                        Btn::More => show_page(Page::More),
                        Btn::Back => show_page(Page::Main),
                        Btn::Swatch(ink) => {
                            if let Some(EditorPaint { colors, .. }) = state {
                                set_ink(e, colors.ink(ink));
                            }
                            show_page(Page::Main);
                        }
                        _ => act(e, b, base),
                    }
                    // The new page may have a different tool under the same pointer.
                    let hit = bar_hit(mx, my).map(|(i, _)| i);
                    BAR.with(|bar| {
                        if let Some(bar) = bar.borrow_mut().as_mut() {
                            bar.hover = hit;
                        }
                    });
                    bar_redraw(h, true);
                }
                if let Some(e) = edit {
                    if !in_bar(my) && BAR.with(|b| b.borrow().is_some()) {
                        // A click in the frame padding belongs to the nearest text position.
                        let mut pt = POINT { x: mx, y: my };
                        let mut rect = RECT::default();
                        let _ = ClientToScreen(h, &mut pt);
                        let _ = ScreenToClient(e, &mut pt);
                        let _ = GetClientRect(e, &mut rect);
                        let x = pt.x.clamp(-1, (rect.right - 1).max(0));
                        let y = pt.y.clamp(0, (rect.bottom - 1).max(0));
                        return SendMessageW(e, m, Some(w), Some(LPARAM(((y << 16) | (x & 0xFFFF)) as isize)));
                    }
                    let _ = SetFocus(Some(e));
                }
                return LRESULT(0);
            }
            _ => {}
        }
        DefWindowProcW(h, m, w, l)
    }
}

/// Expand a short Markdown prefix only when typed on its own line. Pasting or
/// editing an existing sentence never rewrites it.
unsafe fn note_prefix(e: HWND, base: i32) -> bool {
    let (a, z) = sel(e);
    if a != z || a <= 0 {
        return false;
    }
    let text = rich_text(e);
    let at = a as usize;
    if at > text.len() || text.get(at).is_some_and(|c| *c != CR) {
        return false;
    }
    let start = text[..at].iter().rposition(|c| *c == CR).map_or(0, |i| i + 1);
    if !(1..=3).contains(&(at - start)) {
        return false;
    }
    let mut prefix = String::from_utf16_lossy(&text[start..at]);
    prefix.push(' ');
    let Some((kind, n)) = super::notefmt::marker(&prefix) else { return false };
    if n != prefix.len() || active(e, Btn::Bullets, base) || active(e, Btn::Heading, base) {
        return false;
    }
    match kind {
        Kind::H1 | Kind::H2 => {
            replace(e, start as i32, a, "");
            set_fmt(e, CFM_BOLD, CFE_BOLD.0, Some(head_height(base, if kind == Kind::H1 { 1 } else { 2 })));
        }
        Kind::Bullet => {
            replace(e, start as i32, a, "");
            set_bullets(e, true, base);
        }
        Kind::Check(done) => replace(e, start as i32, a, if done { "\u{2611} " } else { "\u{2610} " }),
        Kind::Plain => return false,
    }
    true
}

extern "system" fn edit_proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        let owner = GetParent(h).map(|f| HWND(GetWindowLongPtrW(f, GWLP_USERDATA) as _)).unwrap_or_default();
        let multi = GetWindowLongPtrW(h, GWLP_USERDATA) == 1;
        let ctrl = crate::app::ctrl_down();
        let shift = GetKeyState(VK_SHIFT.0 as i32) < 0;
        let end = |how: usize| {
            let _ = PostMessageW(Some(owner), WM_APP_WEDIT_END, WPARAM(how), LPARAM(h.0 as isize));
        };
        let old = OLD_PROC.with(|o| o.get());
        let def = |m: u32, w: WPARAM, l: LPARAM| {
            let f: WNDPROC = std::mem::transmute(old);
            CallWindowProcW(f, h, m, w, l)
        };
        // (Written in, or its bar dragged: the text box scrolls by itself, from where it is.)
        if multi && matches!(m, WM_KEYDOWN | WM_CHAR | WM_LBUTTONDOWN | WM_VSCROLL | WM_PASTE) {
            EDITOR.with(|v| {
                if let Some(e) = v.borrow_mut().as_mut() {
                    (e.scroll, e.scrolling) = (Default::default(), false);
                }
            });
        }
        match m {
            WM_MOUSEWHEEL if multi && !ctrl => {
                wheel(h, ((w.0 >> 16) as i16) as f32 / -120.0);
                return LRESULT(0);
            }
            // (Ctrl and the wheel: a note has one size.)
            WM_MOUSEWHEEL if multi => return LRESULT(0),
            WM_SETCURSOR if multi && (l.0 & 0xFFFF) as u32 == HTCLIENT => {
                SetCursor(LoadCursorW(None, IDC_IBEAM).ok());
                return LRESULT(1);
            }
            WM_KEYDOWN if w.0 == VK_ESCAPE.0 as usize => {
                if multi && BAR.with(|b| b.borrow().as_ref().is_some_and(|b| b.page != Page::Main)) {
                    show_page(Page::Main);
                    if let Ok(frame) = GetParent(h) {
                        bar_redraw(frame, true);
                    }
                    return LRESULT(0);
                }
                end(0);
                return LRESULT(0);
            }
            // Ctrl+Enter keeps a note; Enter a task.
            WM_KEYDOWN if w.0 == VK_RETURN.0 as usize && (!multi || ctrl) => {
                end(1);
                return LRESULT(0);
            }
            WM_KEYDOWN if ctrl && w.0 == b'A' as usize => {
                SendMessageW(h, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(-1)));
                return LRESULT(0);
            }
            // A note: pasted as plain text (no pictures, fonts or colors from elsewhere); no
            // underline (a note keeps none).
            WM_KEYDOWN if multi && ((ctrl && w.0 == b'V' as usize) || (shift && w.0 == VK_INSERT.0 as usize)) => {
                SendMessageW(h, EM_PASTESPECIAL, Some(WPARAM(13 /* CF_UNICODETEXT */)), Some(LPARAM(0)));
                return LRESULT(0);
            }
            WM_PASTE if multi => {
                SendMessageW(h, EM_PASTESPECIAL, Some(WPARAM(13)), Some(LPARAM(0)));
                return LRESULT(0);
            }
            WM_KEYDOWN if multi && ctrl && w.0 == b'U' as usize => return LRESULT(0),
            // These RichEdit shortcuts can change formatting without moving the caret.
            WM_KEYDOWN if multi && ctrl && matches!(w.0 as u8, b'B' | b'I' | b'Z' | b'Y') => {
                let result = def(m, w, l);
                if let Ok(frame) = GetParent(h) {
                    bar_redraw(frame, true);
                }
                return result;
            }
            WM_CHAR if multi && w.0 == 32 && !ctrl => {
                let base = BAR.with(|b| b.borrow().as_ref().map(|b| b.base));
                if base.is_some_and(|base| note_prefix(h, base)) {
                    return LRESULT(0);
                }
            }
            // Enter in a checklist: the next line has a check box too (none on an empty one:
            // the list ends there).
            // RichEdit inserts the break on keydown, before WM_CHAR.
            WM_KEYDOWN if multi && w.0 == VK_RETURN.0 as usize && !ctrl && !shift => {
                let base = BAR.with(|b| b.borrow().as_ref().map(|b| b.base));
                if let Some(base) = base.filter(|base| active(h, Btn::Heading, *base)) {
                    let result = def(m, w, l);
                    set_fmt(h, CFM_BOLD, 0, Some(base));
                    return result;
                }
                let t = rich_text(h);
                let (a, z) = sel(h);
                if let Some(&(ps, pe)) = paras(&t, a, z).first() {
                    if a == z && a > ps && matches!(t.get(ps as usize), Some(&c) if c == BOX || c == TICKED) {
                        if t[ps as usize + 1..pe as usize].iter().all(|c| *c == 32) {
                            replace(h, ps, pe, "");
                            return LRESULT(0);
                        }
                        let r = def(m, w, l);
                        let (n, _) = sel(h);
                        replace(h, n, n, "\u{2610} ");
                        // (Not struck through, whatever the line before was.)
                        let (n2, _) = sel(h);
                        set_sel(h, n, n2);
                        set_fmt(h, CFM_STRIKEOUT, 0, None);
                        set_sel(h, n2, n2);
                        return r;
                    }
                }
            }
            // A click on a check box in a note ticks it.
            WM_LBUTTONDOWN if multi => {
                let pt = POINTL { x: (l.0 & 0xFFFF) as i16 as i32, y: ((l.0 >> 16) & 0xFFFF) as i16 as i32 };
                let ci = SendMessageW(h, EM_CHARFROMPOS, None, Some(LPARAM(&pt as *const _ as isize))).0 as i32;
                // Even with ECO_SELECTIONBAR off, RichEdit treats the whitespace before
                // centered or indented text as a line selector. Start a normal click/drag
                // at the first caret instead. Do not tick a box from outside its glyph.
                let line = SendMessageW(h, EM_LINEFROMCHAR, Some(WPARAM(ci as usize)), None);
                if ci >= 0 && SendMessageW(h, EM_LINEINDEX, Some(WPARAM(line.0 as usize)), None).0 == ci as isize {
                    let mut pos = POINTL::default();
                    SendMessageW(h, EM_POSFROMCHAR, Some(WPARAM(&mut pos as *mut _ as usize)), Some(LPARAM(ci as isize)));
                    if pt.x < pos.x {
                        return def(m, w, LPARAM((l.0 & !0xFFFF) | pos.x as isize));
                    }
                }
                let t = rich_text(h);
                for k in [ci, ci - 1] {
                    let Some(&c) = (k >= 0).then(|| t.get(k as usize)).flatten() else { continue };
                    if (c == BOX || c == TICKED) && (k == 0 || t[k as usize - 1] == CR) {
                        let keep = sel(h);
                        replace(h, k, k + 1, if c == BOX { "\u{2611}" } else { "\u{2610}" });
                        set_sel(h, keep.0, keep.1);
                        let _ = SetFocus(Some(h));
                        return LRESULT(0);
                    }
                }
            }
            WM_CHAR if w.0 == 27 || w.0 == 1 || w.0 == 0x7F || (!multi && (w.0 == 13 || w.0 == 10)) || (multi && ctrl && (w.0 == 13 || w.0 == 10)) => return LRESULT(0),
            WM_KILLFOCUS => {
                let to = HWND(w.0 as _);
                if GetParent(h).map(|f| f == to).unwrap_or(false) {
                    let _ = SetFocus(Some(h));
                    return LRESULT(0);
                }
                end(2);
            }
            _ => {}
        }
        def(m, w, l)
    }
}

#[cfg(test)]
mod right_alt_tests {
    use super::*;
    use crate::app::right_alt::{field, letter};

    #[test]
    fn polish_letters_leave_the_rest_of_a_task_or_note() {
        unsafe {
            let _ = windows::Win32::System::LibraryLoader::LoadLibraryW(w!("Msftedit.dll"));
        }
        for (class, multi) in [(w!("EDIT"), 0), (w!("RICHEDIT50W"), 1)] {
            let (frame, edit, old) = field(class, if multi == 1 { ES_MULTILINE } else { ES_AUTOHSCROLL }, "Buy milk", 0, edit_proc as *const ());
            OLD_PROC.with(|o| o.set(old));
            unsafe {
                SetWindowLongPtrW(edit, GWLP_USERDATA, multi);
                SendMessageW(edit, EM_SETSEL, Some(WPARAM(8)), Some(LPARAM(8)));
            }
            assert_eq!(letter(edit, b'A', 'ą'), "Buy milką");
            assert_eq!(letter(edit, b'Z', 'ż'), "Buy milkąż");
            assert_eq!(letter(edit, b'U', '€'), "Buy milkąż€");
            unsafe {
                let _ = DestroyWindow(frame);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tools_arrive_from_the_right_with_their_fills_and_settle_together() {
        for count in [4, 6] {
            for i in 0..count {
                let mut previous = tool_entry(0.0, i, count);
                assert_eq!(previous, (18.0, 0.0));
                for frame in 1..=60 {
                    let entry = tool_entry(frame as f32 / 60.0, i, count);
                    assert!(entry.0 <= previous.0 && entry.1 >= previous.1);
                    previous = entry;
                }
                assert_eq!(previous, (0.0, 1.0));
            }
            assert!(tool_entry(0.25, count - 1, count).0 < tool_entry(0.25, 0, count).0);
        }
    }

    #[test]
    fn focus_stays_complete_across_toolbar_repaints() {
        use std::time::Duration;
        let start = Instant::now();
        for width in [164, 299, 344, 524] {
            let mut focus = Focus::Pending;
            assert!(focus.inset(start, true, width) > 0);
            let mid = focus.inset(start + Duration::from_millis(120), true, width);
            assert!(mid > 0 && mid < width / 2);
            assert!(focus.moving());
            for ms in [260, 310, 460, 700] {
                assert_eq!(focus.inset(start + Duration::from_millis(ms), true, width), 0);
                assert!(!focus.moving());
            }
            let mut reduced = Focus::Pending;
            assert_eq!(reduced.inset(start, false, width), 0);
            assert!(!reduced.moving());
        }
    }

    #[test]
    fn closing_contracts_from_the_visible_line_and_clears_tools_before_title() {
        assert_eq!(exit_phases(0.0), (1.0, 0.0, 0.0));
        assert_eq!(exit_phases(1.0), (0.0, 1.0, 1.0));
        for hz in [60, 120, 144, 165, 240] {
            let frames = CLOSE_S * hz as f32;
            let mut last = exit_phases(0.0);
            for i in 1..=frames.ceil() as usize {
                let current = exit_phases((i as f32 / frames).min(1.0));
                let (remaining, slide, title) = current;
                assert!(remaining < last.0 && slide >= last.1 && title >= last.2);
                assert!(slide == 1.0 || title == 0.0);
                last = current;
            }
        }
    }

    #[test]
    fn focus_uses_elapsed_time_at_each_display_rate() {
        for hz in [60, 120, 144, 165, 240] {
            let frames = (OPEN_S * hz as f32).ceil() as usize;
            let mut last = 0.0;
            for i in 1..=frames {
                let phase = (i as f32 / hz as f32 / OPEN_S).min(1.0);
                let current = focus_extent(phase);
                assert!(current > last && current <= 1.0);
                last = current;
            }
            assert_eq!(last, 1.0);
        }
        assert_eq!(focus_extent(0.5), 0.5);
    }

    #[test]
    fn note_tools_fit_and_remain_reachable() {
        for s in [1.0, 1.25, 1.5, 2.0] {
            for width in [164, 228, 344, 524] {
                let w = (width as f32 * s).round() as i32;
                let mut all = vec![];
                for page in [Page::Main, Page::More, Page::Colors] {
                    let mut right = 0;
                    for (rect, btn) in buttons(w, (40.0 * s) as i32, s, page) {
                        assert!(rect.left >= right && rect.right <= w);
                        assert!(rect.right - rect.left >= (23.0 * s) as i32);
                        right = rect.right;
                        all.push(btn);
                    }
                }
                for b in [Btn::Bold, Btn::Italic, Btn::Strike, Btn::Heading, Btn::Bullets, Btn::Checks, Btn::Color, Btn::More, Btn::Done, Btn::Back, Btn::Swatch(None)] {
                    assert!(all.contains(&b));
                }
                assert!(Ink::ALL.into_iter().all(|i| all.contains(&Btn::Swatch(Some(i)))));
            }
        }
    }

    #[test]
    fn paragraphs() {
        let t: Vec<u16> = "ab\rcd\r\ref".encode_utf16().collect();
        assert_eq!(paras(&t, 0, 0), vec![(0, 2)]);
        assert_eq!(paras(&t, 1, 4), vec![(0, 2), (3, 5)]);
        assert_eq!(paras(&t, 6, 6), vec![(6, 6)]);
        assert_eq!(paras(&t, 7, 9), vec![(7, 9)]);
        assert_eq!(paras(&[], 0, 0), vec![(0, 0)]);
    }

    #[test]
    fn heading_levels() {
        assert_eq!(level_of(200, 200), 0);
        assert_eq!(level_of(head_height(200, 1), 200), 1);
        assert_eq!(level_of(head_height(200, 2), 200), 2);
    }
}
