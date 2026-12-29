//! Quick paste: a shortcut (Settings › Widgets, the clipboard widget's options) opens what was
//! copied lately by the pointer, with a search field. Enter or a click pastes one into the window
//! that was in front; Esc, or a click elsewhere, closes it.

use crate::app::{ctrl_down, key_down, App};
use crate::glide::Glide;
use crate::panes::{fitted, point, work_at, Kind, PaneWin};
use crate::search::typed_key;
use crate::textedit::TextEdit;
use crate::widgets::win::BoxLine;
use crate::widgets::clip::Row;
use crate::widgets::gfx::{alpha, mix, Face};
use crate::scrollbar::{PaneBar, Track};
use deskboxes_core::{Pt, Rect, Widget};
use deskboxes_render as r;
use windows::Win32::Foundation::*;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

pub const HK_QUICK: i32 = 0x4443;
/// The shortcuts Settings offers: id, modifiers, key.
pub const HOTKEYS: &[(&str, HOT_KEY_MODIFIERS, u32)] = &[
    ("alt+v", MOD_ALT, b'V' as u32),
    ("ctrl+alt+v", HOT_KEY_MODIFIERS(MOD_CONTROL.0 | MOD_ALT.0), b'V' as u32),
    ("ctrl+shift+v", HOT_KEY_MODIFIERS(MOD_CONTROL.0 | MOD_SHIFT.0), b'V' as u32),
];

const W: f32 = 380.0;
const HEAD: f32 = 52.0;
const ROW: f32 = 44.0;
const ROWS: usize = 8;
const FOOT: f32 = 32.0;
/// The search field, and where the text begins in it.
const FIELD: Rect = Rect { x: 10.0, y: 10.0, w: W - 20.0, h: 32.0 };
const TEXT_X: f32 = FIELD.x + 11.0;

pub struct QuickPaste {
    pub win: PaneWin,
    /// The window to paste into (None: there was none in front, only copied).
    to: Option<isize>,
    ed: TextEdit,
    /// The left button is held on what is typed: moved, it selects.
    selecting: bool,
    cur: usize,
    /// How far the rows are scrolled, DIPs.
    top: Glide,
    bar: PaneBar,
    /// Where the pointer was last: a list that moves under it does not pick by itself.
    mouse: (f32, f32),
}

/// How far `n` rows scroll.
fn furthest(n: usize) -> f32 {
    n.saturating_sub(ROWS) as f32 * ROW
}

/// How far to scroll, from `top`, so that row `cur` of `n` is whole in view.
fn scrolled(top: f32, cur: usize, n: usize) -> f32 {
    top.min(cur as f32 * ROW).max((cur + 1).saturating_sub(ROWS) as f32 * ROW).min(furthest(n))
}

/// The rows whole in view, scrolled by `top`: the first and the last.
fn whole(top: f32, n: usize) -> (usize, usize) {
    let first = (top / ROW - 0.01).ceil().max(0.0) as usize;
    let last = ((top / ROW + 0.01).floor() as usize + ROWS - 1).min(n.saturating_sub(1));
    (first.min(last), last)
}

impl QuickPaste {
    pub fn moving(&self) -> bool {
        self.top.moving() || self.bar.moving()
    }

    /// The scroll bar of `n` rows.
    fn track(&self, n: usize) -> Option<Track> {
        let room = ROWS as f32 * ROW;
        Track::right(W - 4.0, HEAD, room, room, furthest(n), self.top.shown())
    }

    /// The row at `y` as drawn now.
    fn row_at(&self, y: f32) -> Option<usize> {
        (y >= HEAD && y < HEAD + ROWS as f32 * ROW).then(|| ((y - HEAD + self.top.shown()) / ROW) as usize)
    }
}

impl App {
    /// (Re)register the shortcut; it is Windows' to give.
    pub fn register_quick_hotkey(&mut self) {
        unsafe {
            let _ = UnregisterHotKey(Some(self.msg_hwnd), HK_QUICK);
            self.quick_hotkey_ok = true;
            if let Some((id, m, vk)) = HOTKEYS.iter().find(|(id, _, _)| *id == self.settings.quick_paste) {
                self.quick_hotkey_ok = RegisterHotKey(Some(self.msg_hwnd), HK_QUICK, *m | MOD_NOREPEAT, *vk).is_ok();
                if !self.quick_hotkey_ok {
                    log::warn!("quick paste: shortcut {id} is taken");
                }
            }
        }
    }

    pub fn quick_paste_toggle(&mut self) {
        if self.quick.take().is_none() {
            let to = unsafe { GetForegroundWindow() };
            self.quick_paste_open((!to.is_invalid()).then_some(to.0 as isize));
        }
    }

    pub fn quick_paste_open(&mut self, to: Option<isize>) {
        let mut p = POINT::default();
        unsafe {
            let _ = GetCursorPos(&mut p);
        }
        let scale = self.scale_at(p);
        let (w, h) = ((W * scale) as i32, ((HEAD + ROWS as f32 * ROW + FOOT) * scale) as i32);
        let at = fitted(work_at(p.x, p.y), p.x - w / 2, p.y + (12.0 * scale) as i32, w, h);
        match PaneWin::open(&self.gpu, Kind::Popup, crate::widgets::label(self.lang, "wClipboard"), at, self.light, self.glass_plain) {
            Ok(win) => {
                self.quick = Some(QuickPaste { win, to, ed: TextEdit::new(""), selecting: false, cur: 0, top: Glide::default(), bar: PaneBar::default(), mouse: (-1.0, -1.0) });
                self.quick_draw();
                if let Some(q) = &self.quick {
                    q.win.show();
                }
            }
            Err(e) => log::warn!("quick paste: no window: {e}"),
        }
    }

    fn quick_rows(&self) -> Vec<Row> {
        let Some(q) = &self.quick else { return vec![] };
        let words = q.ed.string().to_lowercase();
        self.clip_rows().iter().filter(|r| r.matches(&words)).cloned().collect()
    }

    /// What was copied changed, or what is searched for.
    pub fn quick_changed(&mut self) {
        let (n, s) = (self.quick_rows().len(), self.scroll_s());
        let Some(q) = self.quick.as_mut() else { return };
        q.cur = q.cur.min(n.saturating_sub(1));
        q.top.go(scrolled(q.top.to(), q.cur, n), s);
        self.panes_glide();
        self.quick_draw();
    }

    /// Other words are looked for: from the first row that has them.
    fn quick_searched(&mut self) {
        if let Some(q) = self.quick.as_mut() {
            (q.cur, q.top) = (0, Glide::default());
        }
        self.quick_changed();
    }

    /// The wheel: the rows scroll, the chosen one stays among those in view.
    fn quick_wheel(&mut self, notches: f32) {
        let (n, s) = (self.quick_rows().len(), self.scroll_s());
        let Some(q) = self.quick.as_mut() else { return };
        q.top.go((q.top.to() + notches * 3.0 * ROW).clamp(0.0, furthest(n)), s);
        let (first, last) = whole(q.top.to(), n);
        q.cur = q.cur.clamp(first, last);
        self.panes_glide();
        self.quick_draw();
    }

    /// Its thumb is held: the rows are there at once.
    fn quick_scroll_to(&mut self, to: f32) {
        let n = self.quick_rows().len();
        let Some(q) = self.quick.as_mut() else { return };
        q.top = Glide::at(to);
        let (first, last) = whole(to, n);
        q.cur = q.cur.clamp(first, last);
        self.panes_glide();
        self.quick_draw();
    }

    fn quick_go(&mut self, to: usize) {
        if let Some(q) = self.quick.as_mut() {
            q.cur = to;
        }
        self.quick_changed();
    }

    /// How far the first `i` characters of `ed` reach.
    fn quick_reach(&self, ed: &TextEdit, i: usize) -> f32 {
        self.text_width(&ed.text[..i].iter().collect::<String>().replace(' ', "\u{A0}"), Face::Text, 14.0, 400)
    }

    /// How far what is typed is moved to the left in its field.
    fn quick_shift(&self, ed: &TextEdit) -> f32 {
        ed.follow(self.quick_reach(ed, ed.caret), self.quick_reach(ed, ed.text.len()), FIELD.w - 54.0)
    }

    /// The character of what is typed that is nearest to `x`.
    fn quick_pos(&self, x: f32) -> usize {
        let Some(q) = &self.quick else { return 0 };
        let x = x - TEXT_X + self.quick_shift(&q.ed);
        (0..=q.ed.text.len()).min_by(|a, b| (self.quick_reach(&q.ed, *a) - x).abs().total_cmp(&(self.quick_reach(&q.ed, *b) - x).abs())).unwrap_or(0)
    }

    fn quick_choose(&mut self) {
        let Some(id) = self.quick_rows().get(self.quick.as_ref().map_or(0, |q| q.cur)).map(|r| r.id) else { return };
        let Some(q) = self.quick.take() else { return };
        let to = q.to;
        // (Its window gone, the one before is in front again; else it is asked to be.)
        drop(q);
        match to {
            Some(h) => {
                unsafe {
                    let _ = SetForegroundWindow(HWND(h as *mut _));
                }
                self.clip_paste(id, h);
            }
            None => self.clip_copy(id),
        }
    }

    pub(crate) fn quick_message(&mut self, m: u32, w: WPARAM, l: LPARAM) -> Option<LRESULT> {
        let scale = self.quick.as_ref()?.win.scale();
        match m {
            WM_ACTIVATE if w.0 & 0xFFFF == WA_INACTIVE as usize => self.quick = None,
            WM_CLOSE => self.quick = None,
            WM_KEYDOWN => return self.quick_key(VIRTUAL_KEY(w.0 as u16)).then_some(LRESULT(0)),
            WM_CHAR => {
                let c = char::from_u32(w.0 as u32).filter(|c| !c.is_control())?;
                self.quick.as_mut()?.ed.insert(&c.to_string());
                self.quick_searched();
            }
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
                let (x, y) = point(l, scale);
                if FIELD.contains(Pt { x, y }) {
                    self.set_font("");
                    let i = self.quick_pos(x);
                    let q = self.quick.as_mut()?;
                    if m == WM_LBUTTONDBLCLK {
                        let (a, b) = q.ed.word_at(i);
                        q.ed.move_to(a, false);
                        q.ed.move_to(b, true);
                    } else {
                        q.ed.move_to(i, key_down(VK_SHIFT));
                        q.selecting = true;
                        unsafe {
                            SetCapture(q.win.hwnd);
                        }
                    }
                    self.quick_draw();
                    return Some(LRESULT(0));
                }
                let n = self.quick_rows().len();
                let q = self.quick.as_mut()?;
                let to = q.bar.press(q.track(n), Pt { x, y })?;
                unsafe {
                    SetCapture(q.win.hwnd);
                }
                self.quick_scroll_to(to);
            }
            WM_MOUSELEAVE | WM_CAPTURECHANGED => {
                let q = self.quick.as_mut()?;
                if m == WM_CAPTURECHANGED {
                    q.selecting = false;
                    q.bar.release();
                }
                if q.bar.hover(None, None) {
                    self.panes_glide();
                    self.quick_draw();
                }
            }
            WM_MOUSEMOVE => {
                let at = point(l, scale);
                if self.quick.as_ref()?.selecting {
                    self.set_font("");
                    let i = self.quick_pos(at.0);
                    self.quick.as_mut()?.ed.move_to(i, true);
                    self.quick_draw();
                    return Some(LRESULT(0));
                }
                let n = self.quick_rows().len();
                let q = self.quick.as_mut()?;
                let (t, p) = (q.track(n), Pt { x: at.0, y: at.1 });
                if let Some(to) = q.bar.drag(t, p) {
                    self.quick_scroll_to(to);
                    return Some(LRESULT(0));
                }
                if q.bar.hover(t, Some(p)) {
                    let mut t = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: q.win.hwnd, dwHoverTime: 0 };
                    unsafe {
                        let _ = TrackMouseEvent(&mut t);
                    }
                    self.panes_glide();
                    self.quick_draw();
                }
                let q = self.quick.as_mut()?;
                if std::mem::replace(&mut q.mouse, at) != at {
                    if let Some(i) = q.row_at(at.1).filter(|i| *i != q.cur) {
                        if i < self.quick_rows().len() {
                            // (Chosen where it is: one half in view does not scroll by this.)
                            self.quick.as_mut()?.cur = i;
                            self.quick_draw();
                        }
                    }
                }
            }
            WM_LBUTTONUP => {
                if std::mem::take(&mut self.quick.as_mut()?.selecting) || self.quick.as_mut()?.bar.release() {
                    unsafe {
                        let _ = ReleaseCapture();
                    }
                    return Some(LRESULT(0));
                }
                let (x, y) = point(l, scale);
                let i = self.quick.as_ref()?.row_at(y)?;
                let id = self.quick_rows().get(i)?.id;
                if x > W - 44.0 {
                    self.clip_pin(id);
                } else {
                    self.quick.as_mut()?.cur = i;
                    self.quick_choose();
                }
            }
            WM_MOUSEWHEEL => {
                self.quick_wheel(((w.0 >> 16) as i16) as f32 / -120.0);
            }
            WM_DPICHANGED | WM_SIZE => self.quick_draw(),
            _ => return None,
        }
        Some(LRESULT(0))
    }

    fn quick_key(&mut self, vk: VIRTUAL_KEY) -> bool {
        let (ctrl, shift) = (ctrl_down(), key_down(VK_SHIFT));
        let rows = self.quick_rows();
        let (last, Some(q)) = (rows.len().saturating_sub(1), self.quick.as_mut()) else { return false };
        let (cur, end) = (q.cur, q.ed.caret == q.ed.text.len() && !q.ed.has_sel());
        match vk {
            VK_ESCAPE => self.quick = None,
            VK_RETURN => self.quick_choose(),
            VK_UP => self.quick_go(if cur == 0 { last } else { cur - 1 }),
            VK_DOWN => self.quick_go(if cur >= last { 0 } else { cur + 1 }),
            VK_PRIOR => self.quick_go(cur.saturating_sub(ROWS)),
            VK_NEXT => self.quick_go((cur + ROWS).min(last)),
            VK_DELETE if end => {
                if let Some(r) = rows.get(cur) {
                    self.clip_remove(r.id);
                }
            }
            VK_P if ctrl => {
                if let Some(r) = rows.get(cur) {
                    self.clip_pin(r.id);
                }
            }
            _ => {
                let (before, owner) = (q.ed.string(), q.win.hwnd.0 as isize);
                if !typed_key(&mut q.ed, vk, ctrl, shift, owner) {
                    return false;
                }
                if q.ed.string() == before { self.quick_draw() } else { self.quick_searched() }
            }
        }
        true
    }

    pub(crate) fn quick_draw(&mut self) {
        let Some(mut q) = self.quick.take() else { return };
        let look = self.pane_look();
        let rows = {
            let words = q.ed.string().to_lowercase();
            self.clip_rows().iter().filter(|r| r.matches(&words)).cloned().collect::<Vec<_>>()
        };
        let (cur, top, ed) = (q.cur, q.top.shown(), q.ed.clone());
        let (track, hot) = (q.track(rows.len()), q.bar.grown());
        self.set_font("");
        let shift = self.quick_shift(&q.ed);
        let label = |k: &str| crate::widgets::label(self.lang, k);
        crate::glide::drawn("quick", top);
        let res = q.win.draw(&self.gpu, |dc| {
            // The search field.
            let field = FIELD;
            self.win_text_box(dc, field, if look.glass { field.h / 2.0 } else { 4.0 }, 0.0, true, false, BoxLine::Usual(1.0), &look)?;
            self.glyph(dc, "\u{E721}", 12.0, field.right() - 20.0, field.y + 16.0, look.fg2)?;
            let (x, base) = (TEXT_X, field.y + 21.0);
            let text = ed.string();
            if text.is_empty() {
                self.text(dc, label("wClipFind"), Face::Text, 14.0, 400, x, base, 0.0, field.w - 50.0, look.fg2)?;
            }
            // (What was typed last stays in view.)
            let caret = self.quick_reach(&ed, ed.caret);
            r::push_clip(dc, r::rect(x - 1.0, field.y, field.w - 48.0, field.h));
            let (a, b) = ed.sel();
            if a != b {
                let at = |i: usize| self.quick_reach(&ed, i);
                r::fill_rect(dc, r::rect(x + at(a) - shift, field.y + 7.0, at(b) - at(a), 18.0), alpha(look.accent, 0.4))?;
            }
            self.text(dc, &text, Face::Text, 14.0, 400, x - shift, base, 0.0, 10_000.0, look.fg)?;
            r::fill_rect(dc, r::rect(x + caret - shift, field.y + 7.0, 1.0, 18.0), look.fg)?;
            r::pop_clip(dc);
            if rows.is_empty() {
                let k = if text.is_empty() { "wClipEmpty" } else { "wClipNone" };
                self.text(dc, label(k), Face::Text, 14.0, 400, W / 2.0, HEAD + 60.0, 0.5, W - 40.0, look.fg2)?;
            }
            r::push_clip(dc, r::rect(0.0, HEAD, W, ROWS as f32 * ROW));
            for (i, row) in rows.iter().enumerate().skip((top / ROW) as usize).take(ROWS + 1) {
                let at = Rect::new(6.0, HEAD + i as f32 * ROW - top, W - 12.0, ROW - 2.0);
                self.win_row(dc, at, 0.0, i == cur, &look)?;
                // (The names start in one line, after pictures and icons alike; a text has neither.)
                let mark = if row.is_picture() { Rect::new(at.x + 10.0, at.y + 4.0, 52.0, 34.0) } else { Rect::new(at.x + 24.0, at.y + 9.0, 24.0, 24.0) };
                self.clip_mark(dc, row, mark, look.fg2)?;
                let name = if row.is_text() { 14.0 } else { 72.0 };
                self.text(dc, &self.clip_label(row), Face::Text, 14.0, 400, at.x + name, at.y + 18.0, 0.0, at.w - 40.0 - name, look.fg)?;
                self.clip_about_line(dc, row, at.x + name, at.y + 31.0, at.right() - 40.0, look.fg2)?;
                if row.pinned || i == cur {
                    let ink = if row.pinned { look.accent } else { mix(look.fg3, look.fg2, 0.5) };
                    self.glyph(dc, "\u{E718}", 14.0, at.right() - 20.0, at.y + at.h / 2.0, ink)?;
                }
            }
            r::pop_clip(dc);
            if let Some(t) = &track {
                self.paint_scroll(dc, t, hot, look.fg, 1.0, 0.0)?;
            }
            let y = HEAD + ROWS as f32 * ROW;
            r::fill_rect(dc, r::rect(0.0, y, W, 1.0), look.line)?;
            self.text(dc, label(if q.to.is_some() { "wClipKeys" } else { "wClipKeysCopy" }), Face::Small, 12.0, 400, W / 2.0, y + 20.0, 0.5, W - 20.0, look.fg2).map(|_| ())
        });
        if let Err(e) = res {
            log::warn!("quick paste not drawn: {e}");
            if r::device_lost(&e) {
                return;
            }
        }
        self.quick = Some(q);
    }

    /// The colors of our own small windows: Windows' light or dark, the accent.
    pub(crate) fn pane_look(&self) -> crate::widgets::Look {
        let mut w = Widget { kind: "clipboard".into(), ..Default::default() };
        w.opts.insert("bg".into(), "glass".into());
        w.opts.insert("opacity".into(), "1".into());
        self.look(&w)
    }

    fn scale_at(&self, p: POINT) -> f32 {
        use windows::Win32::Graphics::Gdi::{MonitorFromPoint, MONITOR_DEFAULTTONEAREST};
        use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
        let (mut x, mut y) = (96, 96);
        unsafe {
            let _ = GetDpiForMonitor(MonitorFromPoint(p, MONITOR_DEFAULTTONEAREST), MDT_EFFECTIVE_DPI, &mut x, &mut y);
        }
        x.max(96) as f32 / 96.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_chosen_row_stays_in_view() {
        assert_eq!(scrolled(0.0, 0, 3), 0.0);
        assert_eq!(scrolled(0.0, 7, 20), 0.0);
        assert_eq!(scrolled(0.0, 8, 20), ROW);
        assert_eq!(scrolled(5.0 * ROW, 3, 20), 3.0 * ROW);
        assert_eq!(scrolled(0.0, 19, 20), 12.0 * ROW);
        // (Fewer rows after a search: no empty space above.)
        assert_eq!(scrolled(12.0 * ROW, 2, 5), 0.0);
        // Half a row in: that one is brought in whole.
        assert_eq!(scrolled(1.5 * ROW, 1, 20), ROW);
    }

    #[test]
    fn the_wheel_leaves_the_chosen_row_among_those_in_view() {
        assert_eq!(whole(0.0, 20), (0, 7));
        assert_eq!(whole(3.0 * ROW, 20), (3, 10));
        assert_eq!(whole(3.5 * ROW, 20), (4, 10));
        assert_eq!(whole(furthest(20), 20), (12, 19));
        assert_eq!(whole(0.0, 3), (0, 2));
        assert_eq!(whole(0.0, 0), (0, 0));
    }
}
