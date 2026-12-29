//! Searching the clipboard's history in the widget itself: its header turns into a search field and the
//! list shows what has the words. (Quick paste's window is for its shortcut, over any app.)

use super::*;
use crate::search::{field_span, motion, typed_key, Field, FindField};
use crate::textedit::TextEdit;
use windows::Win32::UI::Input::KeyboardAndMouse::*;

/// How long the field takes to come out of its button, and back: as a box's.
const OUT_S: f32 = crate::pace::NORMAL;
/// The field's own parts (`Part::Tool`).
pub(in crate::widgets) const FIELD: u8 = 3;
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

/// Where the rows of a widget were and how much of them there was, when others were looked for: they glide and
/// fade from there, as the icons of a box do.
pub(super) type Rows = HashMap<u64, (Rect, f32)>;

impl App {
    /// The words looked for in widget `id`.
    pub(super) fn clip_words(&self, id: u32) -> Option<String> {
        self.wid.clip.find.as_ref().filter(|f| f.id == id).map(|f| f.ed.string().to_lowercase())
    }

    pub(super) fn clip_chosen(&self, id: u32) -> Option<u64> {
        let f = self.wid.clip.find.as_ref().filter(|f| f.id == id)?;
        f.chosen.or_else(|| self.clip_list(id).first().filter(|_| !f.ed.text.is_empty()).map(|r| r.id))
    }

    /// What of the search the widget shows, for its signature.
    pub(super) fn clip_find_sig(&self, id: u32) -> String {
        self.wid.clip.find.as_ref().filter(|f| f.id == id).map_or(String::new(), |f| format!("{}|{}|{:?}|{}|{}|{:?}", f.ed.string(), f.ed.caret, f.ed.sel(), f.typing, f.caret, f.chosen))
    }

    /// The field is out in widget `id`, or on its way there.
    pub(in crate::widgets) fn clip_finding(&self, id: u32) -> bool {
        self.wid.clip.find.as_ref().is_some_and(|f| f.id == id)
    }

    /// The field has the keyboard.
    pub(crate) fn clip_typing(&self) -> bool {
        self.wid.clip.find.as_ref().is_some_and(|f| f.typing)
    }

    /// How far the field is out (0..1).
    pub(super) fn clip_find_out(&self, id: u32) -> f32 {
        if self.clip_finding(id) { crate::app::ease_out(self.anim_t(id, "find")) } else { 1.0 - crate::app::ease_out(self.anim_t(id, "found")) }
    }

    /// Where the field is, as a box's in its title: in place of the buttons, beside the widget's name. Without
    /// room for both, over that too (true).
    pub(super) fn find_field(&self, rc: Rect) -> (Rect, bool) {
        let name = win::TEXT + self.win_width(self.widget_label(clip_name(rc)), Type::Caption).ceil() + 12.0;
        let (w, whole) = field_span(win::TILE, name, rc.w - win::TILE);
        let x = ((rc.w - win::TILE - w) * self.scale).round() / self.scale;
        (Rect::new(x, (HEADER - 28.0) / 2.0, rc.w - win::TILE - x, 28.0), whole)
    }

    pub(super) fn find_close(&self, rc: Rect) -> Rect {
        let f = self.find_field(rc).0;
        Rect::new(f.right() - 26.0, f.y + 2.0, 24.0, 24.0)
    }

    pub(super) fn clip_find_open(&mut self, id: u32) {
        if !self.clip_finding(id) {
            self.clip_find_close();
            self.wid.clip.find = Some(Find { id, ..Default::default() });
            self.anim_start(id, "find", OUT_S);
            self.widget_scroll_jump(id, 0.0);
        }
        if let Some(f) = self.wid.clip.find.as_mut() {
            f.typing = true;
        }
        // (One search at a time: what is typed goes to this one.)
        self.close_search();
        unsafe {
            let _ = SetForegroundWindow(GetAncestor(self.hwnd, GA_ROOT));
            let _ = SetFocus(Some(self.hwnd));
        }
        self.clip_find_caret();
    }

    pub(crate) fn clip_find_close(&mut self) {
        let Some(id) = self.wid.clip.find.as_ref().map(|f| f.id) else { return };
        self.clip_rows_change(id, |app| {
            app.wid.clip.find = None;
            app.widget_scroll_jump(id, 0.0);
        });
        self.anim_start(id, "found", OUT_S);
        self.widget_redraw();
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

    pub(crate) fn clip_find_caret(&mut self) {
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

    /// What is typed changes by `f`: other words are looked for, from the first row that has them.
    fn clip_find_edit<T>(&mut self, f: impl FnOnce(&mut TextEdit) -> T) -> Option<T> {
        let find = self.wid.clip.find.as_mut()?;
        let (id, before) = (find.id, find.ed.string());
        // (Changed after the rows are known as they are now.)
        let mut ed = find.ed.clone();
        let res = f(&mut ed);
        if ed.string() == before {
            find.ed = ed;
            return Some(res);
        }
        self.clip_rows_change(id, |app| {
            if let Some(find) = app.wid.clip.find.as_mut() {
                (find.ed, find.chosen) = (ed, None);
            }
            app.widget_scroll_jump(id, 0.0);
        });
        Some(res)
    }

    /// Widget `id` shows other rows after `f`: those it has now go from where they are.
    pub(super) fn clip_rows_change(&mut self, id: u32, f: impl FnOnce(&mut App)) {
        let from = crate::pages::windows_animates().then(|| self.clip_rows_now(id));
        f(self);
        if let Some(from) = from {
            self.clip_rows_from(id, from);
        }
        self.widget_redraw();
    }

    /// The rows of widget `id` go from where they were to where they are.
    pub(in crate::widgets) fn clip_rows_from(&mut self, id: u32, from: Rows) {
        self.wid.clip.was.insert(id, from);
        self.anim_start(id, "rows", motion::CHANGE_S);
    }

    /// The rows widget `id` draws now, wherever they are on their way.
    pub(in crate::widgets) fn clip_rows_now(&self, id: u32) -> Rows {
        let Some(w) = self.widget_by_id(id).filter(|_| !self.clip_hidden()) else { return Rows::new() };
        let (iw, ih) = super::super::inner_dims(w);
        let rc = Rect::new(0.0, 0.0, iw, ih);
        let (room, max) = self.clip_room(id, rc);
        let view = list_view(rc, room);
        let list = self.clip_list(id);
        self.clip_rows_at(id, &list, rc, self.scrolled(id, max), room)
            .into_iter()
            .filter(|(_, at, a)| *a > 0.0 && in_view(*at, view).is_some())
            .map(|(r, at, a)| (r.id, (at, a)))
            .collect()
    }

    /// The rows to draw, those on their way out first: where each is now and how much of it there is.
    pub(super) fn clip_rows_at<'a>(&'a self, id: u32, list: &[&'a Row], rc: Rect, off: f32, room: f32) -> Vec<(&'a Row, Rect, f32)> {
        let heights = self.clip_heights(list, rc);
        let there = placed(&heights, off, rc, room);
        let t = self.anim_t(id, "rows");
        let Some(from) = self.wid.clip.was.get(&id).filter(|_| t < 1.0) else {
            return there.into_iter().map(|(i, at)| (list[i], at, 1.0)).collect();
        };
        let t = motion::shown(t);
        let going = self.wid.clip.snapshot.rows.iter().filter(|r| list.iter().all(|l| l.id != r.id));
        let mut out: Vec<_> = going.filter_map(|r| from.get(&r.id).map(|(at, a)| (r, *at, a * (1.0 - t)))).collect();
        let mut y = list_y(rc) - off;
        for (i, (r, h)) in list.iter().zip(&heights).enumerate() {
            let to = there.iter().find(|p| p.0 == i).map(|p| p.1);
            match (from.get(&r.id), to) {
                (Some((at, a)), _) => {
                    let to = to.unwrap_or(Rect::new(at.x, y, at.w, h - GAP));
                    let now = crate::app::lerp_rect(*at, to, t);
                    // (On a whole pixel, as its text is: they go as one.)
                    out.push((*r, Rect { y: self.whole(now.y), ..now }, motion::mix(*a, 1.0, t)));
                }
                (None, Some(to)) => out.push((*r, to, t)),
                (None, None) => {}
            }
            y += h;
        }
        out
    }

    pub(crate) fn clip_find_ed(&mut self, id: u32) -> Option<&mut TextEdit> {
        self.wid.clip.find.as_mut().filter(|f| f.id == id).map(|f| &mut f.ed)
    }

    /// What is typed as it is drawn, for the pointer: laid out, and the x it starts at on the desktop.
    pub(crate) fn clip_find_text(&self, id: u32) -> Option<((r::TextLayout, f32), &TextEdit)> {
        let (w, find) = (self.widget_by_id(id)?, self.wid.clip.find.as_ref().filter(|f| f.id == id)?);
        let at = super::super::inner(w, self.widget_rect(w));
        let rc = Rect::new(0.0, 0.0, at.w, at.h);
        let (l, x) = self.find_text(&self.clip_find_field(w, rc, self.find_field(rc).0))?;
        Some(((l, at.x + x), &find.ed))
    }

    /// A press on the field: it has the keyboard, the caret goes there.
    pub(crate) fn clip_find_press(&mut self, id: u32, p: Pt, dbl: bool) {
        self.clip_find_open(id);
        self.field_press(Field::Clip(id), p, dbl);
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
                    self.clip_find_close();
                }
                return;
            }
            VK_UP | VK_DOWN => return self.clip_choose(id, vk == VK_UP),
            VK_TAB => return self.clip_choose(id, shift),
            _ => {}
        }
        if self.clip_find_edit(|ed| typed_key(ed, vk, ctrl, shift, owner)) == Some(true) {
            self.clip_find_caret();
        }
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
            self.clip_find_edit(|ed| ed.insert(&s));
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
        let full = self.find_field(rc).0;
        let wide = full.h + (full.w - full.h) * out;
        let at = Rect::new(full.right() - wide, full.y, wide, full.h);
        if out < 1.0 {
            r::push_layer(dc, super::super::rf(at.inflate(1.0)), out)?;
        }
        let res = self.paint_find_field(dc, &self.clip_find_field(w, rc, at), look.light);
        if out < 1.0 {
            r::pop_layer(dc);
        }
        res
    }

    /// The field as it is now, at `at`.
    fn clip_find_field(&self, w: &Widget, rc: Rect, at: Rect) -> FindField<'_> {
        let find = self.wid.clip.find.as_ref().filter(|f| f.id == w.id);
        let count = find.filter(|f| !f.ed.text.is_empty()).map(|_| {
            let (list, chosen) = (self.clip_list(w.id), self.clip_chosen(w.id));
            self.found_text(list.iter().position(|r| Some(r.id) == chosen).unwrap_or(0), list.len())
        });
        FindField {
            at,
            close: self.find_close(rc),
            rad: if crate::widgets::is_glass(w) { at.h / 2.0 } else { 4.0 },
            glass: crate::widgets::is_glass(w),
            ed: find.map(|f| &f.ed),
            typing: find.is_none_or(|f| f.typing),
            caret: find.is_some_and(|f| f.typing && f.caret),
            hint: self.widget_label("wClipFindShort"),
            count,
            hot: self.widget_hot(w.id, Part::Tool(CLOSE)),
        }
    }
}
