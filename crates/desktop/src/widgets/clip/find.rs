//! Searching the clipboard's history in the widget itself: its header turns into a search field and the
//! list shows what has the words. (Quick paste's window is for its shortcut, over any app.)

use super::*;
use crate::search::{typed_key, FindField};
use crate::textedit::TextEdit;
use windows::Win32::UI::Input::KeyboardAndMouse::*;

/// How long the field takes to come out of its button, and back.
const OUT_S: f32 = 0.18;
/// The field's own parts (`Part::Tool`).
pub(super) const FIELD: u8 = 3;
pub(super) const CLOSE: u8 = 4;

#[derive(Default)]
pub(crate) struct Find {
    /// The widget being searched.
    id: u32,
    ed: TextEdit,
    /// Keys go to it.
    typing: bool,
    caret: bool,
    hi: Option<u16>,
    /// The row chosen with the arrow keys: Enter copies it, or the first one.
    chosen: Option<u64>,
}

impl App {
    /// The words looked for in widget `id`.
    pub(super) fn clip_words(&self, id: u32) -> Option<String> {
        self.wid.clip.find.as_ref().filter(|f| f.id == id).map(|f| f.ed.string().to_lowercase())
    }

    pub(super) fn clip_chosen(&self, id: u32) -> Option<u64> {
        self.wid.clip.find.as_ref().filter(|f| f.id == id).and_then(|f| f.chosen)
    }

    /// What of the search the widget shows, for its signature.
    pub(super) fn clip_find_sig(&self, id: u32) -> String {
        self.wid.clip.find.as_ref().filter(|f| f.id == id).map_or(String::new(), |f| format!("{}|{}|{:?}|{}|{}|{:?}", f.ed.string(), f.ed.caret, f.ed.sel(), f.typing, f.caret, f.chosen))
    }

    /// The field is out in widget `id`, or on its way there.
    pub(super) fn clip_finding(&self, id: u32) -> bool {
        self.wid.clip.find.as_ref().is_some_and(|f| f.id == id)
    }

    /// The field has the keyboard.
    pub(crate) fn clip_typing(&self) -> bool {
        self.wid.clip.find.as_ref().is_some_and(|f| f.typing)
    }

    /// How far the field is out (0..1).
    pub(super) fn clip_find_out(&self, id: u32) -> f32 {
        if self.clip_finding(id) { win::fast_out(self.anim_t(id, "find")) } else { 1.0 - win::fast_out(self.anim_t(id, "found")) }
    }

    /// All of the header but the icon.
    pub(super) fn find_field(rc: Rect) -> Rect {
        let left = if is_small(rc) { 6.0 } else { win::TEXT - 4.0 };
        Rect::new(left, (HEADER - 28.0) / 2.0, rc.w - 6.0 - left, 28.0)
    }

    pub(super) fn find_close(rc: Rect) -> Rect {
        let f = Self::find_field(rc);
        Rect::new(f.right() - 26.0, f.y + 2.0, 24.0, 24.0)
    }

    pub(super) fn clip_find_open(&mut self, id: u32) {
        if !self.clip_finding(id) {
            if let Some(f) = self.wid.clip.find.take() {
                self.anim_start(f.id, "found", OUT_S);
            }
            self.wid.clip.find = Some(Find { id, ..Default::default() });
            self.anim_start(id, "find", OUT_S);
            self.widget_scroll_jump(id, 0.0);
        }
        if let Some(f) = self.wid.clip.find.as_mut() {
            f.typing = true;
        }
        self.blur_search();
        unsafe {
            let _ = SetForegroundWindow(GetAncestor(self.hwnd, GA_ROOT));
            let _ = SetFocus(Some(self.hwnd));
        }
        self.clip_find_caret();
    }

    pub(crate) fn clip_find_close(&mut self) {
        if let Some(f) = self.wid.clip.find.take() {
            self.anim_start(f.id, "found", OUT_S);
            self.widget_scroll_jump(f.id, 0.0);
            self.widget_redraw();
        }
    }

    /// The keyboard went elsewhere: what was typed stays, an empty field goes.
    pub(crate) fn clip_find_leave(&mut self) {
        let Some(f) = self.wid.clip.find.as_mut().filter(|f| f.typing) else { return };
        f.typing = false;
        if f.ed.text.is_empty() {
            self.clip_find_close();
        }
        self.widget_redraw();
    }

    fn clip_find_caret(&mut self) {
        if let Some(f) = self.wid.clip.find.as_mut() {
            f.caret = true;
        }
        unsafe {
            SetTimer(Some(self.msg_hwnd), crate::app::T_CARET, GetCaretBlinkTime().clamp(250, 1200), None);
        }
        self.widget_redraw();
    }

    /// The caret blinks. Whether it goes on.
    pub(crate) fn clip_find_tick(&mut self) -> bool {
        let Some(f) = self.wid.clip.find.as_mut().filter(|f| f.typing) else { return false };
        f.caret = !f.caret;
        self.widget_redraw();
        true
    }

    /// Other words are looked for: from the first row that has them.
    fn clip_found_anew(&mut self) {
        if let Some(f) = self.wid.clip.find.as_mut() {
            f.chosen = None;
            let id = f.id;
            self.widget_scroll_jump(id, 0.0);
        }
    }

    pub(crate) fn clip_find_key(&mut self, vk: VIRTUAL_KEY) {
        let (ctrl, shift) = (crate::app::ctrl_down(), crate::app::key_down(VK_SHIFT));
        let owner = self.hwnd.0 as isize;
        let Some(id) = self.wid.clip.find.as_ref().map(|f| f.id) else { return };
        match vk {
            VK_ESCAPE => return self.clip_find_close(),
            VK_RETURN => {
                let item = self.clip_chosen(id).or_else(|| self.clip_list(id).first().map(|r| r.id));
                if let Some(item) = item {
                    self.clip_click(id, Part::Clip(item, false));
                }
                return;
            }
            VK_UP | VK_DOWN => return self.clip_choose(id, vk == VK_UP),
            _ => {}
        }
        let Some(f) = self.wid.clip.find.as_mut() else { return };
        let before = f.ed.string();
        if !typed_key(&mut f.ed, vk, ctrl, shift, owner) {
            return;
        }
        if f.ed.string() != before {
            self.clip_found_anew();
        }
        self.clip_find_caret();
    }

    /// A typed character. (One outside Unicode's first plane comes in two halves.)
    pub(crate) fn clip_find_char(&mut self, c: u32) {
        let Some(f) = self.wid.clip.find.as_mut() else { return };
        let s = match c {
            0xD800..0xDC00 => {
                f.hi = Some(c as u16);
                return;
            }
            0xDC00..0xE000 => f.hi.take().map(|h| String::from_utf16_lossy(&[h, c as u16])),
            _ => char::from_u32(c).filter(|ch| !ch.is_control()).map(|ch| ch.to_string()),
        };
        if let Some(s) = s {
            f.ed.insert(&s);
            self.clip_found_anew();
            self.clip_find_caret();
        }
    }

    /// The row above or below the chosen one, brought into view.
    fn clip_choose(&mut self, id: u32, up: bool) {
        let ids: Vec<u64> = self.clip_list(id).iter().map(|r| r.id).collect();
        if ids.is_empty() {
            return;
        }
        let now = self.clip_chosen(id).and_then(|c| ids.iter().position(|i| *i == c));
        let to = match now {
            None => 0,
            Some(i) if up => i.checked_sub(1).unwrap_or(ids.len() - 1),
            Some(i) => (i + 1) % ids.len(),
        };
        if let Some(f) = self.wid.clip.find.as_mut() {
            f.chosen = Some(ids[to]);
        }
        let Some(w) = self.widget_by_id(id).cloned() else { return };
        let (iw, ih) = super::super::inner_dims(&w);
        let rc = Rect::new(0.0, 0.0, iw, ih);
        let heights = self.clip_heights(&self.clip_list(id), rc);
        let (room, max) = self.clip_room(id, rc);
        let (top, bottom) = (heights[..to].iter().sum::<f32>(), heights[..=to].iter().sum::<f32>() - GAP);
        let off = self.scrolled_to(id, max);
        let off = if top < off { top } else if bottom > off + room { bottom - room } else { off };
        self.scroll_widget(id, off.clamp(0.0, max));
        self.widget_redraw();
    }

    /// The pointer is on what is typed: not on its close button.
    pub(crate) fn clip_find_under(&self, p: Pt) -> bool {
        let Some(w) = self.wid.clip.find.as_ref().and_then(|f| self.widget_by_id(f.id)) else { return false };
        self.over_widget_layer(p) && self.widget_at(p) == Some(w.id) && self.part_at(w, self.widget_rect(w), p) == Some(Part::Tool(FIELD))
    }

    /// The field in the header, `out` of its button by so much.
    pub(super) fn paint_clip_find(&self, dc: &Dc, w: &Widget, rc: Rect, out: f32, look: &Look) -> r::R<()> {
        let full = Self::find_field(rc);
        let wide = full.h + (full.w - full.h) * out;
        let at = Rect::new(full.right() - wide, full.y, wide, full.h);
        let empty = TextEdit::default();
        let find = self.wid.clip.find.as_ref().filter(|f| f.id == w.id);
        if out < 1.0 {
            r::push_layer(dc, super::super::rf(at.inflate(1.0)), out)?;
        }
        let res = self.paint_find_field(dc, &FindField {
            at,
            close: Self::find_close(rc),
            rad: 4.0,
            ed: find.map_or(&empty, |f| &f.ed),
            typing: find.is_none_or(|f| f.typing),
            caret: find.is_some_and(|f| f.typing && f.caret),
            hint: self.widget_label(if is_small(rc) { "wClipFindShort" } else { "wClipFind" }),
            count: None,
            hot: self.widget_hot(w.id, Part::Tool(CLOSE)),
        }, look.light);
        if out < 1.0 {
            r::pop_layer(dc);
        }
        res
    }
}
