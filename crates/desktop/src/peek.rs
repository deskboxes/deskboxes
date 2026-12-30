//! The Space preview: the selected icon's picture, text, PDF or thumbnail in a window of its own,
//! as PowerToys' Peek shows it (which sees only Explorer's own icons, not ours). Left and right go
//! through the icons around it; Space or Esc closes it, Enter opens the file.
//!
//! Light on purpose: no browser engine and nothing kept. Pictures are read by Windows' own codecs
//! at the size they are shown, a PDF a page at a time, of a text its first part, all on a thread;
//! the window and what it shows are gone once closed. A file that is only in the cloud is not
//! downloaded for it.

use crate::app::{ctrl_down, App};
use crate::events::Ev;
use crate::glide::Glide;
use crate::panes::{Caption, fitted, point, work_at, Kind, PaneWin, TITLE_H};
use crate::widgets::{data, win};
use crate::widgets::gfx::{alpha, Face};
use deskboxes_core::snapshot::IconImage;
use crate::scrollbar::{PaneBar, Track};
use deskboxes_core::{ItemKey, Pt, Rect};
use deskboxes_render as r;
use std::path::{Path, PathBuf};
use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

/// How much of a text is read and shown.
const TEXT_BYTES: usize = 96 * 1024;
/// A slow file: the window comes up without waiting longer for it.
const WAIT_MS: u32 = 220;
const T_WAIT: usize = 1;
const PAD: f32 = 16.0;

/// What was read of a file, on its thread.
pub enum Loaded {
    /// It at the size shown, and its own size in pixels.
    Picture(IconImage, (u32, u32)),
    Text { text: String, cut: bool },
    Page { img: IconImage, page: u32, pages: u32 },
    /// Neither: its thumbnail or icon, and what is known of it.
    About { img: Option<IconImage>, thumb: bool, facts: Vec<String> },
}

enum View {
    Waiting,
    Picture(r::Bitmap),
    Text { text: String, cut: bool, lay: Option<(r::TextLayout, f32, f32)>, scroll: Glide },
    /// `turn`: how far below (1: a whole one) its place it still is, `was` the page it follows.
    Page { img: r::Bitmap, page: u32, pages: u32, turn: Glide, was: Option<r::Bitmap> },
    About { img: Option<r::Bitmap>, thumb: bool, facts: Vec<String> },
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Btn {
    Open,
    Pin,
    Caption(Caption),
}

pub struct Peek {
    pub win: PaneWin,
    /// The icons gone through, and which is shown.
    keys: Vec<ItemKey>,
    at: usize,
    path: String,
    name: String,
    opens_with: String,
    gen: u64,
    view: View,
    shown: bool,
    pinned: bool,
    hot: Option<Btn>,
    bar: PaneBar,
    /// The caption button held down.
    down: Option<Caption>,
    /// Pictures were read for this many pixels (a bigger window reads them again).
    for_px: (u32, u32),
    wheel: i32,
    /// The page turned from, until the next is read.
    turned: Option<u32>,
}

/// The window as it is drawn.
struct Shown<'a> {
    size: (f32, f32),
    icon: Option<r::Bitmap>,
    name: &'a str,
    open: &'a str,
    buttons: &'a [(Btn, Rect)],
    view: &'a View,
    hot: Option<Btn>,
    pinned: bool,
    down: Option<Caption>,
    maximized: bool,
    front: bool,
    /// A long text's scroll bar, and how lit it is.
    bar: Option<(Track, crate::scrollbar::Grown)>,
}

impl Peek {
    /// The page turned from is out of view: its picture is not needed any more.
    pub fn settle(&mut self) {
        let still = !self.moving();
        if let View::Page { was, .. } = &mut self.view {
            was.take_if(|_| still);
        }
    }

    pub fn moving(&self) -> bool {
        let glides = match &self.view {
            View::Text { scroll, .. } => scroll.moving(),
            View::Page { turn, .. } => turn.moving(),
            _ => false,
        };
        glides || self.bar.moving()
    }

    /// A long text's scroll bar.
    fn track(&self) -> Option<Track> {
        let View::Text { lay: Some((_, _, tall)), scroll, .. } = &self.view else { return None };
        let (w, h) = self.win.size();
        let (body, room) = (h - TITLE_H, h - TITLE_H - PAD);
        Track::right(w - 4.0, TITLE_H, body - 4.0, room, tall - room, scroll.shown())
    }
}

impl App {
    /// Space on the desktop: the selected icon's preview, or away with it.
    pub fn peek_toggle(&mut self) -> bool {
        if !self.settings.extras.peek {
            return false;
        }
        let chosen = self.selected_in_order();
        let Some(key) = chosen.first().cloned() else { return false };
        if self.peek.as_ref().is_some_and(|p| p.keys.get(p.at) == Some(&key)) {
            self.peek_close();
            return true;
        }
        // Several selected: through those. One: through the icons next to it, in its box or loose.
        let keys = if chosen.len() > 1 {
            chosen
        } else {
            let cells = self.visible_cells();
            let place = cells.iter().find(|c| c.0 == key).map(|c| c.2);
            cells.into_iter().filter(|c| Some(c.2) == place).map(|c| c.0).collect()
        };
        let at = keys.iter().position(|k| *k == key).unwrap_or(0);
        self.peek_open(keys, at);
        true
    }

    fn peek_open(&mut self, keys: Vec<ItemKey>, at: usize) {
        if let Some(p) = self.peek.as_mut() {
            p.keys = keys;
            self.peek_go(at);
            return;
        }
        let scale = self.scale;
        let work = work_at((self.mon.left + self.mon.right) / 2, (self.mon.top + self.mon.bottom) / 2);
        let (ww, wh) = (work.right - work.left, work.bottom - work.top);
        let (w, h) = (((900.0 * scale) as i32).min(ww * 7 / 10), ((620.0 * scale) as i32).min(wh * 7 / 10));
        let at_px = fitted(work, work.left + (ww - w) / 2, work.top + (wh - h) / 2, w, h);
        match PaneWin::open(&self.gpu, Kind::Window, "", at_px, self.light, self.glass_plain) {
            Ok(win) => {
                self.peek = Some(Peek {
                    win, keys, at, path: String::new(), name: String::new(), opens_with: String::new(), gen: 0, view: View::Waiting,
                    shown: false, pinned: false, hot: None, bar: PaneBar::default(), down: None, for_px: (0, 0), wheel: 0, turned: None,
                });
                self.peek_go(at);
            }
            Err(e) => log::warn!("preview: no window: {e}"),
        }
    }

    pub fn peek_close(&mut self) {
        if self.peek.take().is_some() {
            unsafe {
                let _ = SetForegroundWindow(self.hwnd);
                let _ = SetFocus(Some(self.hwnd));
            }
            // (Its pictures' memory now, not whenever.)
            self.gpu.trim();
        }
    }

    /// Show the `to`th of the icons (the desktop's selection goes along).
    fn peek_go(&mut self, to: usize) {
        let Some(p) = self.peek.as_mut() else { return };
        let Some(key) = p.keys.get(to).cloned() else { return };
        (p.at, p.turned) = (to, None);
        let Some(item) = self.items.get(&key) else { return };
        // (A shortcut to a file: what it leads to.)
        let link = Some(item.link.clone()).filter(|l| item.ext.eq_ignore_ascii_case(".lnk") && !l.is_empty() && Path::new(l).exists());
        let path = link.unwrap_or_else(|| item.parsing_name.clone());
        let name = item.display_name.clone();
        let title = if p.keys.len() > 1 { format!("({}/{})  {name}", to + 1, p.keys.len()) } else { name };
        unsafe {
            let _ = SetWindowTextW(p.win.hwnd, &HSTRING::from(title.as_str()));
        }
        (p.opens_with, p.path, p.name) = (opens_with(&path), path, title);
        if self.sel.set.len() <= 1 {
            self.sel.select_only(&key);
            self.invalidate();
        }
        self.peek_load(0);
    }

    fn peek_load(&mut self, page: u32) {
        let Some(p) = self.peek.as_mut() else { return };
        // (Numbers go on over windows: one closed meanwhile gets no answer meant for another.)
        self.peek_gen += 1;
        p.gen = self.peek_gen;
        let (w, h) = p.win.size();
        let s = p.win.scale();
        p.for_px = ((w * s) as u32, ((h - TITLE_H) * s) as u32);
        if !p.shown {
            // (The window takes the first one's shape: as big as that can get.)
            let (w, h) = most(&p.win);
            p.for_px = (w as u32, h as u32);
        }
        let (gen, path, px, pl) = (p.gen, p.path.clone(), p.for_px, self.lang == deskboxes_i18n::Lang::Pl);
        if !p.shown {
            unsafe {
                SetTimer(Some(p.win.hwnd), T_WAIT, WAIT_MS, None);
            }
        }
        let made = std::thread::Builder::new().name("dbx-peek".into()).spawn(move || {
            let _com = deskboxes_shell::com_mta();
            let t = std::time::Instant::now();
            let got = load(&path, px, page, pl);
            log::info!("preview read in {:.0} ms", t.elapsed().as_secs_f64() * 1000.0);
            crate::events::post(Ev::Peek(gen, got));
        });
        if let Err(e) = made {
            log::warn!("preview: no thread: {e}");
        }
    }

    pub fn peek_got(&mut self, gen: u64, got: Loaded) {
        if self.peek.as_ref().is_none_or(|p| p.gen != gen) {
            return;
        }
        let bitmap = |i: &IconImage| self.gpu.bitmap(i).inspect_err(|e| log::warn!("preview: {e}")).ok();
        let mut fit = None;
        let view = match got {
            Loaded::Picture(i, size) => {
                fit = Some(size);
                bitmap(&i).map(View::Picture)
            }
            Loaded::Page { img, page, pages } => {
                fit = Some((img.w, img.h));
                bitmap(&img).map(|img| View::Page { img, page, pages, turn: Glide::default(), was: None })
            }
            Loaded::Text { text, cut } => Some(View::Text { text, cut, lay: None, scroll: Glide::default() }),
            Loaded::About { img, thumb, facts } => Some(View::About { img: img.as_ref().and_then(bitmap), thumb, facts }),
        };
        let s = self.scroll_s() * 1.5;
        let Some(p) = self.peek.as_mut() else { return };
        let old = std::mem::replace(&mut p.view, view.unwrap_or(View::About { img: None, thumb: false, facts: vec![] }));
        // The next page comes up after the one before, as if one long sheet scrolled.
        if let (Some(from), View::Page { page, turn, was, .. }, View::Page { img, .. }) = (p.turned.take(), &mut p.view, old) {
            if s > 0.0 && *page != from {
                *turn = Glide::at(if *page > from { 1.0 } else { -1.0 });
                turn.go(0.0, s);
                *was = Some(img);
            }
        }
        if !p.shown {
            // (The first one makes the window its shape; the next ones fit in it.)
            if let Some((w, h)) = fit {
                shape(&p.win, w, h);
            }
            self.peek_show();
        }
        self.panes_glide();
        self.peek_draw();
    }

    fn peek_show(&mut self) {
        let Some(p) = self.peek.as_mut().filter(|p| !p.shown) else { return };
        p.shown = true;
        unsafe {
            let _ = KillTimer(Some(p.win.hwnd), T_WAIT);
        }
        self.peek_draw();
        if let Some(p) = &self.peek {
            p.win.show();
        }
    }

    fn peek_step(&mut self, by: i32) {
        let Some((at, n)) = self.peek.as_ref().map(|p| (p.at as i32, p.keys.len() as i32)) else { return };
        if n > 1 {
            self.peek_go((at + by).rem_euclid(n) as usize);
        }
    }

    /// A text scrolls by `lines`, a PDF turns its pages.
    fn peek_scroll(&mut self, lines: f32) {
        let s = self.scroll_s();
        let Some(p) = self.peek.as_mut() else { return };
        let room = p.win.size().1 - TITLE_H - PAD;
        match &mut p.view {
            View::Text { lay: Some((_, _, h)), scroll, .. } => {
                scroll.go((scroll.to() + lines * 18.0).clamp(0.0, (*h - room).max(0.0)), s);
                self.panes_glide();
                self.peek_draw();
            }
            View::Page { page, pages, .. } => {
                let from = *page;
                let to = if lines > 0.0 { (from + 1).min(*pages - 1) } else { from.saturating_sub(1) };
                if to != from {
                    p.turned = Some(from);
                    self.peek_load(to);
                }
            }
            _ => {}
        }
    }

    /// Its thumb is held: the text is there at once.
    fn peek_scroll_to(&mut self, to: f32) {
        if let Some(View::Text { scroll, .. }) = self.peek.as_mut().map(|p| &mut p.view) {
            *scroll = Glide::at(to);
        }
        self.panes_glide();
        self.peek_draw();
    }

    /// The title bar's buttons, left to right.
    fn peek_buttons(&self) -> Vec<(Btn, Rect)> {
        self.peek.as_ref().map(|p| self.peek_buttons_in(p.win.size().0, &p.opens_with)).unwrap_or_default()
    }

    /// Those of a window `w` wide, for a file that opens in `app`.
    fn peek_buttons_in(&self, w: f32, app: &str) -> Vec<(Btn, Rect)> {
        let all = Caption::all(w);
        let right = all[0].1.x - 4.0;
        let pin = Rect::new(right - 40.0, 5.0, 36.0, 30.0);
        let mut v = vec![(Btn::Pin, pin)];
        v.extend(all.map(|(c, r)| (Btn::Caption(c), r)));
        if !app.is_empty() {
            let w = self.text_width(&self.peek_open_text(app), Face::Text, 12.0, 400) + 44.0;
            if pin.x - 8.0 - w > 120.0 {
                v.insert(0, (Btn::Open, Rect::new(pin.x - 8.0 - w, 5.0, w, 30.0)));
            }
        }
        v
    }

    fn peek_open_text(&self, app: &str) -> String {
        crate::widgets::label(self.lang, "peekOpenWith").replace("{app}", app)
    }

    pub(crate) fn peek_button_at(&self, x: f32, y: f32) -> Option<Btn> {
        self.peek_buttons().into_iter().find(|(_, r)| r.contains(deskboxes_core::Pt { x, y })).map(|(b, _)| b)
    }

    fn peek_open_file(&mut self) {
        let Some(path) = self.peek.as_ref().map(|p| p.path.clone()) else { return };
        self.peek_close();
        deskboxes_shell::open_default(vec![path], self.hwnd.0 as isize);
    }

    pub(crate) fn peek_message(&mut self, m: u32, w: WPARAM, l: LPARAM) -> Option<LRESULT> {
        let scale = self.peek.as_ref()?.win.scale();
        match m {
            WM_CLOSE => self.peek_close(),
            WM_TIMER if w.0 == T_WAIT => self.peek_show(),
            WM_KEYDOWN => {
                let again = l.0 & (1 << 30) != 0;
                let text = matches!(self.peek.as_ref()?.view, View::Text { .. } | View::Page { .. });
                match VIRTUAL_KEY(w.0 as u16) {
                    // (Held down since it opened this: not again.)
                    VK_SPACE if again => {}
                    VK_SPACE | VK_ESCAPE => self.peek_close(),
                    VK_RETURN => self.peek_open_file(),
                    VK_LEFT => self.peek_step(-1),
                    VK_RIGHT => self.peek_step(1),
                    VK_UP if text => self.peek_scroll(-3.0),
                    VK_DOWN if text => self.peek_scroll(3.0),
                    VK_UP => self.peek_step(-1),
                    VK_DOWN => self.peek_step(1),
                    VK_PRIOR => self.peek_scroll(-25.0),
                    VK_NEXT => self.peek_scroll(25.0),
                    VK_HOME => self.peek_scroll(-1e6),
                    VK_END => self.peek_scroll(1e6),
                    VK_C if ctrl_down() => {
                        let path = self.peek.as_ref()?.path.clone();
                        self.copy_items(vec![path], false);
                    }
                    _ => return None,
                }
            }
            WM_MOUSEWHEEL => {
                let p = self.peek.as_mut()?;
                let delta = ((w.0 >> 16) as i16) as i32;
                if matches!(p.view, View::Text { .. }) {
                    self.peek_scroll(-3.0 * delta as f32 / 120.0);
                    return Some(LRESULT(0));
                }
                p.wheel += delta;
                let notches = p.wheel / 120;
                p.wheel %= 120;
                if notches != 0 {
                    match p.view {
                        View::Page { .. } => self.peek_scroll(-notches as f32),
                        _ => self.peek_step(-notches.signum()),
                    }
                }
            }
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK if self.peek.as_ref()?.track().is_some_and(|t| { let (x, y) = point(l, scale); t.zone.contains(Pt { x, y }) }) => {
                let (x, y) = point(l, scale);
                let p = self.peek.as_mut()?;
                let to = p.bar.press(p.track(), Pt { x, y })?;
                unsafe {
                    SetCapture(p.win.hwnd);
                }
                self.peek_scroll_to(to);
            }
            WM_LBUTTONUP if self.peek.as_ref()?.bar.held() => {
                self.peek.as_mut()?.bar.release();
                unsafe {
                    let _ = ReleaseCapture();
                }
            }
            WM_CAPTURECHANGED if self.peek.as_ref()?.bar.held() => {
                self.peek.as_mut()?.bar.release();
            }
            WM_MOUSEMOVE if self.peek.as_ref()?.bar.held() => {
                let (x, y) = point(l, scale);
                let p = self.peek.as_ref()?;
                let to = p.bar.drag(p.track(), Pt { x, y })?;
                self.peek_scroll_to(to);
            }
            WM_MOUSEMOVE | WM_NCMOUSEMOVE | WM_MOUSELEAVE | WM_NCMOUSELEAVE => {
                let hot = match m {
                    WM_MOUSEMOVE => { let (x, y) = point(l, scale); self.peek_button_at(x, y) }
                    WM_NCMOUSEMOVE => Caption::of(w.0).map(Btn::Caption),
                    _ => None,
                };
                let p = self.peek.as_mut()?;
                // (Held down, and off it: let go, as Windows' own.)
                if hot != p.down.map(Btn::Caption) {
                    p.down = None;
                }
                let at = (m == WM_MOUSEMOVE).then(|| { let (x, y) = point(l, scale); Pt { x, y } });
                let bar = p.bar.hover(p.track(), at);
                if (std::mem::replace(&mut p.hot, hot) != hot) | bar {
                    let outside = if m == WM_NCMOUSEMOVE { TME_NONCLIENT } else { Default::default() };
                    let mut t = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE | outside, hwndTrack: p.win.hwnd, dwHoverTime: 0 };
                    unsafe {
                        let _ = TrackMouseEvent(&mut t);
                    }
                    self.panes_glide();
                    self.peek_draw();
                }
                if m == WM_NCMOUSEMOVE {
                    return None;
                }
            }
            // (Only our own buttons: the title bar and the edges are Windows' to move and size by.)
            WM_NCLBUTTONDOWN | WM_NCLBUTTONDBLCLK if Caption::of(w.0).is_some() => {
                self.peek.as_mut()?.down = Caption::of(w.0);
                self.peek_draw();
            }
            WM_NCLBUTTONUP if Caption::of(w.0).is_some() => {
                let p = self.peek.as_mut()?;
                let c = p.down.take().filter(|c| Caption::of(w.0) == Some(*c));
                if let Some(c) = c {
                    p.win.press(c);
                }
                self.peek_draw();
            }
            // (The buttons are quiet while another window is in front.)
            WM_ACTIVATE => {
                self.peek_draw();
                return None;
            }
            WM_LBUTTONUP => {
                let (x, y) = point(l, scale);
                match self.peek_button_at(x, y)? {
                    Btn::Open => self.peek_open_file(),
                    Btn::Caption(_) => {}
                    Btn::Pin => {
                        let p = self.peek.as_mut()?;
                        p.pinned = !p.pinned;
                        unsafe {
                            let _ = SetWindowPos(p.win.hwnd, Some(if p.pinned { HWND_TOPMOST } else { HWND_NOTOPMOST }), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
                        }
                        self.peek_draw();
                    }
                }
            }
            WM_LBUTTONDBLCLK => self.peek_open_file(),
            WM_GETMINMAXINFO => {
                let i = unsafe { &mut *(l.0 as *mut MINMAXINFO) };
                i.ptMinTrackSize = POINT { x: (420.0 * scale) as i32, y: (240.0 * scale) as i32 };
            }
            WM_SIZE if w.0 != SIZE_MINIMIZED as usize => {
                self.peek_draw();
                // A picture shown much bigger than it was read for: read again.
                let p = self.peek.as_ref()?;
                let ((ww, wh), s) = (p.win.size(), p.win.scale());
                let grown = ww * s > p.for_px.0 as f32 * 1.25 || (wh - TITLE_H) * s > p.for_px.1 as f32 * 1.25;
                if p.shown && grown {
                    match p.view {
                        View::Picture(_) => self.peek_load(0),
                        View::Page { page, .. } => self.peek_load(page),
                        _ => {}
                    }
                }
                return None;
            }
            WM_DPICHANGED => {
                let r = unsafe { *(l.0 as *const RECT) };
                let h = self.peek.as_ref()?.win.hwnd;
                unsafe {
                    let _ = SetWindowPos(h, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
                }
                self.peek_draw();
            }
            _ => return None,
        }
        Some(LRESULT(0))
    }

    pub(crate) fn peek_draw(&mut self) {
        self.set_font("");
        let buttons = self.peek_buttons();
        let Some(mut p) = self.peek.take() else { return };
        let open = self.peek_open_text(&p.opens_with);
        let look = self.pane_look();
        let (w, h) = p.win.size();
        let body = Rect::new(0.0, TITLE_H, w, (h - TITLE_H).max(1.0));
        if let View::Text { text, lay, scroll, .. } = &mut p.view {
            let width = (w - 2.0 * PAD).max(40.0);
            if lay.as_ref().is_none_or(|l| (l.1 - width).abs() > 0.5) {
                *lay = self.peek_text(text, width).map(|l| {
                    let h = r::text_height(&l);
                    (l, width, h)
                });
            }
            if let Some((_, _, th)) = lay {
                let most = (*th - (body.h - PAD)).max(0.0);
                if scroll.to() > most {
                    *scroll = Glide::at(most);
                }
            }
        }
        let bar = p.track().map(|t| (t, p.bar.grown()));
        match &p.view {
            View::Text { scroll, .. } => crate::glide::drawn("text", scroll.shown()),
            View::Page { turn, .. } => crate::glide::drawn("page", turn.shown()),
            _ => {}
        }
        let front = unsafe { GetForegroundWindow() } == p.win.hwnd;
        let icon = p.keys.get(p.at).and_then(|k| self.items.get(k)).and_then(|i| self.bitmaps.get(&i.icon)).cloned();
        let shown = Shown { size: (w, h), icon, name: &p.name, open: &open, buttons: &buttons, view: &p.view, hot: p.hot, pinned: p.pinned, down: p.down, maximized: p.win.maximized(), front, bar };
        let res = p.win.draw(&self.gpu, |dc| self.peek_paint(dc, &shown, &look));
        if let Err(e) = res {
            log::warn!("preview not drawn: {e}");
            if r::device_lost(&e) {
                return;
            }
        }
        self.peek = Some(p);
    }

    /// What is in the window.
    fn peek_paint(&self, dc: &r::Dc, p: &Shown, look: &crate::widgets::Look) -> r::R<()> {
        let Shown { size: (w, h), name, open, buttons, view, hot, pinned, down, maximized, front, .. } = *p;
        let body = Rect::new(0.0, TITLE_H, w, (h - TITLE_H).max(1.0));
        let end = buttons.iter().map(|b| b.1.x).fold(w, f32::min);
        let mut x = 14.0;
        if let Some(b) = &p.icon {
            r::draw_bitmap(dc, b, r::rect(x, 12.0, 16.0, 16.0), 1.0);
            x += 26.0;
        }
        self.text(dc, name, Face::Text, 12.0, 400, x, 24.5, 0.0, end - x - 12.0, look.fg)?;
        for (b, at) in buttons {
            let over = hot == Some(*b);
            if let Btn::Caption(c) = b {
                let held = down == Some(*c);
                let red = r::rgba(0xC4, 0x2B, 0x1C, if held { 0.9 } else { 1.0 });
                let (back, ink) = match c {
                    Caption::Close if over => (red, r::rgba(255, 255, 255, 1.0)),
                    _ if over => (alpha(look.fg, if held { 0.04 } else { 0.06 }), look.fg),
                    _ => (alpha(look.fg, 0.0), if front { look.fg } else { look.fg3 }),
                };
                r::fill_rect(dc, r::rect(at.x, at.y, at.w, at.h), back)?;
                self.glyph(dc, c.glyph(maximized), 10.0, at.x + at.w / 2.0, at.y + at.h / 2.0, ink)?;
                continue;
            }
            let on = *b == Btn::Pin && pinned;
            if *b == Btn::Open {
                self.win_text_button(dc, "", *at, (if over { 1.0 } else { 0.0 }, 0, crate::flex::Pressed::Undo), look)?;
            } else if over || on {
                r::fill_round(dc, r::rect(at.x, at.y, at.w, at.h), 4.0, win::subtle(look.light))?;
            }
            let mid = at.y + at.h / 2.0;
            match b {
                Btn::Open => {
                    self.glyph(dc, "\u{E8A7}", 13.0, at.x + 16.0, mid, look.fg)?;
                    self.text(dc, open, Face::Text, 12.0, 400, at.x + 32.0, mid + 4.5, 0.0, at.w - 36.0, look.fg)?;
                }
                Btn::Caption(_) => {}
                Btn::Pin => self.glyph(dc, if pinned { "\u{E77A}" } else { "\u{E718}" }, 14.0, at.x + at.w / 2.0, mid, if on { look.accent } else { look.fg })?,
            }
        }
        let picture = |b: &r::Bitmap, room: Rect, grow: bool| {
            let s = unsafe { b.GetPixelSize() };
            let at = fit_in(room, s.width as f32, s.height as f32, if grow { f32::MAX } else { 1.0 / self.scale });
            r::draw_bitmap(dc, b, r::rect(at.x, at.y, at.w, at.h), 1.0);
            at
        };
        match view {
            View::Waiting => self.glyph(dc, "\u{E712}", 22.0, w / 2.0, body.y + body.h / 2.0, look.fg2)?,
            View::Picture(b) => {
                picture(b, body, false);
            }
            View::Page { img, page, pages, turn, was } => {
                let room = if *pages > 1 { Rect::new(0.0, body.y, w, body.h - 30.0) } else { body };
                let off = turn.shown();
                r::push_clip(dc, r::rect(room.x, room.y, room.w, room.h));
                if let Some(was) = was.as_ref().filter(|_| off != 0.0) {
                    picture(was, room.offset(0.0, (off - off.signum()) * room.h), false);
                }
                picture(img, room.offset(0.0, off * room.h), false);
                r::pop_clip(dc);
                if *pages > 1 {
                    self.text(dc, &format!("{} / {pages}", page + 1), Face::Small, 12.0, 400, w / 2.0, h - 10.0, 0.5, 200.0, look.fg2)?;
                }
            }
            View::Text { lay, scroll, cut, .. } => {
                if let Some((l, _, th)) = lay {
                    let scroll = scroll.shown();
                    r::push_clip(dc, r::rect(0.0, body.y, w, body.h));
                    r::draw_text(dc, l, PAD, body.y + 4.0 - scroll, look.fg)?;
                    r::pop_clip(dc);
                    let room = body.h - PAD;
                    if let Some((t, hot)) = &p.bar {
                        self.paint_scroll(dc, t, *hot, look.fg, 1.0, 0.0)?;
                    }
                    if *cut && scroll >= *th - room - 1.0 {
                        let t = crate::widgets::label(self.lang, "peekCut");
                        let tw = self.text_width(t, Face::Small, 12.0, 400) + 18.0;
                        let on = win::flyout(dc, Rect::new(w / 2.0 - tw / 2.0, h - 40.0, tw, 28.0), 4.0, look.light)?;
                        self.text(dc, t, Face::Small, 12.0, 400, w / 2.0, h - 21.5, 0.5, tw, on.fg)?;
                    }
                }
            }
            View::About { img, thumb, facts } => {
                let below = facts.len() as f32 * 20.0 + PAD;
                let room = Rect::new(PAD, body.y, w - 2.0 * PAD, (body.h - below - PAD).max(40.0));
                let mut y = body.y + body.h * 0.45;
                if let Some(b) = img {
                    // (An icon at most its own 256 px.)
                    let room = if *thumb { room } else { fit_in(room, 128.0, 128.0, 1.0) };
                    y = picture(b, room, !*thumb).bottom() + PAD + 8.0;
                }
                for (i, f) in facts.iter().enumerate() {
                    let (size, weight, ink) = if i == 0 { (14.0, 600, look.fg) } else { (12.0, 400, look.fg2) };
                    self.text(dc, f, Face::Text, size, weight, w / 2.0, y + i as f32 * 20.0, 0.5, w - 2.0 * PAD, ink)?;
                }
            }
        }
        Ok(())
    }

    fn peek_text(&self, text: &str, width: f32) -> Option<r::TextLayout> {
        let tf = self.gpu.text_format("Consolas", 13.0, false).ok()?;
        let u: Vec<u16> = text.encode_utf16().collect();
        unsafe { self.gpu.dwrite.CreateTextLayout(&u, &tf, width, 1e7) }.inspect_err(|e| log::warn!("preview: text: {e}")).ok()
    }
}

/// `w` x `h` pixels in the middle of `room`, its shape kept, at most `most` DIPs a pixel.
fn fit_in(room: Rect, w: f32, h: f32, most: f32) -> Rect {
    let k = (room.w / w.max(1.0)).min(room.h / h.max(1.0)).min(most);
    let (w, h) = (w * k, h * k);
    Rect::new(room.x + (room.w - w) / 2.0, room.y + (room.h - h) / 2.0, w, h)
}

fn rect_of(win: &PaneWin) -> RECT {
    let mut at = RECT::default();
    unsafe {
        let _ = GetWindowRect(win.hwnd, &mut at);
    }
    at
}

/// The most room a preview takes by itself, px: 70 % of the screen, less the title bar.
fn most(win: &PaneWin) -> (f32, f32) {
    let at = rect_of(win);
    let work = work_at((at.left + at.right) / 2, (at.top + at.bottom) / 2);
    ((work.right - work.left) as f32 * 0.7, (work.bottom - work.top) as f32 * 0.7 - TITLE_H * win.scale())
}

/// The window the shape of a `w` x `h` picture, around its own middle.
fn shape(win: &PaneWin, w: u32, h: u32) {
    let at = rect_of(win);
    let (mx, my) = ((at.left + at.right) / 2, (at.top + at.bottom) / 2);
    let work = work_at(mx, my);
    let s = win.scale();
    let title = TITLE_H * s;
    let (ww, wh) = most(win);
    // (Its unseen edges for resizing are around what it shows.)
    let (cw, ch) = win.size();
    let edge = (at.right - at.left - (cw * s).round() as i32, at.bottom - at.top - (ch * s).round() as i32);
    let k = (ww / w.max(1) as f32).min(wh / h.max(1) as f32).min(1.0);
    let (w, h) = ((w as f32 * k).max(560.0 * s).min(ww) as i32, (h as f32 * k).max(300.0 * s).min(wh) as i32 + title as i32);
    let (w, h) = (w + edge.0, h + edge.1);
    let to = fitted(work, mx - w / 2, my - h / 2, w, h);
    unsafe {
        let _ = SetWindowPos(win.hwnd, None, to.left, to.top, to.right - to.left, to.bottom - to.top, SWP_NOZORDER | SWP_NOACTIVATE);
    }
}

/// The name of the program a double-click opens `path` with ("" for a folder or none).
fn opens_with(path: &str) -> String {
    use windows::Win32::UI::Shell::{AssocQueryStringW, ASSOCF_NONE, ASSOCSTR_FRIENDLYAPPNAME};
    let Some(ext) = Path::new(path).extension().and_then(|e| e.to_str()).filter(|e| !e.eq_ignore_ascii_case("exe")) else { return String::new() };
    if Path::new(path).is_dir() {
        return String::new();
    }
    let ext = HSTRING::from(format!(".{ext}"));
    let mut buf = [0u16; 260];
    let mut n = buf.len() as u32;
    let ok = unsafe { AssocQueryStringW(ASSOCF_NONE, ASSOCSTR_FRIENDLYAPPNAME, PCWSTR(ext.as_ptr()), PCWSTR::null(), Some(windows::core::PWSTR(buf.as_mut_ptr())), &mut n) }.is_ok();
    if ok { String::from_utf16_lossy(&buf[..(n.max(1) - 1) as usize]) } else { String::new() }
}

// ------------------------------------------------------------------ on the thread

/// Read `path` for a view of `px` pixels: page `page` of it, if it has pages.
fn load(path: &str, px: (u32, u32), page: u32, pl: bool) -> Loaded {
    use std::os::windows::fs::MetadataExt;
    let p = PathBuf::from(path);
    // (The Recycle Bin and such have no path.)
    let Some(meta) = (!path.starts_with("::")).then(|| std::fs::metadata(&p).ok()).flatten() else { return about(path, None, true, pl) };
    // FILE_ATTRIBUTE_OFFLINE, _RECALL_ON_OPEN, _RECALL_ON_DATA_ACCESS: reading it would download it.
    let away = meta.file_attributes() & (0x1000 | 0x4_0000 | 0x40_0000) != 0;
    if meta.is_dir() || away {
        return about(path, Some(&meta), true, pl);
    }
    let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
    if data::is_picture(&ext) {
        match data::decode_fit(&p, px) {
            Ok((img, size)) => return Loaded::Picture(img, size),
            Err(e) => log::info!("preview: not read as a picture: {e}"),
        }
    }
    if ext == "pdf" {
        match pdf_page(&p, px, page) {
            Ok(x) => return x,
            Err(e) => log::info!("preview: not read as a PDF: {e}"),
        }
    }
    if let Some((text, cut)) = text_of(&p) {
        return Loaded::Text { text, cut };
    }
    about(path, Some(&meta), false, pl)
}

/// Its thumbnail (a video's frame, a document's first page), else its icon; name, type, size, date.
fn about(path: &str, meta: Option<&std::fs::Metadata>, icon_only: bool, pl: bool) -> Loaded {
    let thumb = if icon_only { None } else { deskboxes_shell::icons::thumbnail(path, 1024) };
    let has = thumb.is_some();
    let img = thumb.or_else(|| deskboxes_shell::icons::item_icon(path, 256));
    let mut facts = vec![deskboxes_shell::items::display_name(path).unwrap_or_else(|| path.to_string())];
    let lang = if pl { deskboxes_i18n::Lang::Pl } else { deskboxes_i18n::Lang::En };
    if let Some(m) = meta {
        if m.is_dir() {
            let n = std::fs::read_dir(path).map(|d| d.take(10_000).count()).unwrap_or(0);
            facts.push(crate::widgets::label(lang, "peekItems").replace("{n}", &n.to_string()));
        } else {
            facts.push(size_text(m.len()));
        }
        if let Some(t) = m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).and_then(|d| data::local_epoch(d.as_secs())) {
            let (y, mo, d) = deskboxes_core::cal::date((t / 86_400) as i64);
            let day = data::date_text(&data::Now { y, mo, d, ..Default::default() }, "d MMMM yyyy");
            facts.push(format!("{day}, {}", crate::widgets::clock_text((t % 86_400 / 60) as u32)));
        }
    }
    Loaded::About { img, thumb: has, facts }
}

pub(crate) fn size_text(bytes: u64) -> String {
    let mut b = [0u16; 64];
    let p = unsafe { windows::Win32::UI::Shell::StrFormatByteSizeW(bytes as i64, &mut b) };
    if p.is_null() { format!("{bytes} B") } else { String::from_utf16_lossy(&b[..b.iter().position(|c| *c == 0).unwrap_or(0)]) }
}

/// The start of a file that is text (None: it is not), and whether there is more.
fn text_of(path: &Path) -> Option<(String, bool)> {
    use std::io::Read;
    let mut f = std::fs::File::open(path).ok()?;
    let mut b = Vec::with_capacity(TEXT_BYTES + 1);
    (&mut f).take(TEXT_BYTES as u64 + 1).read_to_end(&mut b).ok()?;
    let cut = b.len() > TEXT_BYTES;
    b.truncate(TEXT_BYTES);
    read_text(&b, cut).map(|t| (t, cut))
}

fn read_text(b: &[u8], cut: bool) -> Option<String> {
    let wide = |b: &[u8], f: fn([u8; 2]) -> u16| String::from_utf16_lossy(&b.chunks_exact(2).map(|p| f([p[0], p[1]])).collect::<Vec<_>>());
    let t = match b {
        [0xFF, 0xFE, rest @ ..] => wide(rest, u16::from_le_bytes),
        [0xFE, 0xFF, rest @ ..] => wide(rest, u16::from_be_bytes),
        _ => {
            let b = b.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(b);
            // (Bytes no text has: a program, an archive, a document.)
            if b.iter().any(|c| *c < 0x20 && !matches!(c, 9 | 10 | 12 | 13 | 27)) {
                return None;
            }
            match std::str::from_utf8(b) {
                Ok(s) => s.to_string(),
                // (Only a letter cut in two at the end.)
                Err(e) if cut && e.valid_up_to() + 4 > b.len() => String::from_utf8_lossy(&b[..e.valid_up_to()]).into_owned(),
                Err(_) => ansi(b),
            }
        }
    };
    Some(t.replace("\r\n", "\n").replace('\t', "    "))
}

/// Text in Windows' own code page (older Polish files, say).
fn ansi(b: &[u8]) -> String {
    use windows::Win32::Globalization::{MultiByteToWideChar, CP_ACP, MULTI_BYTE_TO_WIDE_CHAR_FLAGS};
    let mut out = vec![0u16; b.len()];
    let n = unsafe { MultiByteToWideChar(CP_ACP, MULTI_BYTE_TO_WIDE_CHAR_FLAGS(0), b, Some(&mut out)) };
    String::from_utf16_lossy(&out[..n.max(0) as usize])
}

/// Page `page` of a PDF as Windows itself draws it, about `px` big.
fn pdf_page(path: &Path, px: (u32, u32), page: u32) -> windows::core::Result<Loaded> {
    use windows::Data::Pdf::{PdfDocument, PdfPageRenderOptions};
    use windows::Storage::{StorageFile, Streams::{DataReader, InMemoryRandomAccessStream}};
    let file = StorageFile::GetFileFromPathAsync(&HSTRING::from(path.as_os_str()))?.join()?;
    let doc = PdfDocument::LoadFromFileAsync(&file)?.join()?;
    let pages = doc.PageCount()?;
    let page = page.min(pages.saturating_sub(1));
    let p = doc.GetPage(page)?;
    let s = p.Size()?;
    let k = (px.0 as f32 / s.Width.max(1.0)).min(px.1 as f32 / s.Height.max(1.0));
    let o = PdfPageRenderOptions::new()?;
    o.SetDestinationWidth(((s.Width * k) as u32).clamp(16, 4096))?;
    o.SetDestinationHeight(((s.Height * k) as u32).clamp(16, 4096))?;
    let out = InMemoryRandomAccessStream::new()?;
    p.RenderWithOptionsToStreamAsync(&out, &o)?.join()?;
    let n = out.Size()?.min(256 << 20) as u32;
    let rd = DataReader::CreateDataReader(&out.GetInputStreamAt(0)?)?;
    rd.LoadAsync(n)?.join()?;
    let mut bytes = vec![0u8; n as usize];
    rd.ReadBytes(&mut bytes)?;
    Ok(Loaded::Page { img: data::decode_whole(&bytes)?, page, pages })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_is_told_from_programs() {
        assert_eq!(read_text(b"a\r\n\tb", false).unwrap(), "a\n    b");
        assert_eq!(read_text("\u{FEFF}zażółć".as_bytes(), false).unwrap(), "zażółć");
        assert_eq!(read_text(&[0xFF, 0xFE, b'h', 0, b'i', 0], false).unwrap(), "hi");
        assert!(read_text(b"MZ\x90\x00\x03", false).is_none());
        assert!(read_text(b"PK\x03\x04", false).is_none());
        // Cut in the middle of a letter: the letter goes, not the text.
        let ż = "ż".as_bytes();
        assert_eq!(read_text(&[b"ab", &ż[..1]].concat(), true).unwrap(), "ab");
        assert_eq!(read_text(b"", false).unwrap(), "");
    }

    #[test]
    fn pictures_keep_their_shape_and_are_not_blown_up() {
        let room = Rect::new(0.0, 40.0, 400.0, 200.0);
        let at = fit_in(room, 1000.0, 1000.0, 1.0);
        assert_eq!((at.x, at.y, at.w, at.h), (100.0, 40.0, 200.0, 200.0));
        let at = fit_in(room, 100.0, 50.0, 1.0);
        assert_eq!((at.x, at.y, at.w, at.h), (150.0, 115.0, 100.0, 50.0));
        let at = fit_in(room, 100.0, 50.0, 0.5);
        assert_eq!((at.w, at.h), (50.0, 25.0));
    }

    #[test]
    fn a_text_file_and_a_folder_are_read() {
        let _com = deskboxes_shell::com_mta();
        let dir = std::env::temp_dir().join(format!("dbx-peek-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.txt");
        std::fs::write(&file, "x".repeat(TEXT_BYTES + 10)).unwrap();
        let got = load(&file.display().to_string(), (800, 600), 0, false);
        assert!(matches!(&got, Loaded::Text { text, cut: true } if text.len() == TEXT_BYTES));
        let got = load(&dir.display().to_string(), (800, 600), 0, false);
        assert!(matches!(&got, Loaded::About { thumb: false, facts, .. } if facts[1].contains('1')));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

#[cfg(all(debug_assertions, feature = "settings-art"))]
impl App {
    /// The window for Settings' pictures (tools/art/native.rs): `f`'s file in a window its size, at
    /// the top left of the frame.
    pub fn art_peek(&self, dc: &r::Dc, f: &serde_json::Value) -> Result<(), Box<dyn std::error::Error>> {
        let text = |k: &str| f[k].as_str().unwrap_or("");
        let size = (f["w"].as_f64().ok_or("no width")? as f32, f["h"].as_f64().ok_or("no height")? as f32);
        self.set_font("");
        let view = if f["picture"].is_string() {
            View::Picture(self.gpu.load_image_scaled(text("picture"), 1.0)?.0)
        } else {
            let lay = self.peek_text(text("text"), size.0 - 2.0 * PAD).ok_or("no text")?;
            let tall = r::text_height(&lay);
            View::Text { text: text("text").into(), cut: false, lay: Some((lay, size.0 - 2.0 * PAD, tall)), scroll: Glide::at(0.0) }
        };
        let icon = self.items.get(&ItemKey(text("icon").into())).and_then(|i| self.bitmaps.get(&i.icon)).cloned();
        let buttons = self.peek_buttons_in(size.0, text("app"));
        let open = self.peek_open_text(text("app"));
        r::fill_rect(dc, r::rect(0.0, 0.0, size.0, size.1), if self.light { r::rgba(0xF3, 0xF3, 0xF3, 1.0) } else { r::rgba(0x20, 0x20, 0x20, 1.0) })?;
        self.peek_paint(dc, &Shown { size, icon, name: text("name"), open: &open, buttons: &buttons, view: &view, hot: None, pinned: false, down: None, maximized: false, front: true, bar: None }, &self.pane_look())?;
        Ok(())
    }
}
