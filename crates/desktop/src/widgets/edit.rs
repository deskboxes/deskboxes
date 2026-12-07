//! Typing into a widget on the desktop: a text box laid over it in the widget's colors and font,
//! so the caret, selecting with the mouse, Ctrl+Z and the clipboard all work. It tells the
//! widget's window when it is done (`WM_APP_WEDIT_END`).
//!
//! A note gets Windows' rich text box under a row of buttons (bold, italic, strikethrough, a
//! heading, a bulleted list, a checklist, Done): what they do shows as it is typed, and the
//! note is kept as a few marks (`notefmt`) when it closes; it keeps what was typed when it loses
//! the focus or Esc is pressed. A to-do row or a note's title gets a one-line box: kept on
//! Enter (and a new task opens after a new one), dropped on Esc.

use super::notefmt::{Kind, Line, Run};
use super::{Look, Widget};
use crate::app::App;
use crate::events::WM_APP_WEDIT_END;
use deskboxes_core::Rect;
use std::cell::{Cell, RefCell};
use std::time::Instant;
use windows::core::{w, HSTRING, PCSTR, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::Controls::RichEdit::*;
use windows::Win32::UI::Controls::{EM_REPLACESEL, EM_SETMARGINS, EM_SETSEL, NMHDR};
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
    pub since: Instant,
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
    Done,
}

/// A note's button row: how tall, its buttons, the one pointed at, its fonts, and the note's
/// text size as the rich text box keeps it (twips).
struct Bar {
    head: i32,
    btns: Vec<(RECT, Btn)>,
    hover: Option<usize>,
    tracking: bool,
    glyphs: HFONT,
    letter: HFONT,
    base: i32,
}

thread_local! {
    static OLD_PROC: Cell<isize> = const { Cell::new(0) };
    static COLORS: RefCell<Option<(Colors, HBRUSH)>> = const { RefCell::new(None) };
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

impl App {
    /// Open the text box over widget `id`'s `at` (DIPs on this screen) with `text`, its text
    /// `size` DIPs high in the widget's font, starting `pad` in from the sides (a note's below
    /// its button row).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn widget_edit_open(&mut self, w: &Widget, what: EditWhat, at: Rect, pad: (f32, f32), text: &str, size: f32, look: &Look) {
        self.widget_edit_close(true);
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
        let fgref = colorref(if look.bg == super::Bg::None { deskboxes_render::rgba(255, 255, 255, 1.0) } else { fg });
        let head = match paper {
            Some(p) => colorref(super::gfx::mix(p, deskboxes_render::rgba(0, 0, 0, 1.0), 0.05)),
            None => mixref(colorref(tinted), fgref, 0.05),
        };
        let colors = Colors {
            bg: colorref(tinted),
            fg: fgref,
            accent: colorref(look.accent),
            on_accent: colorref(look.on_accent),
            head,
            line: (2.0 * s).round().max(1.0) as i32,
        };
        let fam = if w.opt("font").is_empty() { "Segoe UI Variable Text".to_string() } else { w.opt("font").to_string() };
        unsafe {
            let Ok(frame) = CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_TOPMOST, CLASS, w!(""), WS_POPUP | WS_CLIPCHILDREN, x, y, fw, fh, Some(self.hwnd), None, None, None) else { return };
            let weight = match (what, w.opt("weight")) {
                (EditWhat::Note, "light") => 300,
                (EditWhat::Note, "semibold") => 600,
                (EditWhat::Note, "bold") => 700,
                (EditWhat::Title, _) => 600,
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
            let ew = (fw - 2 * px + if multi { (8.0 * s) as i32 } else { 0 }).max(8);
            let edit = if multi {
                let es = ES_MULTILINE | ES_AUTOVSCROLL | ES_WANTRETURN | ES_NOHIDESEL;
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
            if multi {
                SendMessageW(edit, EM_SETBKGNDCOLOR, Some(WPARAM(0)), Some(LPARAM(colors.bg as isize)));
                let mut cf = CHARFORMAT2W::default();
                cf.Base.cbSize = std::mem::size_of::<CHARFORMAT2W>() as u32;
                cf.Base.dwMask = CFM_COLOR;
                cf.Base.crTextColor = COLORREF(colors.fg);
                SendMessageW(edit, EM_SETCHARFORMAT, Some(WPARAM(SCF_DEFAULT as usize)), Some(LPARAM(&cf as *const _ as isize)));
                let base = default_height(edit);
                rich_load(edit, &super::notefmt::lines(text), base);
                SendMessageW(edit, EM_SETCHARFORMAT, Some(WPARAM(SCF_ALL as usize)), Some(LPARAM(&cf as *const _ as isize)));
                SendMessageW(edit, 0x00C5 /* EM_LIMITTEXT */, Some(WPARAM(20_000)), Some(LPARAM(0)));
                let n = rich_text(edit).len() as i32;
                set_sel(edit, n, n);
                SendMessageW(edit, 0x00CD /* EM_EMPTYUNDOBUFFER */, None, None);
                SendMessageW(edit, EM_SETEVENTMASK, None, Some(LPARAM(ENM_SELCHANGE as isize)));
                BAR.with(|b| *b.borrow_mut() = Some(bar(fw, head_px, s, base)));
            } else {
                SendMessageW(edit, EM_SETMARGINS, Some(WPARAM(3)), Some(LPARAM(0)));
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
            COLORS.with(|c| *c.borrow_mut() = Some((colors, brush)));
            let corner = windows::Win32::Graphics::Dwm::DWMWCP_ROUND;
            let _ = windows::Win32::Graphics::Dwm::DwmSetWindowAttribute(frame, windows::Win32::Graphics::Dwm::DWMWA_WINDOW_CORNER_PREFERENCE, &corner as *const _ as _, 4);
            self.wid.edit = Some(WEdit { frame, edit, id: w.id, what, since: Instant::now(), font, brush });
            let _ = ShowWindow(frame, SW_SHOWNOACTIVATE);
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
                return super::notefmt::markup(&rich_read(e.edit, base));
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
        let e = self.wid.edit.take()?;
        let text = Self::widget_edit_text(&e);
        unsafe {
            let _ = DestroyWindow(e.frame);
            COLORS.with(|c| *c.borrow_mut() = None);
            if let Some(b) = BAR.with(|b| b.borrow_mut().take()) {
                let _ = DeleteObject(b.glyphs.into());
                let _ = DeleteObject(b.letter.into());
            }
            let _ = DeleteObject(e.font.into());
            let _ = DeleteObject(e.brush.into());
        }
        self.invalidate_local();
        if keep {
            self.widget_typed(e.id, e.what, &text);
        }
        Some((e.id, e.what, text))
    }

    /// The text box is done: `how` 1 Enter (a task) or Done (a note), 0 Esc, 2 it lost the focus.
    pub fn widget_edit_end(&mut self, how: usize) {
        let Some(e) = self.wid.edit.as_ref() else { return };
        // (It lost the focus just as it opened, to the click that opened it: it keeps it.)
        if how == 2 && e.since.elapsed().as_millis() < 400 {
            unsafe {
                let _ = SetForegroundWindow(e.frame);
                let _ = SetFocus(Some(e.edit));
            }
            return;
        }
        let what = e.what;
        let keep = how != 0 || what == EditWhat::Note;
        let id = e.id;
        let typed = self.widget_edit_close(keep);
        // Enter on a new task: another new one, as in a to-do list.
        if how == 1 && what == EditWhat::Task(None) && typed.map(|t| !t.2.trim().is_empty()).unwrap_or(false) {
            self.todo_add(id);
        }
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
unsafe fn rich_load(e: HWND, v: &[Line], base: i32) {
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
unsafe fn rich_read(e: HWND, base: i32) -> Vec<Line> {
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
            (fx & CFE_BOLD.0 != 0, fx & CFE_ITALIC.0 != 0, fx & CFE_STRIKEOUT.0 != 0, cf.Base.yHeight)
        };
        set_sel(e, ps, pe);
        let whole = sel_fmt(e);
        let same = CFM_BOLD.0 | CFM_ITALIC.0 | CFM_STRIKEOUT.0 | CFM_SIZE.0;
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
        let mut runs: Vec<(Vec<u16>, bool, bool, bool)> = vec![];
        for (c, (b, i, s, _)) in units.iter().zip(&styles).skip(skip) {
            let b = *b && !head;
            match runs.last_mut() {
                Some(r) if (r.1, r.2, r.3) == (b, *i, *s) => r.0.push(*c),
                _ => runs.push((vec![*c], b, *i, *s)),
            }
        }
        let runs = runs.into_iter().map(|(u, b, i, s)| Run { text: String::from_utf16_lossy(&u), b, i, s }).collect();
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
    let cf = sel_fmt(e);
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
        Btn::Done => false,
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
        Btn::Done => {}
    }
}

/// The button row: bold, italic, strikethrough | heading | bullets, checklist … Done.
unsafe fn bar(fw: i32, head: i32, s: f32, base: i32) -> Bar {
    let px = |v: f32| (v * s).round() as i32;
    let bh = px(28.0).min((head - px(4.0)).max(1));
    let top = (head - bh) / 2;
    let (margin, bw, gap, sep, dw, font_sz) = if fw >= px(266.0) {
        (px(10.0), px(30.0), px(2.0), px(9.0), px(34.0), 15.0)
    } else {
        // Fit all 7 buttons cleanly inside a narrow Small Note (164 DIP) with no overlap.
        let margin = px(4.0).max(2);
        let gap = px(1.0).max(1);
        let sep = px(3.0).max(2);
        let avail = (fw - 2 * margin - 5 * gap - 3 * sep).max(7 * 14);
        let bw = (avail / 7).clamp(14, px(30.0));
        let dw = (avail - 6 * bw).clamp(bw, px(34.0));
        (margin, bw, gap, sep, dw, 13.0)
    };
    let mut x = margin;
    let mut btns = vec![];
    for (i, b) in [Btn::Bold, Btn::Italic, Btn::Strike, Btn::Heading, Btn::Bullets, Btn::Checks].into_iter().enumerate() {
        if i == 3 || i == 4 {
            x += sep;
        }
        btns.push((RECT { left: x, top, right: x + bw, bottom: top + bh }, b));
        x += bw + gap;
    }
    let done_left = (fw - margin - dw).max(x);
    btns.push((RECT { left: done_left, top, right: (done_left + dw).min(fw - 1), bottom: top + bh }, Btn::Done));
    let glyphs = CreateFontW(-px(font_sz), 0, 0, 0, 400, 0, 0, 0, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, CLEARTYPE_QUALITY, 0, w!("Segoe Fluent Icons"));
    let letter = CreateFontW(-px(font_sz), 0, 0, 0, 700, 0, 0, 0, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, CLEARTYPE_QUALITY, 0, w!("Segoe UI Variable Text"));
    Bar { head, btns, hover: None, tracking: false, glyphs, letter, base }
}

unsafe fn round_fill(dc: HDC, r: &RECT, rad: i32, c: u32) {
    let b = CreateSolidBrush(COLORREF(c));
    let p = CreatePen(PS_SOLID, 1, COLORREF(c));
    let (ob, op) = (SelectObject(dc, b.into()), SelectObject(dc, p.into()));
    let _ = RoundRect(dc, r.left, r.top, r.right, r.bottom, rad, rad);
    SelectObject(dc, ob);
    SelectObject(dc, op);
    let _ = DeleteObject(b.into());
    let _ = DeleteObject(p.into());
}

unsafe fn paint_bar(dc: HDC, frame: HWND, width: i32, c: &Colors) {
    let edit = GetWindow(frame, GW_CHILD).unwrap_or_default();
    BAR.with(|bb| {
        let bb = bb.borrow();
        let Some(b) = bb.as_ref() else { return };
        let band = CreateSolidBrush(COLORREF(c.head));
        FillRect(dc, &RECT { left: 0, top: 0, right: width, bottom: b.head }, band);
        let _ = DeleteObject(band.into());
        let hair = CreateSolidBrush(COLORREF(mixref(c.head, c.fg, 0.12)));
        FillRect(dc, &RECT { left: 0, top: b.head - 1, right: width, bottom: b.head }, hair);
        SetBkMode(dc, TRANSPARENT);
        let rad = (b.btns[0].0.bottom - b.btns[0].0.top) / 3;
        for (i, (r, btn)) in b.btns.iter().enumerate() {
            // (A thin line between the groups.)
            if matches!(btn, Btn::Heading | Btn::Bullets) {
                let x = r.left - (r.left - b.btns[i - 1].0.right) / 2 - 1;
                FillRect(dc, &RECT { left: x, top: r.top + 6, right: x + 1, bottom: r.bottom - 6 }, hair);
            }
            let on = !edit.is_invalid() && active(edit, *btn, b.base);
            let lit = b.hover == Some(i);
            let fg = if *btn == Btn::Done {
                round_fill(dc, r, rad * 2, if lit { mixref(c.accent, c.fg, 0.15) } else { c.accent });
                c.on_accent
            } else {
                if on {
                    round_fill(dc, r, rad * 2, mixref(c.head, c.accent, if lit { 0.38 } else { 0.28 }));
                } else if lit {
                    round_fill(dc, r, rad * 2, mixref(c.head, c.fg, 0.1));
                }
                c.fg
            };
            SetTextColor(dc, COLORREF(fg));
            let (font, text): (HFONT, &str) = match btn {
                Btn::Bold => (b.glyphs, "\u{E8DD}"),
                Btn::Italic => (b.glyphs, "\u{E8DB}"),
                Btn::Strike => (b.glyphs, "\u{EDE0}"),
                Btn::Heading => (b.letter, "H"),
                Btn::Bullets => (b.glyphs, "\u{E8FD}"),
                Btn::Checks => (b.glyphs, "\u{E9D5}"),
                Btn::Done => (b.glyphs, "\u{E73E}"),
            };
            let old = SelectObject(dc, font.into());
            let mut t: Vec<u16> = text.encode_utf16().collect();
            let mut rr = *r;
            DrawTextW(dc, &mut t, &mut rr, DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
            SelectObject(dc, old);
        }
        let _ = DeleteObject(hair.into());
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

unsafe fn bar_redraw(frame: HWND) {
    let head = BAR.with(|b| b.borrow().as_ref().map(|b| b.head)).unwrap_or(0);
    let mut r = RECT::default();
    let _ = GetClientRect(frame, &mut r);
    r.bottom = head;
    let _ = InvalidateRect(Some(frame), Some(&r), false);
}

extern "system" fn frame_proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        let c = COLORS.with(|v| *v.borrow());
        let (mx, my) = ((l.0 & 0xFFFF) as i16 as i32, ((l.0 >> 16) & 0xFFFF) as i16 as i32);
        match m {
            WM_ERASEBKGND => return LRESULT(1),
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let dc = BeginPaint(h, &mut ps);
                if let Some((c, brush)) = c {
                    let mut r = RECT::default();
                    let _ = GetClientRect(h, &mut r);
                    FillRect(dc, &r, brush);
                    let line = CreateSolidBrush(COLORREF(c.accent));
                    FillRect(dc, &RECT { top: r.bottom - c.line, ..r }, line);
                    let _ = DeleteObject(line.into());
                    paint_bar(dc, h, r.right, &c);
                }
                let _ = EndPaint(h, &ps);
                return LRESULT(0);
            }
            WM_CTLCOLOREDIT => {
                if let Some((c, brush)) = c {
                    let hdc = HDC(w.0 as _);
                    SetTextColor(hdc, COLORREF(c.fg));
                    SetBkColor(hdc, COLORREF(c.bg));
                    return LRESULT(brush.0 as isize);
                }
            }
            WM_NOTIFY => {
                let n = &*(l.0 as *const NMHDR);
                if n.code == EN_SELCHANGE {
                    bar_redraw(h);
                }
            }
            WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
            WM_SETCURSOR if (l.0 & 0xFFFF) as u32 == HTCLIENT => {
                let mut p = POINT::default();
                let _ = GetCursorPos(&mut p);
                let _ = ScreenToClient(h, &mut p);
                if in_bar(p.y) {
                    SetCursor(LoadCursorW(None, IDC_ARROW).ok());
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
                    bar_redraw(h);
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
                bar_redraw(h);
                return LRESULT(0);
            }
            WM_LBUTTONDOWN => {
                let edit = GetWindow(h, GW_CHILD).ok();
                if let (Some((_, b)), Some(e)) = (bar_hit(mx, my), edit) {
                    if b == Btn::Done {
                        let owner = HWND(GetWindowLongPtrW(h, GWLP_USERDATA) as _);
                        let _ = PostMessageW(Some(owner), WM_APP_WEDIT_END, WPARAM(1), LPARAM(0));
                        return LRESULT(0);
                    }
                    let base = BAR.with(|bb| bb.borrow().as_ref().map(|bb| bb.base)).unwrap_or(200);
                    act(e, b, base);
                    bar_redraw(h);
                }
                if let Some(e) = edit {
                    let _ = SetFocus(Some(e));
                }
                return LRESULT(0);
            }
            _ => {}
        }
        DefWindowProcW(h, m, w, l)
    }
}

extern "system" fn edit_proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        let owner = GetParent(h).map(|f| HWND(GetWindowLongPtrW(f, GWLP_USERDATA) as _)).unwrap_or_default();
        let multi = GetWindowLongPtrW(h, GWLP_USERDATA) == 1;
        let ctrl = GetKeyState(VK_CONTROL.0 as i32) < 0;
        let shift = GetKeyState(VK_SHIFT.0 as i32) < 0;
        let end = |how: usize| {
            let _ = PostMessageW(Some(owner), WM_APP_WEDIT_END, WPARAM(how), LPARAM(0));
        };
        let old = OLD_PROC.with(|o| o.get());
        let def = |m: u32, w: WPARAM, l: LPARAM| {
            let f: WNDPROC = std::mem::transmute(old);
            CallWindowProcW(f, h, m, w, l)
        };
        match m {
            WM_KEYDOWN if w.0 == VK_ESCAPE.0 as usize => {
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
            // Enter in a checklist: the next line has a check box too (none on an empty one:
            // the list ends there).
            WM_CHAR if multi && w.0 == 13 && !ctrl => {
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
                let ci = SendMessageW(h, 0x00D7 /* EM_CHARFROMPOS */, None, Some(LPARAM(&pt as *const _ as isize))).0 as i32;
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
mod tests {
    use super::*;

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
