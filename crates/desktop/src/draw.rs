//! Scene drawing (docs/ARCHITECTURE.md §4). Everything is in DIPs; the surface transform scales.
//! A frame is drawn into a list, and only what differs from the list on screen is drawn on the
//! surface (`deskboxes_render::Surface::show`); when only widgets that move by themselves changed
//! (a clock's second, a raindrop) or icons pointed at, just their parts of the list are made again
//! (`App::widget_parts`).

use crate::beat::Gone;
use crate::widgets::gfx;
use crate::flex::Pressed;
use crate::app::{ease_out, header_of, radius_of, App, Behind, Drag, TAB_ANIM_S};
use crate::appearance::{glass_alpha, ink, mix, readable, tab_hover};
use deskboxes_core::pages;
use deskboxes_core::*;
use deskboxes_render::{self as r, rgba, Color, Dc, RectF};
use std::time::Instant;

#[cfg(all(debug_assertions, feature = "settings-art"))]
mod native {
    include!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../tools/art/native.rs"));
}

type LabelKey = (ItemKey, bool, i32);

/// A single label keeps its entire texture alive. Track recency per texture,
/// not per label. Both pages of a slide are prepared before we evict anything.
#[derive(Default)]
pub(crate) struct ShadowCache {
    entries: deskboxes_core::fast::FastMap<LabelKey, (r::Shadow, std::rc::Rc<Atlas>)>,
    pages: Vec<std::rc::Rc<Atlas>>,
    frame: u64,
    bytes: usize,
}

struct Atlas {
    used: std::cell::Cell<u64>,
    bytes: usize,
}

impl ShadowCache {
    // About 2,000 labels' per output. A larger visible set always wins.
    const BUDGET: usize = 8 << 20;

    pub fn clear(&mut self) { *self = Self::default(); }
    pub fn remove(&mut self, key: &LabelKey) { self.entries.remove(key); }
    pub fn forget(&mut self, keys: &std::collections::HashSet<ItemKey>) {
        self.entries.retain(|k, _| !keys.contains(&k.0));
    }

    pub fn get(&self, key: &LabelKey) -> Option<&r::Shadow> {
        let (shadow, page) = self.entries.get(key)?;
        page.used.set(self.frame);
        Some(shadow)
    }

    fn extend(&mut self, batch: impl Iterator<Item = (LabelKey, r::Shadow)>) {
        // shadowed_labels returns consecutive regions of each newly allocated atlas.
        let mut last = None;
        for (key, s) in batch {
            if last.as_ref() != Some(&s.bmp) {
                let sz = unsafe { s.bmp.GetPixelSize() };
                let bytes = sz.width as usize * sz.height as usize;
                self.bytes += bytes;
                self.pages.push(std::rc::Rc::new(Atlas { used: self.frame.into(), bytes }));
                last = Some(s.bmp.clone());
            }
            self.entries.insert(key, (s, self.pages.last().unwrap().clone()));
        }
    }

    fn trim(&mut self) {
        if self.bytes <= Self::BUDGET { return; }
        // Width changes and removals may already have released entire pages.
        self.pages.retain(|page| {
            if std::rc::Rc::strong_count(page) > 1 { return true; }
            self.bytes -= page.bytes;
            false
        });
        if self.bytes <= Self::BUDGET { return; }
        self.pages.sort_unstable_by_key(|page| page.used.get());
        let mut drop_count = 0;
        for page in &self.pages {
            if self.bytes <= Self::BUDGET || page.used.get() == self.frame { break; }
            self.bytes -= page.bytes;
            page.used.set(0);
            drop_count += 1;
        }
        if drop_count > 0 {
            self.pages.drain(..drop_count);
            self.entries.retain(|_, (_, page)| page.used.get() != 0);
        }
    }
}

/// The same rounded line replaces an icon name or a weather location.
pub(crate) fn private_bar(x: f32, mid: f32, chars: usize, max_w: f32) -> Rect {
    let w = (chars as f32 * 5.6).round().max(14.0).min(max_w.max(0.0));
    Rect::new(x.round(), (mid - 3.0).round(), w, 6.0)
}

pub(crate) fn paint_private_bar(dc: &Dc, rr: Rect, color: Color, opacity: f32) -> r::R<()> {
    r::fill_round(dc, rf(rr), rr.h / 2.0, Color { a: color.a * 0.80 * opacity, ..color })
}

/// How many bytes the first sign of a text takes: a letter with its accents, a whole emoji (a family is
/// several joined by U+200D, a flag two letters).
fn first_sign(s: &str) -> usize {
    let mut chars = s.char_indices();
    let Some((_, first)) = chars.next() else { return 0 };
    let flag = |c: char| ('\u{1F1E6}'..='\u{1F1FF}').contains(&c);
    let (mut joined, mut letters) = (false, usize::from(flag(first)));
    for (i, c) in chars {
        let more = matches!(c, '\u{300}'..='\u{36F}' | '\u{200D}' | '\u{FE00}'..='\u{FE0F}' | '\u{20E3}' | '\u{1F3FB}'..='\u{1F3FF}');
        if !more && !joined && !(flag(c) && letters == 1) {
            return i;
        }
        letters += usize::from(flag(c));
        joined = c == '\u{200D}';
    }
    s.len()
}

pub(crate) fn rf(x: Rect) -> RectF {
    RectF {
        left: x.x,
        top: x.y,
        right: x.right(),
        bottom: x.bottom(),
    }
}

/// `x` scaled by `s` around its center.
fn scaled_about_center(x: Rect, s: f32) -> Rect {
    if s == 1.0 {
        return x;
    }
    let (w, h) = (x.w * s, x.h * s);
    Rect::new(x.x + (x.w - w) / 2.0, x.y + (x.h - h) / 2.0, w, h)
}

use crate::app::{accent, accent_on};

#[derive(Clone, Copy)]
pub struct Theme {
    pub text: Color,
    /// Icons pointed at and selected (`highlight.rs`).
    pub mark: crate::highlight::Mark,
}

/// How an icon was drawn in the frame shown, to be drawn again by itself (`App::paint_item`).
struct ItemDrawn {
    key: ItemKey,
    cell: Rect,
    th: Theme,
    shadow: bool,
    on_wall: bool,
    opacity: f32,
    fx: crate::iconfx::IconFx,
    m: crate::views::Metrics,
    /// How far it was pointed at and selected, and there (it may be just coming in), and whether the label behind its
    /// name had its color.
    state: std::cell::Cell<ItemState>,
}

type ItemState = ((f32, f32), f32, bool);

/// The icons of the frame a screen shows, in the order drawn: each a part of its list.
#[derive(Default)]
pub struct ItemsDrawn {
    v: Vec<ItemDrawn>,
    /// That frame is being made.
    making: bool,
}

/// The parts of a list that are icons (and which of `ItemsDrawn`; widgets' are their ids).
const ITEM_PART: u64 = 1 << 48;
/// More icons than this changing at once: all of the frame is made again.
const MANY_ITEMS: usize = 48;

/// Under a box title or secondary item details, not the item's name.
const FAINT: f32 = 0.4;
const FAINT_GLASS: f32 = 0.2;

/// One desktop shadow mask and strength for every icon name. Keep the chosen text readable:
/// a dark name needs a light halo, not more dark ink on the edges of its letters. Only actual
/// visibility (including opted-in blending) and a separately selected name's highlight fade it.
struct NamePaint {
    text: Color,
    shadow: Color,
}

impl NamePaint {
    fn new(plain: Color, blended: Option<Color>, opacity: f32, selection: Option<(Color, f32)>) -> Self {
        let text = blended.unwrap_or(plain);
        // Use the resting letters, never the material or wallpaper; selection must not flip the halo mid-fade.
        let shade = if text.r + text.g + text.b > 1.5 { 0 } else { 255 };
        let (text, selected) = match selection {
            Some((letters, t)) if t > 0.0 => (Color { a: text.a + (1.0 - text.a) * t, ..mix(text, letters, t) }, t),
            _ => (text, 0.0),
        };
        let shadow = rgba(shade, shade, shade, opacity * blended.map_or(1.0, |c| c.a) * (1.0 - selected));
        Self { text: Color { a: text.a * opacity, ..text }, shadow }
    }

    /// Use the same colors whether the atlas entry is ready or is still missing.
    fn draw(&self, dc: &Dc, layout: &r::TextLayout, cached: Option<&r::Shadow>, at: Pt, scale: f32, cleartype: bool) -> r::R<()> {
        if let Some(b) = cached {
            r::draw_shadow_color(dc, b, at.x, at.y, scale, self.shadow)?;
            if cleartype {
                r::draw_text_cleartype(dc, layout, at.x, at.y, self.text)
            } else {
                r::draw_text(dc, layout, at.x, at.y, self.text)
            }
        } else {
            r::draw_text_with_shadow(dc, layout, at.x, at.y, self.text, self.shadow)
        }
    }
}

impl App {
    fn box_theme(&self, b: &BoxModel) -> Theme {
        self.theme_on(b, self.box_is_light(b))
    }

    /// The same where it is `light` now, as on the way from one tab to another.
    fn theme_on(&self, b: &BoxModel, light: bool) -> Theme {
        // (Selected, its outline, pointed at.)
        if light {
            let grays = [rgba(0, 0, 0, 0.09), rgba(0, 0, 0, 0.16), rgba(0, 0, 0, 0.05)];
            let text = if self.light_letters(b) { rgba(255, 255, 255, 1.0) } else { rgba(0, 0, 0, 0.9) };
            Theme { text, mark: self.mark_for(grays, Some(b)) }
        } else {
            let grays = [rgba(255, 255, 255, 0.16), rgba(255, 255, 255, 0.26), rgba(255, 255, 255, 0.08)];
            Theme { text: rgba(255, 255, 255, 1.0), mark: self.mark_for(grays, Some(b)) }
        }
    }

    fn box_tint(&self, b: &BoxModel) -> Color {
        App::box_color(b).map(|c| rgba(c.r, c.g, c.b, 1.0)).unwrap_or_else(|| {
            if self.light { rgba(0xF3, 0xF3, 0xF3, 1.0) } else { rgba(0x20, 0x20, 0x20, 1.0) }
        })
    }

    /// Which material a box is made of, if one.
    pub fn box_made(&self, b: &BoxModel) -> Option<r::Material> {
        crate::liquid::made_of(b.style.surface(), self.light, App::box_color(b).map(|c| (c.r, c.g, c.b)), b.style.clear).map(|m| m.for_box(b.rect.w.min(b.rect.h)))
    }

    /// The wallpaper shows through it so much that light lettering needs a shadow. On a surface it
    /// has none, as in Windows: there the shadow only made the letters look hard.
    fn box_is_clear(&self, b: &BoxModel) -> bool {
        self.box_made(b).is_none() && b.style.opacity < 0.6
    }

    /// The materials of the boxes on this screen's pages, of the search field and of the undo bar.
    pub fn box_materials(&self) -> impl Iterator<Item = r::Material> + '_ {
        let screen = deskboxes_core::screens::current(&self.layout);
        let boxes = deskboxes_core::pages::all_boxes(&self.layout)
            .filter(move |(page, _)| !self.multi_screen() || deskboxes_core::screens::screen_of(&self.layout, *page) == screen)
            .filter_map(|(_, b)| self.box_made(b));
        let search = std::iter::once_with(|| {
            (self.settings.search.field || self.settings.search.type_to_search).then(|| self.pill_look(self.light).made).flatten()
        }).flatten();
        // (Also while no bar is there: its copy has to be ready when one comes.)
        boxes.chain(search).chain(std::iter::once_with(|| self.undo_bar_made()))
    }

    /// Where a box's color is looked up: in the middle of its title.
    fn title_spot(b: &BoxModel) -> Pt {
        Pt { x: b.rect.x + b.rect.w * 0.5, y: b.rect.y + header_of(b) * 0.5 }
    }

    /// The tint and luminosity layers, also used to predict the surface under text. (Of a box made
    /// of a material: those it has as it blends into the wallpaper.)
    fn box_layers(&self, b: &BoxModel, blend: crate::iconfx::Blend) -> (Color, Color, f32) {
        let tint = self.box_tint(b);
        let op = b.style.opacity.clamp(0.0, 1.0);
        let light = tint.r * 0.2126 + tint.g * 0.7152 + tint.b * 0.0722 > 0.6;
        let under = |fade: f32| {
            if b.style.material == Material::Plain {
                0.0
            } else if b.style.title_color.is_some() {
                glass_alpha(op * fade) * fade
            } else {
                (0.10 + 0.2 * op * fade) * fade
            }
        };
        // Work from the top down to account for the opacity above each layer.
        let rest = crate::iconfx::original(blend.strength());
        let (tint_a, below) = blend.layer(op, op * rest);
        let (veil, below) = below.layer(0.0, 0.16 * blend.strength());
        let (tone, behind) = below.layer(under(1.0), under(rest));
        let alpha = veil + tone * (1.0 - veil);
        let k = if light { tone * (1.0 - veil) / alpha.max(f32::EPSILON) } else { 0.0 };
        (Color { r: k, g: k, b: k, a: alpha }, Color { a: tint_a, ..tint }, 1.0 - behind.color())
    }

    /// The box's surface for previews, without its wallpaper.
    pub fn box_look(&self, b: &BoxModel) -> Color {
        let (tone, tint, _) = self.box_layers(b, Default::default());
        let a = tint.a + tone.a * (1.0 - tint.a);
        Color { a, ..mix(tone, tint, tint.a / a.max(f32::EPSILON)) }
    }

    fn box_surface(&self, b: &BoxModel, tone: Color, tint: Color) -> Color {
        // The title band and active tab can shift the final fill across the
        // light/dark boundary even when the box itself is unambiguously dark.
        let wall = if tint.a == 1.0 || tone.a == 1.0 {
            tone
        } else {
            self.wall_color_at(Self::title_spot(b))
        };
        let glass = mix(mix(wall, tone, tone.a), tint, tint.a);
        match self.box_made(b) {
            Some(m) => mix(glass, self.material_color(m, Self::title_spot(b)), self.box_blend(b).color()),
            None => glass,
        }
    }

    /// Its icons blend into the wallpaper, with light letters under them: not on a box so bright that
    /// those could not be read.
    pub fn light_letters(&self, b: &BoxModel) -> bool {
        self.blends_labels(b) && {
            let (tone, tint, _) = self.box_layers(b, self.box_blend(b));
            crate::widgets::gfx::lum(self.box_surface(b, tone, tint)) < 0.6
        }
    }

    pub fn box_is_light(&self, b: &BoxModel) -> bool {
        let (tone, tint, _) = self.box_layers(b, self.box_blend(b));
        self.dark_on(b, self.box_surface(b, tone, tint))
    }

    /// Whether a box as bright as `surface` has dark letters.
    fn dark_on(&self, b: &BoxModel, surface: Color) -> bool {
        match self.box_made(b) {
            Some(m) if m.kind == r::Kind::Liquid && !self.glass_plain => crate::liquid::dark_letters(&m, surface),
            _ => ink(surface).r == 0.0,
        }
    }

    /// Explorer's desktop colors (white text with a shadow, translucent white selection).
    fn desktop_theme(&self) -> Theme {
        let grays = [0x40, 0x60, 0x20].map(|a| rgba(255, 255, 255, a as f32 / 255.0));
        Theme { text: rgba(255, 255, 255, 1.0), mark: self.mark_for(grays, None) }
    }

    /// Gray hover and selection marks are independent (e.g. Lift has a gray hover
    /// and an accent selection). Keep their strengths and any chosen colors.
    fn wall_mark(&self, theme: &Theme, hit: Rect) -> Theme {
        let wall = self.wall_color_at(Pt { x: hit.x + hit.w * 0.5, y: hit.y + hit.h * 0.5 });
        let c = ink(wall);
        let mut mark = theme.mark;
        if mark.gray {
            mark.sel = Color { a: mark.sel.a, ..c };
            mark.sel_line = Color { a: mark.sel_line.a, ..c };
        }
        if self.settings.select.hover_pick().is_empty() {
            mark.hover = Color { a: mark.hover.a, ..c };
            mark.hover_line = Color { a: mark.hover_line.a, ..c };
        }
        Theme { text: theme.text, mark }
    }

    /// Prepare label layouts (needs `&mut`) for everything that will be drawn.
    pub fn prepare(&mut self) {
        self.label_bmps.frame += 1;
        self.scrolls_settle();
        self.side_before_frame();
        self.update_glides();
        if self.tab_anim.map(|(_, t0)| t0.gone() >= self.tab_anim_len()).unwrap_or(false) {
            self.tab_anim = None;
            self.tab_departing.clear();
        }
        let cells = self.cells_in_view();
        self.upload_in_view(&cells);
        // A rolled-up box's first screenful made ready before it rolls down (its pictures made
        // next after those in view, its icons on the GPU at its size, its covers read): asked
        // again only when the items or the boxes change.
        let want = (self.items_gen, self.layout_gen, self.pictures_pending);
        let ahead = if want != self.ahead_for || !self.uploads.is_empty() { self.cells_rolled_up() } else { vec![] };
        if want != self.ahead_for {
            self.ahead_for = want;
            self.request_sized_icons(&ahead);
        }
        self.upload_in_view(&ahead);
        if self.pictures_pending {
            let mut both = cells.clone();
            both.extend(ahead.iter().cloned());
            self.pictures_first(&both);
        }
        self.prep_labels(&cells);
        self.make_shadows();
        self.request_sized_icons(&cells);
        if self.prep_gen != self.items_gen || !self.uploads.is_empty() {
            unsafe {
                let _ = windows::Win32::UI::WindowsAndMessaging::SetTimer(Some(self.msg_hwnd), crate::app::T_PREP, 60, None);
            }
        }
    }

    /// Snapshot icons of these cells still waiting to be uploaded (`uploads`): uploaded now.
    fn upload_in_view(&mut self, cells: &[(ItemKey, Rect, Option<u32>)]) {
        if self.uploads.is_empty() {
            return;
        }
        let ids: Vec<u32> = cells.iter().filter_map(|(k, ..)| self.items.get(k)).map(|i| i.icon).filter(|id| self.uploads.contains(id)).collect();
        for id in ids {
            self.upload_icon(id);
        }
    }

    /// While pictures are being made after a scan: the ones in view on the screen in use first
    /// (asked again when what is in view changes).
    fn pictures_first(&mut self, cells: &[(ItemKey, Rect, Option<u32>)]) {
        if !self.pictures_pending || self.paint_inactive {
            return;
        }
        use std::hash::{Hash, Hasher};
        let mut h = deskboxes_core::fast::Fast::default();
        for (k, ..) in cells {
            k.hash(&mut h);
        }
        let sig = h.finish();
        if sig == self.pictures_asked {
            return;
        }
        self.pictures_asked = sig;
        let paths: Vec<String> = cells.iter().filter_map(|(k, ..)| self.items.get(k)).map(|i| i.parsing_name.clone()).take(2000).collect();
        let _ = self.worker.send(crate::worker::Req::PicturesFirst(paths));
    }

    /// One waiting snapshot icon onto the GPU.
    fn upload_icon(&mut self, id: u32) {
        let (images, gpu) = (&self.icon_imgs, &self.gpu);
        let Some((result, arm)) = self.upload_retries.attempt(&mut self.uploads, id, ||
            images.get(&id).map(|img| gpu.bitmap(img)).transpose()) else { return };
        match result {
            Ok(Some(bitmap)) => { self.bitmaps.insert(id, bitmap); }
            Ok(None) => {}
            Err(e) => {
                log::warn!("icon upload: {e}");
                if arm { self.draw_later(); }
            }
        }
    }

    /// A label's layout and its shadow bitmap, made once.
    fn prep_label(&mut self, k: &ItemKey, cell: Rect, in_box: Option<u32>) {
        self.prep_label_with(k, cell, in_box, true);
    }

    /// `prep_label`; `shadows` false: the layouts only (offscreen labels past the picture budget).
    fn prep_label_with(&mut self, k: &ItemKey, cell: Rect, in_box: Option<u32>, shadows: bool) {
        let m = self.metrics_of(in_box);
        self.prep_label_as(k, cell, &m, shadows);
    }

    /// The labels of `cells` (each box's icons are next to each other).
    fn prep_labels(&mut self, cells: &[(ItemKey, Rect, Option<u32>)]) {
        let t = Instant::now();
        for run in cells.chunk_by(|a, b| a.2 == b.2) {
            let m = self.metrics_of(run[0].2);
            for (k, cell, _) in run {
                self.prep_label_as(k, *cell, &m, true);
            }
        }
        PREP_MS.with(|c| {
            let (a, b) = c.get();
            c.set((a + t.elapsed().as_secs_f64() * 1000.0, b));
        });
    }

    fn prep_label_as(&mut self, k: &ItemKey, cell: Rect, m: &crate::views::Metrics, shadows: bool) {
        let (w, full, row) = self.label_spec(k, cell, m);
        if !full {
            // (Nearly always: it is there, with its shadow.)
            let key = App::lkey(k, w, false, row);
            if self.labels.contains_key(&key) && (!shadows || self.label_bmps.get(&key).is_some()) {
                return;
            }
        }
        let _ = self.label_for(k, w, full, row);
        if !row.row && full {
            let _ = self.label_layout(k, w, false, row);
        }
        if !shadows {
            return;
        }
        // The shadow pictures are made together (`make_shadows`, before the frame is drawn).
        for f in [full, false].into_iter().take(if full { 2 } else { 1 }) {
            let key = App::lkey(k, w, f, row);
            if self.label_bmps.get(&key).is_none() && !self.shadow_queued.contains(&key) {
                if let Some(l) = self.labels.get(&key) {
                    self.shadow_queue.push((key.clone(), l.l.clone(), w, l.h));
                    self.shadow_queued.insert(key);
                }
            }
        }
    }

    /// The shadow pictures of the labels queued by `prep_label_with`, made in one go.
    pub(crate) fn make_shadows(&mut self) {
        if self.shadow_queue.is_empty() {
            return;
        }
        let t = Instant::now();
        let q = std::mem::take(&mut self.shadow_queue);
        self.shadow_queued.clear();
        let items: Vec<(r::TextLayout, f32, f32)> = q.iter().map(|(_, l, w, h)| (l.clone(), *w, *h)).collect();
        match self.gpu.shadowed_labels(&items, self.scale) {
            Ok(v) => {
                self.label_bmps.extend(q.into_iter().map(|(key, ..)| key).zip(v));
            }
            // (Drawn with a live shadow meanwhile: `draw_text_shadowed`.)
            Err(e) => log::warn!("label shadows: {e}"),
        }
        PREP_MS.with(|c| {
            let (a, b) = c.get();
            c.set((a, b + t.elapsed().as_secs_f64() * 1000.0));
        });
    }

    /// While idle: labels of icons out of view (scrolled away in a box), a few ms at a time, so
    /// scrolling later finds them ready.
    ///
    /// The labels still missing are listed once per change of the icons (rows nearest the view
    /// first) and worked through from where the last slice stopped; the time is checked on every
    /// entry, also one found made meanwhile. Shadow pictures stop at a budget: past it, offscreen
    /// labels get their layout only (the picture is made when they come into view).
    pub fn prep_more(&mut self) {
        /// Shadow pictures made ahead, while idle, until this many exist (those in view count;
        /// the rows nearest each box's view come first). Each costs GPU memory that counts as
        /// the process's own (pages plus the driver's pooled intermediates, about 25-50 KB a
        /// label): at 3000, a 2,000-icon desktop with most icons scrolled away in boxes held
        /// 206 MB, at 400 153 MB, with the same scroll frame times (pictures coming into view
        /// are made before the frame that shows them, `prepare`). 2026-11-26.
        const SHADOW_BUDGET: usize = 400;
        let t = Instant::now();
        // Snapshot icons not in view yet first (search results, other pages, a scroll show them).
        let uploading = !self.uploads.is_empty();
        while let Some(&id) = self.uploads.first() {
            if t.elapsed().as_secs_f32() > 0.004 {
                // (Drawn again with them: the search's results, a folder box's view.)
                self.invalidate();
                unsafe {
                    let _ = windows::Win32::UI::WindowsAndMessaging::SetTimer(Some(self.msg_hwnd), crate::app::T_PREP, 30, None);
                }
                return;
            }
            self.upload_icon(id);
        }
        if uploading {
            self.invalidate();
        }
        let gen = self.items_gen;
        if self.prep_queue_gen != gen {
            self.prep_queue = self.prep_list();
            self.prep_queue_gen = gen;
            self.prep_pos = 0;
        }
        while self.prep_pos < self.prep_queue.len() {
            // Shadows in batches (a batch costs a little more than one, far less than its
            // labels one by one).
            if self.shadow_queue.len() >= 48 {
                self.make_shadows();
            }
            if t.elapsed().as_secs_f32() > 0.004 {
                self.make_shadows();
                unsafe {
                    let _ = windows::Win32::UI::WindowsAndMessaging::SetTimer(Some(self.msg_hwnd), crate::app::T_PREP, 30, None);
                }
                return;
            }
            let (k, cell, in_box) = self.prep_queue[self.prep_pos].clone();
            self.prep_pos += 1;
            let m = self.metrics_of(in_box);
            let (w, _, row) = self.label_spec(&k, cell, &m);
            if self.labels.contains_key(&App::lkey(&k, w, false, row)) || !self.items.contains_key(&k) {
                continue;
            }
            let shadows = self.label_bmps.entries.len() < SHADOW_BUDGET && self.label_bmps.bytes < ShadowCache::BUDGET;
            self.prep_label_with(&k, cell, in_box, shadows);
        }
        self.make_shadows();
        self.prep_queue = vec![];
        self.prep_gen = gen;
        self.gpu.trim();
    }

    /// The labels `prep_more` is to make: every icon shown or scrolled away in an open box whose
    /// label is not made yet, the rows nearest each box's view first.
    fn prep_list(&self) -> Vec<(ItemKey, Rect, Option<u32>)> {
        let mut v: Vec<(f32, (ItemKey, Rect, Option<u32>))> = vec![];
        for (k, cell, in_box) in self.visible_cells() {
            let m = self.metrics_of(in_box);
            let (w, _, row) = self.label_spec(&k, cell, &m);
            if self.labels.contains_key(&App::lkey(&k, w, false, row)) {
                continue;
            }
            let away = in_box
                .and_then(|id| self.box_by_id(id))
                .map(|b| {
                    let c = Self::content_rect(b);
                    (c.y - cell.bottom()).max(cell.y - c.bottom()).max(0.0)
                })
                .unwrap_or(0.0);
            v.push((away, (k, cell, in_box)));
        }
        // (A stable sort: equals keep their reading order.)
        v.sort_by(|a, b| a.0.total_cmp(&b.0));
        v.into_iter().map(|(_, e)| e).collect()
    }

    /// A frame drawing everything on the screen in use, now.
    pub fn draw(&mut self) {
        crate::anim::want_full();
        self.draw_requested();
    }

    /// A frame: every screen's (each other screen first, the one in use last).
    pub fn draw_requested(&mut self) {
        let t = Instant::now();
        self.step_privacy(t);
        self.step_search_change();
        self.step_blend(t);
        self.lens_step();
        self.flex_step();
        self.update_highlights(t);
        self.widgets_before_frame();
        self.undo_bar_step();
        let cover_tick = self.views.covers.fx.get_mut().tick();
        let full = crate::anim::take_full();
        let damage = std::mem::take(&mut self.wid.damage);
        // The other screens only when something that shows there changed, or while they animate
        // (a frame for hover or a drag on this screen does not draw them all again).
        let others = if self.others_dirty || self.others_anim || !damage.is_empty() {
            let dirty = std::mem::take(&mut self.others_dirty);
            let a = self.draw_other_screens(dirty, &damage);
            self.others_anim = a;
            a
        } else {
            self.others_other = false;
            false
        };
        let mine = self.draw_screen_only(full, &damage);
        if full {
            self.rename_follow();
        }
        self.views.covers.fx.get_mut().trim_covers(cover_tick);
        self.release_faded_photos(t);
        let widgets_only = !self.moved.other && !self.moved.marks && !self.undo_bar_sliding() && !self.others_other && matches!(self.drag, Drag::None) && !self.widget_held();
        // (At the pace of the screen it is on: of several, the fastest.)
        let on = mine.then(|| crate::anim::monitor_of(self.hwnd)).into_iter().chain(self.others_on.iter().copied().filter(|_| others));
        crate::anim::run(mine || others, crate::anim::fastest(on).unwrap_or(0));
        self.note_long_animation((mine || others) && !(widgets_only && (self.widgets_live() || self.lyrics_sing())), mine);
        // (Widgets moving by themselves are not in its tree. Nor is it made for every frame of what
        // glides or is dragged: when that is where it goes.)
        self.uia_due |= full || self.moved.other;
        if self.uia_due && !self.moved.other && matches!(self.drag, Drag::None) {
            self.uia_due = false;
            crate::uia::update(self);
        }
        self.note_frame(t);
        if self.args.stats_out.is_some() && self.frame_times.len() < 100_000 {
            self.frame_times.push(t.elapsed().as_secs_f32() * 1000.0);
            if let Some((at, _)) = self.input_at.take() {
                self.input_times.push(at.elapsed().as_secs_f32() * 1000.0);
            }
        } else {
            self.input_at = None;
        }
    }

    /// (Tests: `DBX_FRAME_TIMES` = a file: when each frame began, how long it took, both in ms, and what
    /// moved in it. tools/checks/rate.py reads it.)
    fn note_frame(&self, began: Instant) {
        #[cfg(debug_assertions)]
        self.note_time(began, &self.widgets_moving_names());
        #[cfg(not(debug_assertions))]
        let _ = began;
    }

    /// (The same for `what`.)
    pub(crate) fn note_time(&self, began: Instant, what: &str) {
        #[cfg(debug_assertions)]
        {
            use std::io::Write;
            static OUT: std::sync::OnceLock<Option<(std::fs::File, Instant)>> = std::sync::OnceLock::new();
            let out = OUT.get_or_init(|| std::env::var_os("DBX_FRAME_TIMES").and_then(|p| std::fs::File::create(p).ok()).map(|f| (f, began)));
            if let Some((mut f, start)) = out.as_ref().map(|(f, s)| (f, *s)) {
                let _ = writeln!(f, "{:.3} {:.3} {}", began.duration_since(start).as_secs_f64() * 1000.0, began.elapsed().as_secs_f64() * 1000.0, what);
            }
        }
        #[cfg(not(debug_assertions))]
        let _ = (began, what);
    }

    /// Frames at the refresh rate for half a minute on end are a stuck animation (a screen's held
    /// edge did that, 2026-11-24): say once which one, for a report.
    fn note_long_animation(&self, on: bool, mine: bool) {
        thread_local! {
            static SINCE: std::cell::Cell<Option<(Instant, bool)>> = const { std::cell::Cell::new(None) };
            static LAST: std::cell::Cell<Option<Instant>> = const { std::cell::Cell::new(None) };
        }
        // (No frames for a while, the display off: not on end.)
        if LAST.with(|l| l.replace(Some(Instant::now()))).is_some_and(|t| t.elapsed().as_secs() >= 2) {
            SINCE.with(|s| s.set(None));
        }
        SINCE.with(|s| match (on, s.get()) {
            (false, _) => s.set(None),
            (true, None) => s.set(Some((Instant::now(), false))),
            (true, Some((t0, false))) if t0.elapsed().as_secs() >= 30 => {
                let what = if mine { self.anim_why() } else { "another screen".into() };
                log::warn!("animating for 30 s on end: {what} (screen in use {})", self.cur);
                s.set(Some((t0, true)));
            }
            _ => {}
        });
    }

    /// The widgets and icons this frame has to make again, when only they changed by themselves since
    /// the last one: widgets in `damage` and those moving (then or now), icons whose mark changed. None: something else changed, all of
    /// the frame is made.
    fn widget_parts(&self, damage: &std::collections::BTreeSet<u32>, now: &crate::app::Motion) -> Option<Vec<u64>> {
        if self.surf.is_none() || !self.frame_ok || self.diag || self.is_above() || self.page_frame().is_some() {
            return None;
        }
        if now.other || self.moved.other {
            return None;
        }
        Some(
            self.drawn_widgets()
                .filter(|w| damage.contains(&w.id) || now.widgets.contains(&w.id) || self.moved.widgets.contains(&w.id))
                .map(|w| w.id as u64)
                .chain((now.undo_bar || self.moved.undo_bar).then_some(crate::undobar::PART))
                .chain(self.item_parts_changed()?)
                .collect(),
        )
    }

    /// The frame of the screen in use, all of it made again or (`full` false) what moved on it by
    /// itself; true while something on it is animating.
    pub fn draw_screen_only(&mut self, full: bool, damage: &std::collections::BTreeSet<u32>) -> bool {
        let t = Instant::now();
        // (The graphics device is gone: nothing can be drawn until there is another.)
        if self.device.lost.is_some() {
            self.frame_ok = false;
            return false;
        }
        self.step_roll_anim();
        self.vanish_animating();
        let begun = self.motion();
        let parts = if full { None } else { self.widget_parts(damage, &begun) };
        if parts.as_ref().is_some_and(|p| p.is_empty()) {
            self.moved = self.motion();
            return self.moved.any();
        }
        let Some(mut surf) = self.surf.take() else {
            self.frame_ok = false;
            return false;
        };
        if self.args.check_frames && surf.checked().is_none() {
            if let Err(e) = surf.check(&self.gpu) {
                log::error!("CHECK: {e}");
            }
        }
        self.front_follow(&mut surf);
        let (mut t_prep, mut t_beside) = (0.0, 0.0);
        *self.paint_memo.borrow_mut() = Some(std::collections::HashMap::new());
        let mut res = match &parts {
            Some(p) => surf.redo(&self.gpu, self.scale, p, |dc, id| match id {
                crate::undobar::PART => self.paint_undo_bar_now(dc),
                id if id & ITEM_PART != 0 => self.paint_item_part(dc, (id ^ ITEM_PART) as usize),
                id => self.paint_widget_part(dc, id as u32),
            }),
            None => Ok(None),
        };
        if let Ok(None) = res {
            self.stats.whole_lists += 1;
            self.liquid.next_frame();
            *self.paint_memo.borrow_mut() = None;
            self.prepare();
            t_prep = t.elapsed().as_secs_f64() * 1000.0;
            self.pages_before_frame();
            self.prepare_beside();
            self.label_bmps.trim();
            t_beside = t.elapsed().as_secs_f64() * 1000.0;
            *self.paint_memo.borrow_mut() = Some(std::collections::HashMap::new());
            let (rdc, (w, h)) = (self.gpu.rdc.clone(), self.size_dip);
            {
                let d = self.items_drawn.get_mut();
                d.v.clear();
                d.making = true;
            }
            let list = r::List::new(&rdc, w, h, |dc| self.paint_frame(dc));
            self.items_drawn.get_mut().making = false;
            res = list.and_then(|l| surf.show(&self.gpu, self.scale, l)).map(Some);
        } else if self.args.check_frames && !self.widgets_live() && begun.widgets.is_empty() && self.widgets_moving().is_empty() && !begun.undo_bar && self.appearing.is_empty() {
            // (Tests: what was made again alone, against all of the frame made again. Not what goes
            // with the clock: it has gone on meanwhile.)
            let (rdc, (w, h)) = (self.gpu.rdc.clone(), self.size_dip);
            if let Ok(l) = r::List::new(&rdc, w, h, |dc| self.paint_frame(dc)) {
                surf.check_list(&l);
            }
        }
        let t_paint = t.elapsed().as_secs_f64() * 1000.0;
        *self.paint_memo.borrow_mut() = None;
        match surf.glass(&self.gpu, self.glass_can()) {
            Err(e) => {
                log::warn!("live glass: {e}; a copy of the wallpaper is used");
                if !self.live.no_glass {
                    self.live.no_glass = true;
                    self.others_dirty = true;
                    crate::anim::request_frame();
                }
            }
            Ok(()) if surf.has_glass() && !self.glass_up && !self.glass_asked => {
                // Told when the compositor shows it (see `glass_up`).
                let to = self.msg_hwnd.0 as isize;
                let told = r::after_commit(move || unsafe {
                    use windows::Win32::{Foundation::*, UI::WindowsAndMessaging::PostMessageW};
                    let _ = PostMessageW(Some(HWND(to as _)), crate::events::WM_APP_GLASS, WPARAM(0), LPARAM(0));
                });
                match told {
                    Ok(()) => {
                        self.glass_asked = true;
                        // (Not told at all, as once at sign-in: the still copy under it would stay
                        // for good, a patch that does not move. Looked at again in a while.)
                        unsafe {
                            windows::Win32::UI::WindowsAndMessaging::SetTimer(Some(self.msg_hwnd), crate::app::T_GLASS, 1500, None);
                        }
                    }
                    Err(e) => {
                        log::warn!("live glass: not told when it shows ({e})");
                        self.glass_up = true;
                    }
                }
            }
            Ok(()) => {}
        }
        if let Some((n, wrong, worst)) = surf.checked() {
            let c = &mut self.stats.checked;
            *c = (n, wrong, worst);
        }
        self.surf = Some(surf);
        // (What is shown is what there is to show: nothing to hand over.)
        let nothing = matches!(res, Ok(Some(r::Drawn::Nothing)));
        self.stats.still_draws += nothing as usize;
        self.stats.part_draws += matches!(res, Ok(Some(r::Drawn::Parts(_)))) as usize;
        self.frame_ok = match res.and_then(|_| commit_frame(self.frame_ok, nothing, || self.gpu.commit())) {
            Ok(()) => true,
            Err(e) => {
                self.draw_failed(&e);
                false
            }
        };
        self.front_shown();
        #[cfg(debug_assertions)]
        self.record_frame();
        let first_frame = self.stats.draw_ms_last == 0.0;
        self.stats.draw_ms_last = t.elapsed().as_secs_f64() * 1000.0;
        if first_frame {
            let (lay, sh) = PREP_MS.with(|c| c.get());
            log::info!(
                "PHASE first_frame prepare={t_prep:.0} (label layouts {lay:.0}, shadows {sh:.0}) beside={:.0} paint={:.0} commit={:.0} ms; {} icon(s) on the GPU, {} label(s)",
                t_beside - t_prep,
                t_paint - t_beside,
                self.stats.draw_ms_last - t_paint,
                self.bitmaps.len(),
                self.labels.len()
            );
        }
        if self.args.stats_out.is_some() {
            if self.draw_times.len() < 100_000 {
                self.draw_times.push(self.stats.draw_ms_last as f32);
            }
        } else if self.diag {
            if self.draw_times.len() >= 120 {
                self.draw_times.remove(0);
            }
            self.draw_times.push(self.stats.draw_ms_last as f32);
        }
        let now = Instant::now();
        if self.args.stats_out.is_some() && matches!(self.drag, Drag::Rubber { .. } | Drag::RightRubber { .. } | Drag::Items { .. }) {
            if self.drag_draw_times.len() < 100_000 {
                self.drag_draw_times.push(self.stats.draw_ms_last as f32);
                if let Some(prev) = self.last_drag_frame {
                    self.drag_intervals.push(now.duration_since(prev).as_secs_f32() * 1000.0);
                }
            }
            self.last_drag_frame = Some(now);
        } else {
            self.last_drag_frame = None;
        }
        if self.diag || self.args.stats_out.is_some() {
            self.frame_marks.push_back(now);
            while self.frame_marks.front().is_some_and(|f| now.duration_since(*f).as_secs_f32() > 1.0) {
                self.frame_marks.pop_front();
            }
        }
        // Test harness only; not during a drag, so frame timings stay representative (the frame
        // after the drag ends writes it).
        if self.args.scene_out.is_some() && !self.paint_inactive && matches!(self.drag, Drag::None | Drag::Pending { .. }) {
            self.write_scene();
        }
        self.selection_changed_check();
        self.pages_after_frame();
        // (What was moving when this frame began may have ended while it was drawn, a moment before
        // its end: it gets one more, which shows it there.)
        self.moved = self.motion().and(begun);
        self.moved.any()
    }

    /// During a slide between pages: the labels of the page beside made too.
    fn prepare_beside(&mut self) {
        let Some(o) = self.page_frame().and_then(|f| f.other).filter(|o| *o != self.layout.page) else { return };
        let back = self.layout.page;
        if !pages::switch_to(&mut self.layout, o) {
            return;
        }
        let cells = self.cells_in_view();
        self.upload_in_view(&cells);
        self.prep_labels(&cells);
        self.make_shadows();
        self.request_sized_icons(&cells);
        pages::switch_to(&mut self.layout, back);
    }

    /// Where the monitor's top-left is in what is being drawn (a page sliding by is moved: the
    /// wallpaper behind its boxes' glass is not).
    pub fn mon_offset(&self) -> (f32, f32) {
        // (A live one's picture is what is behind our window, not all of the monitor.)
        if self.front.as_ref().is_some_and(|m| m.wall.is_some()) {
            return (-self.pages.paint_dx, 0.0);
        }
        ((self.mon.left - self.origin_px.x) as f32 / self.scale - self.pages.paint_dx, (self.mon.top - self.origin_px.y) as f32 / self.scale)
    }

    /// Explorer's drag image: the dragged icons and labels, half transparent, moved by (dx, dy)
    /// so they keep their offsets from the pointer.
    fn paint_ghost(&self, dc: &Dc, cells: &[(ItemKey, Rect, Option<u32>)], selected: &std::collections::HashSet<&ItemKey>, dx: f32, dy: f32, alpha: f32) -> r::R<()> {
        let ghost = NamePaint { text: Color { a: (1.25 * alpha).min(1.0), ..self.desktop_theme().text }, shadow: rgba(0, 0, 0, alpha) };
        for (k, cell, bx) in cells.iter().filter(|(k, _, _)| selected.contains(k)).take(64) {
            let m = self.metrics_of(*bx);
            let (icon, label) = self.item_parts(k, *cell, false, &m);
            if self.hides_names() {
                let name = self.items.get(k).map(|i| i.display_name.as_str()).unwrap_or("");
                let (lw, full, row) = self.label_spec(k, *cell, &m);
                let lay = self.labels.get(&App::lkey(k, lw, full, row)).map(|l| &l.l);
                self.paint_private(dc, name, lay, icon.offset(dx, dy), label.offset(dx, dy), cell.offset(dx, dy), &self.desktop_theme(), true, false, alpha)?;
                continue;
            }
            // From a Covers box: its cover (or the cover-sized tile with the icon in it), as the
            // box draws it, not the icon stretched to the cover's shape.
            let mut icon = icon;
            if m.view == deskboxes_core::model::View::Covers {
                let radius = crate::covers::RADIUS;
                let (fill, edge) = if self.light { (rgba(0, 0, 0, 0.06), rgba(0, 0, 0, 0.10)) } else { (rgba(255, 255, 255, 0.07), rgba(255, 255, 255, 0.12)) };
                let tile = icon.offset(dx, dy);
                match self.items.get(k).and_then(|i| self.cover_of(i)) {
                    Some(c) => {
                        r::draw_bitmap_round(dc, c, rf(tile), radius, alpha)?;
                        icon = Rect::default();
                    }
                    None => {
                        r::fill_round(dc, rf(tile), radius, Color { a: fill.a * alpha, ..fill })?;
                        icon = Rect::new(icon.x + (icon.w - m.icon) / 2.0, icon.y + (icon.h - m.icon) / 2.0, m.icon, m.icon);
                    }
                }
                r::stroke_round(dc, rf(tile.inflate(-0.5)), radius, Color { a: edge.a * alpha, ..edge }, 1.0)?;
            }
            if icon.w > 0.0 {
                if let Some((_, bmp)) = self.items.get(k).and_then(|i| self.icon_bitmap(i, &m)) {
                    r::draw_bitmap(dc, bmp, rf(fit_icon(bmp, icon).offset(dx, dy)), alpha);
                }
            }
            let (lw, _, row) = self.label_spec(k, *cell, &m);
            let lk = App::lkey(k, lw, false, row);
            let l = self.labels.get(&lk).map(|l| &l.l);
            if let Some(l) = l {
                ghost.draw(dc, l, self.label_bmps.get(&lk), Pt { x: label.x + dx, y: label.y + dy }, self.scale, false)?;
            }
        }
        Ok(())
    }

    /// (Tests: `DBX_FRAMES` = "folder|x|y|width|height|from": every frame drawn from `from` ms after
    /// the first on, that part of it (DIPs) as pixels, named by its time: what moves is looked at
    /// frame by frame, `tools/checks/frames.py`.)
    #[cfg(debug_assertions)]
    fn record_frame(&self) {
        static TO: std::sync::OnceLock<Option<(std::path::PathBuf, [f32; 5], Instant)>> = std::sync::OnceLock::new();
        let to = TO.get_or_init(|| {
            let v = std::env::var("DBX_FRAMES").ok()?;
            let mut v = v.split('|');
            let dir = v.next()?.into();
            let mut n = || v.next()?.parse::<f32>().ok();
            Some((dir, [n()?, n()?, n()?, n()?, n()?], Instant::now()))
        });
        let Some((dir, [x, y, w, h, from], t0)) = to else { return };
        let ms = t0.elapsed().as_secs_f32() * 1000.0;
        if ms < *from {
            return;
        }
        let (w, h) = ((w * self.scale) as u32, (h * self.scale) as u32);
        match self.gpu.render_pixels(w, h, self.scale, (*x, *y), |dc| self.paint(dc)) {
            Ok(px) => {
                let mut out = w.to_le_bytes().to_vec();
                out.extend(px);
                let _ = std::fs::write(dir.join(format!("{:09.2}.bgra", ms)), out);
            }
            Err(e) => log::warn!("a frame not recorded: {e}"),
        }
    }

    /// The same ghost as pixels, for a drag over other apps (Windows draws it there): width,
    /// height, premultiplied BGRA rows and where the pointer (`at`) is on it. Kept within 480
    /// DIPs of the pointer.
    pub fn ghost_pixels(&self, keys: &[ItemKey], at: Pt) -> Option<(u32, u32, Vec<u8>, (i32, i32))> {
        let m = r::LABEL_MARGIN + 2.0;
        let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        let set: std::collections::HashSet<&ItemKey> = keys.iter().collect();
        let cells = self.drag_cells();
        for (_, cell, _) in cells.iter().filter(|(k, _, _)| set.contains(k)).take(64) {
            x0 = x0.min(cell.x - m);
            y0 = y0.min(cell.y - m);
            x1 = x1.max(cell.right() + m);
            y1 = y1.max(cell.bottom() + m);
        }
        let reach = 480.0;
        let (mut x0, mut y0, mut x1, y1) = (x0.max(at.x - reach), y0.max(at.y - reach), x1.min(at.x + reach), y1.min(at.y + reach));
        if x1 <= x0 || y1 <= y0 {
            return None;
        }
        // How many are being dragged: a badge above the pointer, clear of Windows' caption below it.
        let count = (self.settings.extras.drag_count && keys.len() > 1).then(|| Pt { x: at.x + 10.0, y: at.y - 26.0 });
        if let Some(c) = count {
            x0 = x0.min(c.x - 2.0);
            y0 = y0.min(c.y - 2.0);
            x1 = x1.max(c.x + 44.0);
        }
        let s = self.scale;
        let (w, h) = (((x1 - x0) * s).ceil() as u32, ((y1 - y0) * s).ceil() as u32);
        let px = self
            .gpu
            .render_pixels(w, h, s, (x0, y0), |dc| {
                self.paint_ghost(dc, &cells, &set, 0.0, 0.0, 0.85)?;
                if let Some(c) = count {
                    self.paint_drag_count(dc, keys.len(), c)?;
                }
                Ok(())
            })
            .ok()?;
        Some((w, h, px, (((at.x - x0) * s).round() as i32, ((at.y - y0) * s).round() as i32)))
    }

    /// What the desktop shows while the boxes are above the windows: the icons on it (the boxes
    /// are in the window above), and the wallpaper where it is ours to draw.
    pub fn paint_still(&self, dc: &Dc) -> r::R<()> {
        if let Some(w) = &self.wall {
            let (ox, oy) = self.mon_offset();
            let sz = unsafe { w.GetPixelSize() };
            r::draw_bitmap(dc, w, r::rect(ox, oy, sz.width as f32 / self.scale, sz.height as f32 / self.scale), 1.0);
        }
        if !self.settings.show_icons {
            return Ok(());
        }
        if self.is_tucked(None) {
            return self.paint_widgets(dc);
        }
        let dt = self.desktop_theme();
        let desk = self.metrics(None);
        for (k, c) in self.loose_view().iter() {
            if self.items.contains_key(k) {
                let fx = self.desktop_icon_fx(k);
                self.paint_item(dc, k, self.grid.cell_rect(*c), &dt, true, true, self.search_loose_alpha(k), fx, &desk)?;
            }
        }
        self.paint_widgets(dc)
    }

    /// The accent badge with how many icons are dragged, its top-left at `at`.
    fn paint_drag_count(&self, dc: &Dc, n: usize, at: Pt) -> r::R<()> {
        // (WinUI's InfoBadge.)
        let (ar, ag, ab) = accent_on(self.light);
        let back = rgba(ar, ag, ab, 1.0);
        if let Ok(l) = self.gpu.label(&self.az_tf, &n.to_string(), 60.0, 16.0, 1, false) {
            let w = (r::text_width(&l) + 10.0).max(18.0);
            let bx = Rect::new(at.x.round(), at.y.round(), w, 18.0);
            r::fill_round(dc, rf(bx), 9.0, back)?;
            r::draw_text(dc, &l, bx.x + (w - r::text_width(&l)) / 2.0, bx.y + (18.0 - r::text_height(&l)) / 2.0, ink(back))?;
        }
        Ok(())
    }

    /// Where a drag would land: the icon taking it highlighted (a folder, the Recycle Bin, a
    /// program), as Explorer does; else the box outlined. (Where our own icons go, the others make way.)
    fn paint_drop_feedback(&self, dc: &Dc, cells: &[(ItemKey, Rect, Option<u32>)], cur: Pt, onto: Option<ItemKey>) -> r::R<()> {
        let (ar, ag, ab) = accent_on(self.light);
        if let Some(t) = onto {
            if let Some((_, cell, bx)) = cells.iter().find(|(k, _, _)| *k == t) {
                let m = self.metrics_of(*bx);
                let hr = if self.settings.select.apart() && !m.row() { App::icon_shade(self.item_parts(&t, *cell, false, &m).0) } else { self.hit_rect(&t, *cell, &m) };
                let th = bx.and_then(|id| self.box_by_id(id)).map_or_else(|| self.wall_mark(&self.desktop_theme(), hr), |b| self.box_theme(b));
                self.paint_drop_mark(dc, hr, &th)?;
            }
        } else if let Some(b) = self.drop_box(cur).and_then(|id| self.box_by_id(id)) {
            r::stroke_round(dc, rf(b.rect), radius_of(b), rgba(ar, ag, ab, 0.9), 2.0)?;
        }
        Ok(())
    }

    /// A frame: the page shown, or while it slides to or from another page both of them, each
    /// moved (`pages.rs`); the wallpaper and what is over the pages stay put.
    pub fn paint_frame(&mut self, dc: &Dc) -> r::R<()> {
        let Some(f) = self.page_frame() else { return self.paint(dc) };
        self.paint_back(dc)?;
        if !self.settings.show_icons {
            return Ok(());
        }
        self.pages.sliding = true;
        let r: r::R<()> = (|| {
            if let Some(o) = f.other.filter(|o| *o != self.layout.page) {
                let back = self.layout.page;
                if pages::switch_to(&mut self.layout, o) {
                    let pl = self.preview_loose.take();
                    let r = self.paint_moved(dc, f.other_dx, f.other_alpha, false);
                    self.preview_loose = pl;
                    pages::switch_to(&mut self.layout, back);
                    r?;
                }
            }
            self.paint_moved(dc, f.dx, f.alpha, !self.paint_inactive)?;
            // A box carried to this page: under the pointer, not sliding.
            if let Drag::MoveBox { id, .. } = &self.drag {
                if let Some(b) = self.box_by_id(*id) {
                    self.paint_box(dc, b)?;
                }
            }
            Ok(())
        })();
        self.pages.sliding = false;
        r?;
        self.paint_overlays(dc)
    }

    /// A page moved by `dx` at `alpha` (`current`: the page shown, with what is being dragged).
    fn paint_moved(&mut self, dc: &Dc, dx: f32, alpha: f32, current: bool) -> r::R<()> {
        if alpha <= 0.002 || dx.abs() >= self.size_dip.0 {
            return Ok(());
        }
        self.pages.paint_dx = dx;
        let all = rf(Rect::new(-dx, 0.0, self.size_dip.0, self.size_dip.1));
        let layer = alpha < 0.998;
        let r = r::translated(dc, dx, 0.0, || {
            if layer {
                r::push_layer(dc, all, alpha)?;
            }
            let r = self.paint_content(dc, current);
            if layer {
                r::pop_layer(dc);
            }
            r
        });
        self.pages.paint_dx = 0.0;
        r
    }

    pub(crate) fn paint(&self, dc: &Dc) -> r::R<()> {
        self.paint_back(dc)?;
        if !self.settings.show_icons {
            return Ok(());
        }
        self.paint_content(dc, !self.paint_inactive)?;
        self.paint_overlays(dc)
    }

    /// Behind the pages: nothing (Explorer's wallpaper shows through), the wallpaper where it is ours
    /// to draw, or (boxes above windows) the windows, dimmed a little.
    pub fn paint_back(&self, dc: &Dc) -> r::R<()> {
        if self.is_above() {
            // Boxes above windows: the windows behind, dimmed a little; no wallpaper or loose icons.
            let d = self.above_dim();
            if d > 0.002 {
                r::fill_rect(dc, r::rect(0.0, 0.0, self.size_dip.0, self.size_dip.1), rgba(0, 0, 0, d))?;
            }
        } else if let Some(w) = &self.wall {
            let (ox, oy) = self.mon_offset();
            let sz = unsafe { w.GetPixelSize() };
            r::draw_bitmap(dc, w, r::rect(ox, oy, sz.width as f32 / self.scale, sz.height as f32 / self.scale), 1.0);
        }
        Ok(())
    }

    /// Over the pages: an edge a drag is held at, the search pill, the page's name, tooltips.
    fn paint_overlays(&self, dc: &Dc) -> r::R<()> {
        // (Another screen than the one in use: only its page's name; the rest follows the pointer.)
        // The sidebar over the pages (the same on all of them), the widget being dragged over it.
        self.paint_sidebar(dc)?;
        if self.paint_inactive {
            return self.paint_page_pill(dc);
        }
        self.paint_guides(dc)?;
        self.paint_held_widget(dc)?;
        self.paint_page_edge(dc)?;
        self.paint_search(dc)?;
        self.paint_page_pill(dc)?;
        self.paint_undo_bar(dc)?;
        self.paint_folder_drop(dc)?;
        if self.diag {
            self.paint_diagnostics(dc)?;
        }
        Ok(())
    }

    /// A page: its loose icons and boxes, and (`current`: the page shown) the selection band and
    /// what is being dragged.
    fn paint_content(&self, dc: &Dc, current: bool) -> r::R<()> {
        let above = self.is_above();
        let dt = self.desktop_theme();
        // Loose icons fade independently of widgets and boxes.
        let all = rf(Rect::new(-self.pages.paint_dx, 0.0, self.size_dip.0, self.size_dip.1));
        let ta = if above { 0.0 } else { self.tuck_alpha(None) };
        if ta > 0.002 {
            if ta < 0.998 {
                r::push_layer(dc, all, ta)?;
            }
            // Loose items (where they settle while a box is dragged, gliding there). The selected
            // icon's whole name goes over the icons below it, always (Explorer's): drawn last.
            let mut last = None;
            let desk = self.metrics(None);
            for (k, c) in self.loose_view().iter() {
                if self.items.contains_key(k) {
                    let cell = self.glided(k, self.grid.cell_rect(*c));
                    if self.is_full_label(k) {
                        last = Some((k.clone(), cell));
                        continue;
                    }
                    let fx = self.desktop_icon_fx(k);
                    self.paint_item(dc, k, cell, &dt, true, true, self.search_loose_alpha(k), fx, &desk)?;
                }
            }
            if let Some((k, cell)) = last {
                let fx = self.desktop_icon_fx(&k);
                self.paint_item(dc, &k, cell, &dt, true, true, self.search_loose_alpha(&k), fx, &desk)?;
            }
            self.paint_vanishing(dc, None, &dt)?;
            if ta < 0.998 {
                r::pop_layer(dc);
            }
        }
        // A selection band started on the desktop goes behind the boxes and widgets: it selects
        // only loose icons, and this shows it.
        let band_behind = current
            && match &self.drag {
                Drag::Rubber { scope: None, .. } | Drag::RightRubber { scope: None, .. } => true,
                _ => false,
            };
        if band_behind {
            self.paint_band(dc)?;
        }
        // The widgets, over the loose icons (which keep clear of them, and glide under them while
        // they make way) and that band, under the boxes.
        if !above {
            self.paint_widgets(dc)?;
        }
        // Boxes, in z-order.
        for b in self.boxes_in_z_order() {
            let come = self.box_come(b.id);
            let ba = self.tuck_alpha(Some(b)) * (1.0 - self.search_box_gone(b)) * come;
            if ba <= 0.002 {
                continue;
            }
            // (A box carried to another page is drawn over the slide.)
            if self.pages.sliding && matches!(&self.drag, Drag::MoveBox { id, .. } if *id == b.id) {
                continue;
            }
            if ba < 0.998 {
                r::push_layer(dc, all, ba)?;
            }
            self.paint_coming(dc, b, come)?;
            if ba < 0.998 {
                r::pop_layer(dc);
            }
        }
        // (Those removed, on their way out.)
        for (b, t0) in &self.box_gone {
            let left = 1.0 - ease_out(t0.gone() / crate::pace::NORMAL);
            if left > 0.002 {
                r::push_layer(dc, all, left)?;
                let res = self.paint_coming(dc, b, left);
                r::pop_layer(dc);
                res?;
            }
        }
        if !current {
            return Ok(());
        }
        // Drag feedback.
        match &self.drag {
            // (Only our own drag. Windows' starts with the next move and has a picture of its own:
            // one frame of ours before it showed the icon twice.)
            Drag::Items { keys, start, cur } if self.ole_fallback => {
                let cells = self.drag_cells();
                let selected = keys.iter().collect();
                self.paint_ghost(dc, &cells, &selected, cur.x - start.x, cur.y - start.y, 0.6)?;
                // How many are being dragged.
                if self.settings.extras.drag_count && keys.len() > 1 {
                    self.paint_drag_count(dc, keys.len(), Pt { x: cur.x + 12.0, y: cur.y + 14.0 })?;
                }
                self.paint_drop_feedback(dc, &cells, *cur, self.drop_onto_item(*cur, keys))?;
            }
            // Windows' drag and drop over us (our icons, or files from an app).
            Drag::None if self.drop_at.is_some() => {
                let cells = self.visible_cells();
                self.paint_drop_feedback(dc, &cells, self.drop_at.unwrap(), self.drop_hl.clone())?;
            }
            Drag::Tab { id, tab, cur, .. } => {
                if let Some(b) = self.box_by_id(*id) {
                    if !self.tab_in_title(b, *cur) {
                        if let Some(t) = self.header_target(*id, *cur).and_then(|d| self.box_by_id(d)) {
                            self.paint_header_target(dc, t)?;
                        }
                        let title = b.tabs.get(*tab).map(|t| t.title.clone()).unwrap_or_default();
                        self.paint_tab_ghost(dc, b, &title, *cur)?;
                    }
                }
            }
            Drag::MoveBox { id, cur, .. } if self.settings.tabs.combine => {
                if let Some(t) = self.header_target(*id, *cur).and_then(|d| self.box_by_id(d)) {
                    self.paint_header_target(dc, t)?;
                }
            }
            Drag::Rubber { .. } | Drag::RightRubber { .. } if !band_behind => self.paint_band(dc)?,
            _ => {}
        }
        Ok(())
    }

    /// The selection band (Settings › Look › Selection).
    fn paint_band(&self, dc: &Dc) -> r::R<()> {
        let (Drag::Rubber { start, cur, .. } | Drag::RightRubber { start, cur, .. }) = &self.drag else { return Ok(()) };
        let band = Rect::from_points(*start, *cur);
        // A band started in a box stays inside it (it selects only that box's icons).
        let scope = match &self.drag {
            Drag::Rubber { scope: Some(id), .. } | Drag::RightRubber { scope: Some(id), .. } => self.box_by_id(*id),
            _ => None,
        };
        let th = scope.map_or_else(|| self.desktop_theme(), |b| self.box_theme(b));
        match scope {
            Some(b) => self.in_box(dc, b, b.rect, App::content_rect(b), || self.paint_band_mark(dc, band, &th, scope)),
            None => self.paint_band_mark(dc, band, &th, scope),
        }
    }

    /// What `f` draws in `part` of a box that is at `at` now, kept inside its round corners as well.
    fn in_box(&self, dc: &Dc, b: &BoxModel, at: Rect, part: Rect, f: impl FnOnce() -> r::R<()>) -> r::R<()> {
        r::push_clip(dc, rf(part));
        let rad = crate::app::radius_of(b).min(at.h / 2.0);
        // (Corners this small hold next to nothing.)
        let done = if rad > 4.0 {
            gfx::with_hole(&self.gpu.factory, at, rad, None).and_then(|round| gfx::masked(dc, &round, at, f))
        } else {
            f()
        };
        r::pop_clip(dc);
        done
    }

    /// Our icons dragged over a folder box: "Move to <folder>" (Ctrl: "Copy to") under the
    /// pointer, as Explorer says it, since that moves the files themselves.
    fn paint_folder_drop(&self, dc: &Dc) -> r::R<()> {
        let Drag::Items { keys, cur, .. } = &self.drag else { return Ok(()) };
        let Some((b, _)) = self.box_at(*cur, 0.0, None) else { return Ok(()) };
        if !b.is_folder() || !self.icons_movable(keys, Some(b.id)) {
            return Ok(());
        }
        let Some(path) = self.folder_box_path(b.id) else { return Ok(()) };
        let name = if self.hides_titles() { "\u{2022}\u{2022}\u{2022}\u{2022}".to_string() } else { path.trim_end_matches('\\').rsplit('\\').next().unwrap_or(&path).to_string() };
        let copy = unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetKeyState(windows::Win32::UI::Input::KeyboardAndMouse::VK_CONTROL.0 as i32) } < 0;
        let s = deskboxes_i18n::t(self.lang, if copy { deskboxes_i18n::S::DropCopyTo } else { deskboxes_i18n::S::DropMoveTo }).replace("%1", &name);
        self.paint_drag_words(dc, &s, Pt { x: cur.x + 14.0, y: cur.y + 22.0 })
    }

    /// What is said at the pointer while something is dragged, on a small card there.
    fn paint_drag_words(&self, dc: &Dc, name: &str, at: Pt) -> r::R<()> {
        let maxw = 380.0;
        let n = self.gpu.label(&self.tip_tf, name, maxw, 16.0, 0, false)?;
        let w = r::text_width(&n).ceil() + 18.0;
        let h = r::text_height(&n) + 14.0;
        let bounds = Rect::new(0.0, 0.0, self.size_dip.0, self.size_dip.1);
        let mut x = at.x + 2.0;
        let mut y = at.y + 22.0;
        if x + w > bounds.right() - 4.0 {
            x = (bounds.right() - 4.0 - w).max(0.0);
        }
        if y + h > self.work.bottom() - 4.0 {
            y = at.y - h - 6.0;
        }
        let card = Rect::new(x.round(), y.round(), w, h);
        let look = crate::widgets::win::flyout(dc, card, 4.0, self.light)?;
        r::draw_text(dc, &n, card.x + 9.0, card.y + 6.0, look.fg)
    }

    /// Diagnostics overlay (`--diagnostics`, Ctrl+Shift+F12): frame rate, draw times, item and
    /// icon-cache counts, startup phase timings.
    fn paint_diagnostics(&self, dc: &Dc) -> r::R<()> {
        let s = &self.stats;
        let n = self.draw_times.len();
        let recent: Vec<f32> = self.draw_times.iter().rev().take(120).copied().collect();
        let avg = if recent.is_empty() { 0.0 } else { recent.iter().sum::<f32>() / recent.len() as f32 };
        let maxr = recent.iter().copied().fold(0.0f32, f32::max);
        let hit = if s.items > 0 { 100.0 * (1.0 - s.scan_resolved as f64 / s.items as f64) } else { 0.0 };
        let text = format!(
            "Deskboxes diagnostics\nframes/s (last 1 s): {}\ndraw ms: last {:.1}, avg {:.1}, max {:.1} (last 120 of {n})\nitems {}, icon bitmaps {}, boxes {}\nlast scan: {} resolved through the shell ({hit:.0}% from cache), {:.0} ms\nstartup: first paint {:.0} ms, hide {:.0} ms, reconcile {:.0} ms, host {:.0} ms",
            self.frame_marks.len(),
            s.draw_ms_last,
            avg,
            maxr,
            s.items,
            self.bitmaps.len(),
            self.layout.boxes.len(),
            s.scan_resolved,
            s.scan_ms,
            s.first_paint_ms,
            s.hide_ms,
            s.reconcile_ms,
            s.host_ready_ms
        );
        let (ox, oy) = self.mon_offset();
        let l = self.gpu.label_uncached(&self.title_tf, &text, 520.0, self.title_line_h, 0, false)?;
        let h = r::text_height(&l);
        let rect = r::rect(ox + 12.0, oy + 12.0, 540.0, h + 16.0);
        r::fill_round(dc, rect, 6.0, rgba(0, 0, 0, 0.78))?;
        r::draw_text(dc, &l, ox + 22.0, oy + 20.0, rgba(255, 255, 255, 1.0))?;
        Ok(())
    }

    /// `on_wall`: drawn straight on the wallpaper (on the desktop, or in a box with next to no glass).
    #[allow(clippy::too_many_arguments)]
    fn paint_item(&self, dc: &Dc, k: &ItemKey, cell: Rect, th: &Theme, shadow: bool, on_wall: bool, opacity: f32, fx: crate::iconfx::IconFx, m: &crate::views::Metrics) -> r::R<()> {
        let part = {
            let mut d = self.items_drawn.borrow_mut();
            d.making.then(|| {
                d.v.push(ItemDrawn { key: k.clone(), cell, th: *th, shadow, on_wall, opacity, fx, m: *m, state: self.item_state(k).into() });
                ITEM_PART | (d.v.len() - 1) as u64
            })
        };
        match part {
            Some(p) => dc.part(p, || self.paint_item_now(dc, k, cell, th, shadow, on_wall, opacity, fx, m)),
            None => self.paint_item_now(dc, k, cell, th, shadow, on_wall, opacity, fx, m),
        }
    }

    fn item_state(&self, k: &ItemKey) -> ItemState {
        (self.highlight_of(k), self.appear_t(k), self.label_lit(k))
    }

    /// The parts of the frame shown that are icons to be drawn again: pointed at, selected or there
    /// more or less than they were. None: too many.
    fn item_parts_changed(&self) -> Option<Vec<u64>> {
        let d = self.items_drawn.borrow();
        let mut out = vec![];
        for (i, x) in d.v.iter().enumerate() {
            if x.state.get() != self.item_state(&x.key) {
                out.push(ITEM_PART | i as u64);
                if out.len() > MANY_ITEMS {
                    return None;
                }
            }
        }
        Some(out)
    }

    /// Icon number `i` of the frame shown, drawn again as it was (but for the pointer, the
    /// selection and its coming in).
    fn paint_item_part(&self, dc: &Dc, i: usize) -> r::R<()> {
        let d = self.items_drawn.borrow();
        let Some(x) = d.v.get(i) else { return Ok(()) };
        x.state.set(self.item_state(&x.key));
        // (A loose icon's blending goes with the pointer; a box's icons blend together.)
        let fx = if x.fx.backing == crate::iconfx::Backing::Desktop { self.desktop_icon_fx(&x.key) } else { x.fx };
        self.paint_item_now(dc, &x.key, x.cell, &x.th, x.shadow, x.on_wall, x.opacity, fx, &x.m)
    }

    #[allow(clippy::too_many_arguments)]
    fn paint_item_now(&self, dc: &Dc, k: &ItemKey, cell: Rect, th: &Theme, shadow: bool, on_wall: bool, opacity: f32, fx: crate::iconfx::IconFx, m: &crate::views::Metrics) -> r::R<()> {
        let Some(it) = self.items.get(k) else { return Ok(()) };
        if opacity <= 0.002 {
            return Ok(());
        }
        // Just appeared: fading in (and the icon growing, below).
        let grow = self.appear_t(k);
        let opacity = opacity * grow;
        let (lw, full, row) = self.label_spec(k, cell, m);
        let lk = App::lkey(k, lw, full, row);
        let lay = self.labels.get(&lk);
        let (icon, label) = self.item_parts_with(cell, m, || self.height_of(lay, full));
        let marked = self.highlight_of(k);
        let lay = lay.map(|l| &l.l);
        // (Privacy mode coming or going: the icon and its name fading over to the other.)
        let (visible, masked) = self.privacy_opacity(self.settings.privacy.names);
        let (name_c, letters) = self.name_label(k, th);
        let apart = self.settings.select.apart();
        if marked.0 > 0.0 || marked.1 > 0.0 || self.sel.focus.as_ref() == Some(k) {
            let hit = self.hit_rect(k, cell, m);
            let desktop = on_wall.then(|| self.wall_mark(th, hit));
            let (th, by) = (desktop.as_ref().unwrap_or(th), (marked.0 * opacity, marked.1 * opacity));
            if !apart {
                self.paint_mark(dc, k, hit, th, by)?;
            } else if m.row() {
                // (A row is its own label.)
                let row = Theme { mark: crate::highlight::Mark { sel: name_c, sel_line: Color { a: 0.0, ..name_c }, bright: 0.0, ..th.mark }, ..*th };
                self.paint_mark(dc, k, hit, &row, by)?;
            } else {
                let named = visible > 0.0 && self.rename.as_ref().map(|r| &r.key) != Some(k);
                let lines = lay.filter(|_| named).map_or(vec![], |l| label_lines(l, label, self.scale));
                self.paint_mark_apart(dc, k, icon, &lines, Color { a: visible, ..name_c }, th, on_wall, by)?;
            }
        }
        // Pointed at: the icon a little bigger (Settings › Look › Selection).
        let lift = self.highlight_grow(marked.0);
        let cut_ghost = if it.attrs & 0x2 != 0 { 0.55 } else { 1.0 }; // hidden items are drawn faded, as Explorer does
        if masked > 0.0 {
            // (The name's own lines: a selected one's, all of it, as its highlight has grown to.)
            self.paint_private(dc, &it.display_name, lay, icon, label, cell, th, shadow, on_wall, opacity * masked * cut_ghost)?;
        }
        if visible <= 0.0 {
            return Ok(());
        }
        let opacity = opacity * visible;
        let a = opacity * cut_ghost;
        // Covers: the game's cover, or a cover-sized tile with its icon in the middle.
        let mut icon = scaled_about_center(icon, lift);
        let mut covered = false;
        if m.view == deskboxes_core::model::View::Covers {
            let (fill, edge) = if self.light { (rgba(0, 0, 0, 0.06), rgba(0, 0, 0, 0.10)) } else { (rgba(255, 255, 255, 0.07), rgba(255, 255, 255, 0.12)) };
            let radius = crate::covers::RADIUS;
            match self.cover_of(it) {
                Some(c) => {
                    let glass = (fx.blend.amount() > 0.0).then(|| {
                        let wc = self.wall_color_at(Pt { x: icon.x + icon.w / 2.0, y: icon.y + icon.h / 2.0 });
                        self.cover_blended(it, wc)
                    }).flatten();
                    let (own, detail) = if glass.is_some() { fx.blend.icon_layers() } else { (1.0, 0.0) };
                    if own > 0.002 {
                        r::draw_bitmap_round(dc, c, rf(icon), radius, a * own)?;
                    }
                    if let Some(g) = glass {
                        r::draw_bitmap_round(dc, &g, rf(icon), radius, a * detail)?;
                    }
                    covered = true;
                }
                None => {
                    r::fill_round(dc, rf(icon), radius, Color { a: fill.a * a, ..fill })?;
                    let n = m.icon * lift;
                    icon = Rect::new(icon.x + (icon.w - n) / 2.0, icon.y + (icon.h - n) / 2.0, n, n);
                }
            }
            r::stroke_round(dc, rf(scaled_about_center(crate::covers::cover_parts(cell, 0.0).0, lift).inflate(-0.5)), radius, Color { a: edge.a * a, ..edge }, 1.0)?;
        }
        // Blending in: the wallpaper's color behind the icon.
        let wall_icon = (!covered && fx.blend.amount() > 0.0).then(|| self.wall_color_at(Pt { x: icon.x + icon.w / 2.0, y: icon.y + icon.h / 2.0 }));
        if let Some((bid, b)) = self.icon_bitmap(it, m).filter(|_| !covered) {
            let mut r0 = fit_icon(b, icon);
            if grow < 1.0 {
                let s = 0.65 + 0.35 * grow;
                let (cx, cy) = (r0.x + r0.w / 2.0, r0.y + r0.h / 2.0);
                r0 = Rect::new(cx - r0.w * s / 2.0, cy - r0.h * s / 2.0, r0.w * s, r0.h * s);
            }
            let dst = rf(r0);
            let glass = wall_icon.and_then(|c| self.fx_bitmap(bid, b, c, 1));
            let (own, detail) = if glass.is_some() { fx.blend.icon_layers() } else { (1.0, 0.0) };
            // The blurred box already covers its icons. A live mask sits
            // beneath the surface, so it also works under a translucent box
            // whose own color and opacity the user has chosen to keep.
            if fx.blend.strength() > 0.0 && fx.backing != crate::iconfx::Backing::BlendedBox {
                let frost = a * (1.0 - fx.blend.color());
                if self.glass_live() {
                    dc.icon_glass(b, dst, crate::iconfx::LIVE_ICON_BLUR, frost)?;
                } else if own < 1.0 && fx.backing == crate::iconfx::Backing::Desktop {
                    if let Some(paint) = self.blend_backdrop(frost) {
                        dc.masked(b, dst, None, paint)?;
                    }
                }
            }
            if own > 0.002 {
                match fx.tint.and_then(|(c, s)| self.fx_bitmap(bid, b, c, 0).map(|t| (t, s))) {
                    Some((t, s)) => {
                        // The icon's own colors under its tinted copy (strength = how much shows).
                        if s < 0.999 {
                            r::draw_bitmap(dc, b, dst, a * own);
                        }
                        r::draw_bitmap(dc, &t, dst, a * own * if s < 0.999 { s } else { 1.0 });
                    }
                    None => r::draw_bitmap(dc, b, dst, a * own),
                }
            }
            if let Some(g) = glass {
                r::draw_bitmap(dc, &g, dst, a * detail);
            }
        }
        let wall = (fx.blend.amount() > 0.0 && th.text.r > 0.5).then(|| {
            self.wall_color_at(Pt { x: label.x + label.w * 0.5, y: label.y + label.h * 0.5 })
        });
        let name = NamePaint::new(th.text, wall.map(|c| crate::iconfx::blend_name(c, fx.blend)), opacity, apart.then_some((letters, marked.1)));
        // Its name is being edited: the field (drawn on top) shows it.
        if self.rename.as_ref().map(|r| &r.key) == Some(k) {
            return Ok(());
        }
        // Details and Tiles: the item's other texts, dimmer.
        if matches!(m.view, deskboxes_core::model::View::Details | deskboxes_core::model::View::Tiles) {
            let dim = Color { a: name.text.a * 0.72, ..name.text };
            // Dates, sizes and types are secondary text; keep their existing treatment.
            let detail_shadow = shadow.then(|| {
                let shade = wall.map_or_else(|| rgba(0, 0, 0, if on_wall { 1.0 } else if m.glass { FAINT_GLASS } else { FAINT }), |c| crate::iconfx::blend_shadow(c, fx.blend));
                Color { a: shade.a * name.shadow.a, ..shade }
            });
            self.paint_item_texts(dc, k, cell, label, m, dim, detail_shadow)?;
        }
        if let Some(l) = lay.filter(|_| self.search.dim_t.is_some()) {
            let color = if th.mark.gray {
                let (r, g, b) = accent_on(name.text.r < 0.5);
                rgba(r, g, b, 1.0)
            } else {
                th.mark.sel_line
            };
            self.paint_search_hits(dc, k, l, label.x, label.y, name.text, color)?;
        }
        if let Some(l) = lay {
            // Keep the existing foreground rasterization; Explorer's wallpaper can be unknown.
            let cleartype = shadow && !self.over_wallpaper && fx.blend.amount() <= 0.0;
            name.draw(dc, l, self.label_bmps.get(&lk), Pt { x: label.x, y: label.y }, self.scale, cleartype)?;
        }
        Ok(())
    }

    /// A title in privacy mode: one rounded dash per word, `w` wide in all, centered on `cy`.
    fn paint_dashes(&self, dc: &Dc, text: &str, x: f32, cy: f32, w: f32, c: Color, shadow: bool) -> r::R<()> {
        let words: Vec<usize> = text.split_whitespace().map(|w| w.chars().count()).filter(|n| *n > 0).collect();
        let chars: usize = words.iter().sum::<usize>().max(1);
        let gap = 5.0;
        let room = (w - gap * words.len().saturating_sub(1) as f32).max(6.0);
        let mut px = x.round();
        let y = (cy - 2.0).round();
        for n in words {
            let ww = (room * n as f32 / chars as f32).max(6.0);
            let rr = Rect::new(px, y, ww, 4.0);
            if shadow {
                r::fill_round(dc, rf(rr.offset(0.0, 1.0)), 2.0, rgba(0, 0, 0, 0.4 * c.a))?;
            }
            r::fill_round(dc, rf(rr), 2.0, Color { a: c.a * 0.85, ..c })?;
            px += ww + gap;
        }
        Ok(())
    }

    /// Privacy mode: the icon as a plain rounded tile and its name as soft rounded bars, one for
    /// each line the name shows (all of a selected long name's), as long as that line's text.
    #[allow(clippy::too_many_arguments)]
    fn paint_private(&self, dc: &Dc, name: &str, lay: Option<&r::TextLayout>, icon: Rect, label: Rect, cell: Rect, th: &Theme, shadow: bool, on_wall: bool, a: f32) -> r::R<()> {
        let light_text = th.text.r + th.text.g + th.text.b > 1.5;
        // (A soft shadow under each and an edge around it, as text has its halo: dark under light
        // text, a glow under dark text. They read on any wallpaper, a light one too.)
        let under = if light_text { rgba(0, 0, 0, 1.0) } else { rgba(255, 255, 255, 1.0) };
        let soft = shadow || on_wall;
        let s = (icon.w.min(icon.h) * 0.74).round();
        let ic = Rect::new((icon.x + (icon.w - s) / 2.0).round(), (icon.y + (icon.h - s) / 2.0).round(), s, s);
        let rad = (s * 0.24).max(3.0);
        if soft {
            r::fill_round(dc, rf(ic.offset(0.0, 1.5).inflate(1.0)), rad + 1.0, Color { a: 0.24 * a, ..under })?;
            r::stroke_round(dc, rf(ic.inflate(0.5)), rad + 0.5, Color { a: 0.30 * a, ..under }, 1.0)?;
        }
        r::fill_round(dc, rf(ic), rad, Color { a: th.text.a * 0.30 * a, ..th.text })?;
        r::stroke_round(dc, rf(ic.inflate(-0.5)), rad - 0.5, Color { a: th.text.a * 0.22 * a, ..th.text }, 1.0)?;
        // The name: beside the icon (the list and details views) one line from where the name
        // starts; under it, centered.
        let beside = label.x >= icon.right() - 1.0;
        let max_w = if beside { label.w.clamp(10.0, 220.0) } else { (cell.w - 12.0).max(10.0) };
        for (chars, mid) in private_lines(name, lay, beside, label) {
            let mut rr = private_bar(label.x, mid, chars, max_w);
            if !beside {
                rr.x = (cell.x + (cell.w - rr.w) / 2.0).round();
            }
            if soft {
                r::fill_round(dc, rf(rr.offset(0.0, 1.0).inflate(0.5)), rr.h / 2.0 + 0.5, Color { a: 0.30 * a, ..under })?;
                r::fill_round(dc, rf(rr.inflate(1.0)), rr.h / 2.0 + 1.0, Color { a: 0.28 * a, ..under })?;
            }
            paint_private_bar(dc, rr, th.text, a)?;
        }
        Ok(())
    }

    fn blend_backdrop(&self, alpha: f32) -> Option<r::Paint> {
        if self.glass_live() {
            return None;
        }
        let b = self.backdrops.get(&Behind::Blur(crate::iconfx::BLEND_BLUR))?;
        Some(r::backdrop_paint(b, self.backdrop_down as f32 / self.scale, self.mon_offset(), alpha))
    }

    /// The glass under something at `rr`: what is behind it, blurred by `blur` DIPs (under 1: as it
    /// is), and not what was drawn there so far. Whether there is any.
    pub fn frost(&self, dc: &Dc, rr: Rect, rad: f32, blur: i32) -> r::R<bool> {
        if blur < 1 {
            match &self.wall {
                Some(w) if !self.is_above() => r::fill_with_backdrop(dc, w, 1.0 / self.scale, self.mon_offset(), rf(rr), rad)?,
                // (Explorer's wallpaper. Above the windows: they, not dimmed.)
                _ => dc.glass(rf(rr), rad, 0.0)?,
            }
            return Ok(true);
        }
        // (This level's copy not made yet: the closest one there is, rather than none at all.)
        let nearest = || self.backdrops.iter().filter_map(|(k, b)| if let Behind::Blur(k) = k { Some(((k - blur).abs(), b)) } else { None }).min_by_key(|(off, _)| *off).map(|(_, b)| b);
        let bd = self.backdrops.get(&Behind::Blur(blur)).or_else(nearest);
        if self.glass_live() {
            dc.glass(rf(rr), rad, blur as f32)?;
            // Not on screen yet (see `glass_up`): the wallpaper's blurred copy over it meanwhile.
            if let (false, Some(bd)) = (self.glass_up, bd) {
                r::fill_with_backdrop(dc, bd, self.backdrop_down as f32 / self.scale, self.mon_offset(), rf(rr), rad)?;
            }
            return Ok(true);
        }
        let Some(bd) = bd else { return Ok(false) };
        r::fill_with_backdrop(dc, bd, self.backdrop_down as f32 / self.scale, self.mon_offset(), rf(rr), rad)?;
        Ok(true)
    }

    /// A material at `rr`, not what was drawn there so far. Windows' are the compositor's own; until
    /// that is on screen, or where it can't be had
    /// (above the windows, on a PC without a GPU), a copy of the wallpaper made the same way.
    pub fn material(&self, dc: &Dc, rr: Rect, rad: f32, m: r::Material) -> r::R<()> {
        let m = self.made(m);
        if self.glass_plain {
            return r::fill_round(dc, rf(rr), rad, m.plain());
        }
        if m.kind == r::Kind::Liquid && self.liquid(dc, rr, rad, m, 1.0)? {
            return Ok(());
        }
        if self.glass_can() {
            dc.material(rf(rr), rad, m)?;
            if self.glass_up {
                return Ok(());
            }
        }
        let k = Behind::Made(m);
        match self.backdrops.get(&k) {
            Some(b) => r::fill_with_backdrop(dc, b, self.behind_down(k) as f32 / self.scale, self.mon_offset(), rf(rr), rad),
            None => r::fill_round(dc, rf(rr), rad, m.plain()),
        }
    }

    /// `material`, but fading in (`a` under 1): the wallpaper's copy meanwhile, as the compositor's
    /// can't be faded.
    pub fn material_fading(&self, dc: &Dc, rr: Rect, rad: f32, m: r::Material, a: f32) -> r::R<()> {
        if a >= 0.999 {
            return self.material(dc, rr, rad, m);
        }
        let m = self.made(m);
        if m.kind == r::Kind::Liquid && !self.glass_plain && self.liquid(dc, rr, rad, m, a)? {
            return Ok(());
        }
        let k = Behind::Made(m);
        r::push_layer(dc, rf(rr), a)?;
        match self.backdrops.get(&k) {
            Some(b) if !self.glass_plain => r::fill_with_backdrop(dc, b, self.behind_down(k) as f32 / self.scale, self.mon_offset(), rf(rr), rad)?,
            _ => r::fill_round(dc, rf(rr), rad, m.plain())?,
        }
        r::pop_layer(dc);
        Ok(())
    }

    /// `m` as it can be had here: Glass over a live wallpaper that can't be looked at is Acrylic.
    pub fn made(&self, m: r::Material) -> r::Material {
        if self.glass_live() { m.instead() } else { m }
    }

    /// About the color `m` has around `p`.
    pub fn material_color(&self, m: r::Material, p: Pt) -> Color {
        let m = self.made(m);
        if self.glass_plain {
            return m.plain();
        }
        m.over(if m.kind == r::Kind::Liquid { self.behind_color_at(p) } else { self.wall_color_at(p) })
    }

    /// The compositor can put glass behind the desktop's window: Explorer's wallpaper shows through
    /// it. (Above the windows it is another window.)
    pub fn glass_can(&self) -> bool {
        self.over_wallpaper && !self.live.no_glass && !self.is_above() && self.front.is_none()
    }

    /// The glass is what is behind the window, blurred by the compositor: the wallpaper moves. (Not
    /// above the windows: the wallpaper's blurred copy.)
    pub fn glass_live(&self) -> bool {
        (self.wall_live || self.wall_unread) && !self.live.no_glass && !self.is_above() && self.front.is_none()
    }

    /// Deleted (or moved away) icons shrinking and fading out where they were.
    fn paint_vanishing(&self, dc: &Dc, in_box: Option<u32>, th: &Theme) -> r::R<()> {
        if self.hides_names() {
            return Ok(());
        }
        for v in self.vanishing.iter().filter(|v| v.in_box == in_box) {
            let t = (v.t0.gone() / crate::app::VANISH_S).min(1.0);
            let a = 1.0 - crate::app::ease_out(t);
            if a <= 0.0 {
                continue;
            }
            let s = 1.0 - 0.35 * crate::app::ease_out(t);
            let ic = v.icon_rect;
            let (cx, cy) = (ic.x + ic.w / 2.0, ic.y + ic.h / 2.0);
            if let Some(b) = &v.icon {
                let r0 = fit_icon(b, ic);
                let dst = Rect::new(cx + (r0.x - cx) * s, cy + (r0.y - cy) * s, r0.w * s, r0.h * s);
                r::draw_bitmap(dc, b, rf(dst), a);
            }
            if let Some((l, sh)) = &v.label {
                NamePaint::new(th.text, None, a * a, None).draw(dc, l, sh.as_ref(), v.label_at, self.scale, false)?;
            }
        }
        Ok(())
    }

    /// A box. On its way into the wallpaper or out of it, its two looks one over the other: whole ones, so
    /// that nothing between them (a gray, letters that turn dark) ever shows.
    /// A box as it comes or goes (`e` of it there): from a little smaller, as widgets do.
    fn paint_coming(&self, dc: &Dc, b: &BoxModel, e: f32) -> r::R<()> {
        if e >= 0.998 {
            return self.paint_box(dc, b);
        }
        let (at, k) = (self.box_body(b), 0.95 + 0.05 * e);
        crate::widgets::gfx::scaled(dc, at.x + at.w / 2.0, at.y + at.h / 2.0, k, k, || self.paint_box(dc, b))
    }

    fn paint_box(&self, dc: &Dc, b: &BoxModel) -> r::R<()> {
        let w = self.box_blend(b).weight();
        if w <= 0.002 || w >= 0.998 {
            // (Nearly there is there: exactly the look it rests in.)
            self.blend_look.set(Some((b.id, w > 0.5)));
            let r = self.paint_box_look(dc, b, None);
            self.blend_look.set(None);
            return r;
        }
        let shown = 1.0 - w;
        let all = rf(self.box_body(b).inflate(2.0));
        let covers = self.box_covers(b);
        // Of the look below, as much as the one over it leaves to be seen.
        let below = if covers >= 1.0 { 1.0 } else { w / (1.0 - shown * covers) };
        let r = (|| {
            // (It is over whatever it opened on, a widget too, from the first frame on: both looks are, and
            // neither cuts anything away from inside its layer.)
            self.frost(dc, self.box_body(b), radius_of(b), 0)?;
            self.blend_look.set(Some((b.id, true)));
            if self.glass_live() {
                // (The compositor's glass, under both: whole, unless the normal look has none.)
                let glass = if self.box_made(b).is_some() || (b.style.material == Material::Mica && b.style.blur >= 1.0) { 1.0 } else { w };
                r::push_layer(dc, all, glass)?;
                let r = self.frost(dc, self.box_body(b), radius_of(b), self.blend_blur(b));
                r::pop_layer(dc);
                r?;
            }
            if self.box_made_under(b) {
                // (Windows' own material, as it is there at rest: the blended look comes and goes over it.)
                if let Some(m) = self.box_made(b) {
                    self.material(dc, self.box_body(b), radius_of(b), m)?;
                }
            }
            for (blended, a) in [(true, below), (false, shown)] {
                self.blend_look.set(Some((b.id, blended)));
                r::push_layer(dc, all, a)?;
                let r = self.paint_box_look(dc, b, Some(blended));
                r::pop_layer(dc);
                r?;
            }
            Ok(())
        })();
        self.blend_look.set(None);
        r
    }

    /// How much of what is under it a box's normal look hides where it is drawn (not the compositor's glass).
    fn box_covers(&self, b: &BoxModel) -> f32 {
        let live = self.glass_live();
        if self.box_made(b).is_some() {
            return if live || self.box_made_under(b) { 0.0 } else { 1.0 };
        }
        if b.style.material == Material::Mica && !live && (b.style.blur >= 1.0 || self.wall.is_some()) {
            return 1.0;
        }
        let (tone, tint, _) = self.box_layers(b, Default::default());
        1.0 - (1.0 - tone.a) * (1.0 - tint.a)
    }

    /// A box's material is the compositor's, while what it blends into is a picture of the wallpaper.
    fn box_made_under(&self, b: &BoxModel) -> bool {
        // (Glass is drawn here, not by the compositor.)
        self.box_made(b).is_some_and(|m| m.kind != r::Kind::Liquid) && self.glass_can() && !self.glass_live() && !self.glass_plain
    }

    /// The blur behind a box that has blended in, over a live wallpaper.
    fn blend_blur(&self, b: &BoxModel) -> i32 {
        let left = self.box_blend(b).color();
        let from = if b.style.material == Material::Mica { b.style.blur as f32 } else { 0.0 };
        (from * left + crate::iconfx::BLEND_BLUR as f32 * (1.0 - left)).round() as i32
    }

    /// Where a box's surface is drawn: past the screen's edge at the sides that touch it, which get square
    /// corners by that.
    fn box_body(&self, b: &BoxModel) -> Rect {
        let rect = self.shown_rect(b);
        let open = self.fully_open(b);
        let d = self.dock(b);
        let ext = radius_of(b) + 2.0;
        let mut body = rect;
        if d.top {
            body.y -= ext;
            body.h += ext;
        }
        if d.bottom && (open || !self.rolls_up(b) || !d.top) {
            body.h += ext;
        }
        if d.left {
            body.x -= ext;
            body.w += ext;
        }
        if d.right {
            body.w += ext;
        }
        body
    }

    /// `moving`: one of the two looks (true: the blended one) of a box on its way between them.
    fn paint_box_look(&self, dc: &Dc, b: &BoxModel, moving: Option<bool>) -> r::R<()> {
        let rect = self.shown_rect(b);
        let open = self.fully_open(b);
        let radius = radius_of(b);
        let look = self.look_of(b);
        let look = look.as_ref();
        let body = self.box_body(b);
        let st = &b.style;
        let fade = self.box_blend(b);
        let blend = fade.amount();
        let bk = fade.color();
        let (tone, mut tint, frost) = self.box_layers(b, fade);
        let auto_tint = if self.light { rgba(0xF3, 0xF3, 0xF3, 1.0) } else { rgba(0x20, 0x20, 0x20, 1.0) };
        let shown_c = App::box_color(b);
        let made = self.box_made(b);
        let switching = self.tab_anim.filter(|(id, _)| *id == b.id);
        let elapsed = switching.map(|(_, t0)| t0.gone());
        let glass_t = elapsed.filter(|_| self.glass_tabs(b)).map_or(1.0, crate::glasstabs::progress);
        let tab_t = if self.glass_tabs(b) { glass_t } else { elapsed.map_or(1.0, |t| ease_out(t / TAB_ANIM_S)) };
        let (from, old) = self.tab_background;
        if tab_t < 1.0 && from != shown_c {
            let f = from.map(|c| rgba(c.r, c.g, c.b, 1.0)).unwrap_or(auto_tint);
            tint = Color { a: tint.a, ..mix(f, tint, tab_t) };
        }
        // A tab can change the frosting without changing the color. Rebuilding
        // the old glass with the new frosting made its tint flash solid.
        let previous = made.filter(|_| tab_t < 1.0).and_then(|m| {
            let liquid = m.kind == r::Kind::Liquid;
            if let Some(old) = old.filter(|old| liquid && old.kind == r::Kind::Liquid) {
                return (old != m).then_some((old, 1.0 - tab_t));
            }
            (from != shown_c).then(|| {
                let rgb = from.map(|c| (c.r, c.g, c.b));
                (r::Material { clear: m.clear, box_size: m.box_size, ..r::Material::new(m.kind, self.light, rgb) }, 1.0 - tab_t)
            })
        });
        let made = made.map(|m| match previous {
            Some((old, left)) if m.kind == r::Kind::Liquid && !self.glass_plain => m.fading_from(old, left),
            _ => m,
        });
        let surface = match previous {
            Some((old, left)) => mix(self.box_surface(b, tone, tint), self.material_color(old, Self::title_spot(b)), left),
            None => self.box_surface(b, tone, tint),
        };
        let light = self.dark_on(b, surface);
        let liquid = made.is_some_and(|m| m.kind == r::Kind::Liquid);
        // Box chrome, privacy placeholders and secondary details keep their surface-specific shadows.
        let shaded = !light && (self.box_is_clear(b) || crate::appearance::luminance(surface) > 0.03);
        // A soft copy aligned to the monitor replaces the normal material as the
        // box blends away. Keep live wallpapers on the compositor's glass path.
        if made.is_some() && blend <= 0.0 {
            // (Drawn below.)
        } else if self.glass_live() && blend > 0.0 {
            // (On its way, `paint_box` has it.)
            if moving.is_none() {
                self.frost(dc, body, radius, self.blend_blur(b))?;
            }
        } else {
            let glass = (frost > 0.0).then(|| self.blend_backdrop(frost)).flatten();
            if st.material == Material::Mica && (frost < 0.99 || glass.is_none()) {
                self.frost(dc, body, radius, st.blur as i32)?;
            }
            if let Some(paint) = glass {
                dc.fill(r::Shape::Round(rf(body), radius), paint)?;
            }
        }
        if made.is_none() || blend > 0.0 {
            // (Over a live wallpaper what is left of the material is the compositor's, under these.)
            let k = if made.is_some() && self.glass_live() { 1.0 - bk } else { 1.0 };
            for c in [tone, tint] {
                r::fill_round(dc, rf(body), radius, Color { a: c.a * k, ..c })?;
            }
        }
        if let Some(m) = made {
            let copy = Behind::Made(m);
            if blend <= 0.0 && (moving.is_none() || self.glass_live()) {
                self.material(dc, body, radius, m)?;
            } else if m.kind == r::Kind::Liquid && !self.glass_plain && self.liquid(dc, body, radius, m, bk)? {
                // (As much of it as is left.)
            } else if blend <= 0.0 && self.box_made_under(b) {
                // (Under both looks.)
            } else if blend > 0.0 && self.glass_live() {
                if bk > 0.004 {
                    // (With the shadow of it: cut off at the box, that showed square corners around the round ones.)
                    r::push_layer(dc, rf(body.inflate(64.0)), bk)?;
                    let r = self.material(dc, body, radius, m);
                    r::pop_layer(dc);
                    r?;
                }
            } else if self.glass_plain {
                r::fill_round(dc, rf(body), radius, Color { a: bk, ..m.plain() })?;
            } else if let Some(bd) = self.backdrops.get(&copy) {
                // On its way to or from the wallpaper: as much of the material as is left of it.
                dc.fill(r::Shape::Round(rf(body), radius), r::backdrop_paint(bd, self.behind_down(copy) as f32 / self.scale, self.mon_offset(), bk))?;
            } else {
                r::fill_round(dc, rf(body), radius, Color { a: bk, ..m.plain() })?;
            }
            if let Some((from, left)) = previous.filter(|_| m.tab_from.is_none()) {
                r::fill_round(dc, rf(body), radius, Color { a: left * bk, ..self.material_color(from, Self::title_spot(b)) })?;
            }
        }
        // The title bar: a darker band (or an opaque one) across the top, clipped to the box.
        // Titles only when pointed at: the whole title bar fades in and out (always shown on a
        // box that is rolled up, being renamed or searched).
        let shown_title = if look.titles_on_hover && open && self.box_edit.is_none() && self.search.scope != Some(b.id) {
            self.pointer_on(b.id)
        } else {
            1.0
        };
        let light_titles = self.blends_surface(b) && self.light_letters(b);
        let hdr_a = shown_title * (1.0 - 0.42 * blend);
        let header_layer = hdr_a < 0.999;
        // Where the title ends and the page begins, on a whole pixel: one's edge is the other's.
        let edge_y = ((rect.y + header_of(b)) * self.scale).round() / self.scale;
        let header_bounds = rf(Rect::new(body.x, body.y, body.w, edge_y - body.y + 1.0));
        let above_edge = rf(Rect::new(body.x, body.y, body.w, edge_y - body.y));
        let hl = self.header_layout(b);
        let n = b.tabs.len();
        // (Its search field over all of the title: neither tabs nor name under it.)
        let searched_here = self.box_searched(b.id) && self.box_field(b).1;
        let line_tabs = self.line_tabs(b);
        let glass_tabs = self.glass_tabs(b) && !searched_here;
        // The open tab as WinUI's TabView has it: a part of the page, or a pill in the title of a
        // box that is rolled up (on its way: its lower edge comes down to the page).
        let joined = self.tab_joined(b);
        let tab_top = crate::app::tab_radius(b);
        let (pill_rad, foot) = (if glass_tabs { hl.tabs.first().map_or(0.0, |t| t.h / 2.0) } else { tab_top.min(6.0) }, tab_top.min(4.0) * ((joined - 0.7) / 0.3).clamp(0.0, 1.0));
        let shape_top = pill_rad + (tab_top - pill_rad) * joined;
        let shape_bottom = pill_rad * (1.0 - joined / 0.7).max(0.0);
        let open_tab = (n > 1 && !line_tabs && !glass_tabs && !searched_here)
            .then(|| hl.tabs.get(b.active_tab).copied())
            .flatten()
            .filter(|t| t.w >= 12.0)
            .map(|t| if joined >= 1.0 { Rect { h: edge_y - t.y, ..t } } else { t });
        // Windows' layer over the material: a little lighter, on a dark box and on a light one. A box
        // with a color of its own keeps exactly that on its page: its title is a little darker.
        let own = |c: bool| if c { 1.0 } else { 0.0 };
        let own = own(shown_c.is_some()) * tab_t + own(from.is_some()) * (1.0 - tab_t);
        let layer = if light { rgba(255, 255, 255, 0.50 * bk * (1.0 - own)) } else { rgba(255, 255, 255, 0.036 * bk * (1.0 - own)) };
        // (Glass is one sheet.)
        let layer = if liquid { Color { a: 0.0, ..layer } } else { layer };
        // (Tabs with a line under them are on the page, as WinUI's.)
        let flat = line_tabs && n > 1;
        let card_edge = if light { rgba(0, 0, 0, 0.059 * bk) } else { rgba(0, 0, 0, 0.16 * bk) };
        let page = look.title_bar == TitleBarStyle::Page;
        let fac = &self.gpu.factory;
        if page {
            if body.bottom() > edge_y {
                r::push_clip(dc, rf(Rect::new(body.x, edge_y, body.w, body.bottom() - edge_y)));
                let r = r::fill_round(dc, rf(body), radius, layer);
                r::pop_clip(dc);
                r?;
            }
            if flat && joined > 0.0 {
                r::push_clip(dc, above_edge);
                let r = r::fill_round(dc, rf(body), radius, Color { a: layer.a * joined, ..layer });
                r::pop_clip(dc);
                r?;
            } else if header_layer {
                // (The title comes and goes with the pointer: without it the page is all there is.)
                r::push_clip(dc, above_edge);
                let r = r::fill_round(dc, rf(body), radius, Color { a: layer.a * (1.0 - hdr_a), ..layer });
                r::pop_clip(dc);
                r?;
            }
        }
        let band = match look.title_bar {
            TitleBarStyle::Band => Some(rgba(0, 0, 0, if light && !light_titles { look.band * 0.45 } else { look.band * (1.0 - 0.48 * blend) })),
            TitleBarStyle::Solid => Some(if light { rgba(0, 0, 0, 0.16) } else { rgba(0, 0, 0, 0.42) }),
            TitleBarStyle::Page if own > 0.0 && !flat => Some(rgba(0, 0, 0, if light { 0.07 } else { 0.16 } * own * joined * bk)),
            TitleBarStyle::Page | TitleBarStyle::Clear => None,
        };
        let mut header = surface;
        if header_layer {
            r::push_layer(dc, header_bounds, hdr_a)?;
        }
        if let Some(c) = band {
            // The band goes around the open tab: that has the page's color.
            header = mix(surface, c, c.a * hdr_a);
            let top = Rect::new(body.x, body.y, body.w, (edge_y - body.y).min(body.h));
            let around = gfx::with_hole(fac, body, radius, open_tab.map(|t| (t, shape_top, shape_bottom, foot)))?;
            r::push_clip(dc, rf(top));
            let mut res = gfx::fill_c(dc, &around, c);
            if look.title_bar == TitleBarStyle::Solid {
                header = mix(header, tint, 0.55 * bk * hdr_a);
                res = res.and_then(|_| gfx::fill_c(dc, &around, Color { a: 0.55 * bk, ..tint }));
            }
            r::pop_clip(dc);
            res?;
        }
        // (A pill stands out a little more than a page does.)
        let pill = if light { rgba(255, 255, 255, (0.70 - 0.6 * own * (1.0 - (surface.r * 0.3 + surface.g * 0.59 + surface.b * 0.11))) * bk) } else { rgba(255, 255, 255, 0.075 * bk) };
        let pill = if liquid { rgba(255, 255, 255, if light { 0.38 } else { 0.16 } * bk) } else { pill };
        let open_fill = Color { a: pill.a + (layer.a - pill.a) * joined, ..pill };
        let softened = |c: Color| Color { a: c.a, ..mix(c, ink(header), 1.0 - bk) };
        // A tab has its box's color, or one of its own (Tab accent), also while another is open: then half
        // of it. The open one is a part of the page: with no more than an accent that is another color than
        // the page's is it filled, else there would be two shades of one color above each other.
        let tab_color = |i: usize| {
            let (accent, page) = (b.tabs.get(i).and_then(|t| t.color), b.background(i));
            let c = if i == b.active_tab { accent.filter(|c| Some(*c) != page) } else { accent.or(page) };
            c.filter(|_| n > 1).map(|c| softened(rgba(c.r, c.g, c.b, 1.0)))
        };
        let accented = st.tab_accent.map(|c| Color { a: 0.24, ..softened(rgba(c.r, c.g, c.b, 1.0)) });
        // (Rolled up there is no page below it to say its color: the open tab is filled with it, too.)
        let shut = if n > 1 { (1.0 - self.openness(b) / crate::app::TAB_JOINS).max(0.0) } else { 0.0 };
        let own_color = b.tabs.get(b.active_tab).and_then(|t| t.color).or(b.background(b.active_tab)).filter(|_| shut > 0.0);
        let open_color = tab_color(b.active_tab).map(|c| (c, 1.0)).or(own_color.map(|c| (softened(rgba(c.r, c.g, c.b, 1.0)), shut)));
        let open_color = open_color.map(|(c, k)| Color { a: (0.18 + 0.67 * bk) * k, ..c }).or(accented);
        if let Some(t) = open_tab {
            let shape = gfx::tab_shape(fac, t, shape_top, shape_bottom, foot)?;
            if page || joined < 1.0 {
                gfx::fill_c(dc, &shape, open_fill)?;
            }
            if let Some(c) = open_color {
                gfx::fill_c(dc, &shape, c)?;
            }
            if joined < 1.0 {
                dc.stroke(r::Shape::Path(gfx::tab_shape(fac, t.inflate(-0.5), shape_top - 0.5, (shape_bottom - 0.5).max(0.0), foot)?), Color { a: card_edge.a * (1.0 - joined), ..card_edge }, 1.0, None)?;
            }
        }
        if header_layer {
            r::pop_layer(dc);
        }
        // The outline (Settings › Styles › Outline): faint by default.
        let ow = look.outline_w.clamp(0.5, 4.0);
        // (WinUI's line around a surface.)
        let faint = rgba(0x75, 0x75, 0x75, 0.40 * bk);
        let border = match look.outline.as_str() {
            "none" => None,
            // (Glass has an edge.)
            "" if liquid => None,
            "accent" => {
                let (ar, ag, ab) = accent();
                Some(rgba(ar, ag, ab, 0.9 * bk))
            }
            "box" => Some(shown_c.map(|c| rgba(c.r, c.g, c.b, 0.95 * bk)).unwrap_or(faint)),
            "white" => Some(rgba(255, 255, 255, 0.6 * bk)),
            "black" => Some(rgba(0, 0, 0, 0.5 * bk)),
            // A color of its own ("#RRGGBB", a look's: Catppuccin's Surface 1).
            s if s.len() == 7 && s.starts_with('#') => u32::from_str_radix(&s[1..], 16)
                .ok()
                .map(|v| rgba((v >> 16) as u8, (v >> 8) as u8, v as u8, 0.95 * bk))
                .or(Some(faint)),
            _ => Some(faint),
        };
        if let Some(c) = border {
            r::stroke_round(dc, rf(body.inflate(-ow / 2.0)), (radius - ow / 2.0 + 0.5).max(0.0), c, ow)?;
        }
        if header_layer {
            r::push_layer(dc, header_bounds, hdr_a)?;
        }
        let th = if previous.is_some() && liquid { self.theme_on(b, light) } else { self.box_theme(b) };
        let preferred = st.title_color.map(|c| rgba(c.r, c.g, c.b, 1.0)).unwrap_or(th.text);
        let lettering = |fg: Color, bg: Color, floor| {
            if light_titles {
                Color { a: fg.a, ..crate::iconfx::blend_text(bg, fade) }
            } else if liquid {
                // (Light or dark is settled; on glass this clear no gray between them would read better.)
                fg
            } else {
                readable(fg, bg, floor)
            }
        };
        let title_c = lettering(preferred, header, 4.5);
        // Header: one title, or tabs, and + (add a tab) while the pointer is on the title.
        let editing = self.box_edit.as_ref().filter(|e| e.id == b.id).map(|e| e.tab);
        let hov = self.hover_hdr.filter(|h| h.0 == b.id && matches!(self.drag, Drag::None));
        let bt = self.button_alpha(b) * crate::glasstabs::field_for_buttons(self.box_field_out(b.id)).0;
        let glyph_color = |opacity| lettering(Color { a: title_c.a * opacity, ..title_c }, header, 4.5);
        let button = |opacity| {
            let c = glyph_color(opacity);
            Color { a: c.a * bt, ..c }
        };
        let btn_rad = crate::app::control_radius(b);
        let glass_title = self.glass_title(b);
        let (title_tf, title_tf_bold, title_line_h) = self.title_fonts(b);
        let (ar, ag, ab) = st.tab_accent.map(|c| (c.r, c.g, c.b)).unwrap_or_else(|| accent_on(light));
        let tab_accent = softened(rgba(ar, ag, ab, 1.0));
        let hover_fill = if light { rgba(0, 0, 0, 0.039) } else { rgba(255, 255, 255, 0.059) };
        // The line under the open tab grows out to its width there, as WinUI's does.
        let grown = if glass_tabs { crate::glasstabs::content_alpha(glass_t) } else { tab_t };
        let mid = self.title_mid(b);
        let clear = self.box_is_clear(b) && look.title_bar != TitleBarStyle::Solid;
        let on_search = matches!(self.hdr_btn, Some((h, 1, _)) if h == b.id);
        let pointed = hov.and_then(|h| h.1).filter(|_| n > 1 && !on_search);
        // The tab in hand, and whether it is moved along the title.
        let held = match self.drag {
            Drag::Tab { id, tab, .. } if id == b.id => hl.tabs.get(tab).map(|t| (tab, *t)),
            // (Let go, it glides into its place over them.)
            Drag::None if self.tabs_gliding(b.id) => hl.tabs.get(b.active_tab).map(|t| (b.active_tab, *t)),
            _ => None,
        };
        let lifted = matches!(self.drag, Drag::None) || matches!(self.drag, Drag::Tab { cur, .. } if self.tab_in_title(b, cur));
        // On glass: the channel, and the pill of the open one. (While its name is typed, the field is that.)
        let (pill, lift) = if glass_tabs { self.glass_pill(b, &hl.tabs).unzip() } else { (None, None) };
        // (On its way into the wallpaper the title is on a layer, where nothing can be bent.)
        let lift = lift.filter(|_| moving.is_none()).unwrap_or(0.0) * bk;
        let selected = |i| if i == b.active_tab { glass_t } else if i == self.tab_from { 1.0 - glass_t } else { 0.0 };
        // Color belongs to a tab, even as the clear selection glides over it.
        // A page already carries its own color until the box rolls up.
        let glass_color = |i: usize| {
            let page = b.background(i);
            let accent = b.tabs[i].color;
            let k = selected(i);
            let Some(c) = accent.or(page) else { return accented.map(|c| Color { a: c.a * k, ..c }) };
            let shown = if accent.is_some() && accent != page { 1.0 } else { shut };
            let a = 0.50 * bk * (1.0 - k) + (0.18 + 0.67 * bk) * shown * k;
            Some(Color { a, ..softened(rgba(c.r, c.g, c.b, 1.0)) })
        };
        if pill.is_some() {
            self.glass_channel(dc, b, light, bk)?;
            for (i, tr) in hl.tabs.iter().enumerate() {
                if let Some(c) = glass_color(i).filter(|c| c.a > 0.0 && editing != Some(i) && tr.w > 4.0) {
                    let at = Rect::new(tr.x + 1.0, tr.y, tr.w - 2.0, tr.h);
                    r::fill_round(dc, rf(at), at.h / 2.0, c)?;
                }
            }
        }
        if let Some(at) = pill.filter(|_| editing != Some(b.active_tab)) {
            self.glass_rest(dc, at, light, bk * (1.0 - lift))?;
        }
        for (i, tab) in b.tabs.iter().enumerate() {
            let Some(tr) = hl.tabs.get(i).copied() else { continue };
            if editing == Some(i) || searched_here {
                continue;
            }
            let active = i == b.active_tab || n == 1;
            let tc = if glass_tabs { glass_color(i).filter(|c| c.a > 0.0) } else { tab_color(i) };
            let hovered = pointed == Some(i);
            let hf = if hovered { ease_out(self.hdr_hover_t0.gone() / crate::app::HOVER_FADE_S) } else { 0.0 };
            let dragged = held.is_some_and(|h| h.0 == i);
            let filled = active && n > 1 && !line_tabs && !glass_tabs;
            let mut tab_bg = if filled { mix(if page { surface } else { header }, open_fill, open_fill.a) } else { header };
            if glass_tabs {
                tab_bg = mix(tab_bg, rgba(0, 0, 0, 1.0), crate::glasstabs::channel_alpha(light) * bk);
                if let Some(c) = tc {
                    tab_bg = mix(tab_bg, c, c.a);
                }
                tab_bg = mix(tab_bg, rgba(255, 255, 255, 1.0), if light { 0.71 } else { 0.19 } * bk * selected(i));
            }
            if let Some(c) = open_color.filter(|_| filled) {
                tab_bg = mix(tab_bg, c, c.a);
            }
            // (Down to the page: a pixel left out there was a line under it. Two colors beside each other: a
            // little apart.)
            let shape = |apart: f32| {
                let to = if joined >= 1.0 { edge_y } else { tr.bottom() };
                let at = Rect::new(tr.x + apart, tr.y, (tr.w - 2.0 * apart).max(0.0), to - tr.y);
                gfx::tab_beside(fac, at, shape_top, shape_bottom, open_tab.map(|t| (t, shape_top, shape_bottom, foot)))
            };
            let apart = if tc.is_some() { 1.0 } else { 0.0 };
            if let Some(c) = tc.filter(|_| !active && !line_tabs && !glass_tabs && tr.w > 4.0) {
                let c = Color { a: 0.50 * bk, ..c };
                gfx::fill_c(dc, &shape(apart)?, c)?;
                tab_bg = mix(tab_bg, c, c.a);
            }
            // (Tabs are only a shade off the title: their letters keep the title's color as long as they can.)
            let floor = if n > 1 { 3.4 } else { 4.5 };
            // Windows' two shades of text: the open tab (and every one with a line) the full one.
            let dim = if light_titles { 0.84 } else if glass_tabs { if light { 0.74 } else { 0.80 } } else if light { 0.62 } else { 0.77 };
            let shade = if glass_tabs { dim + (1.0 - dim) * selected(i) } else if n == 1 || (active && !line_tabs) { 1.0 } else if line_tabs { 1.0 - (1.0 - dim) * hf } else { dim };
            let faded = Color { a: preferred.a * shade, ..preferred };
            // A pale accent can put a dark label on an otherwise dark sheet.
            let mut c = if glass_tabs && tc.is_some() {
                readable(faded, tab_bg, floor)
            } else {
                lettering(if n > 1 { crate::appearance::stronger(faded, tab_bg, floor) } else { faded }, tab_bg, floor)
            };
            if hovered && !active && !line_tabs && tr.w > 0.0 {
                // (A colored one shows more of its color: from 50% to 70%.)
                let veil = tab_hover(c, tab_bg, tc.map(|c| Color { a: 0.20 / 0.50, ..c }).unwrap_or(hover_fill), floor);
                gfx::fill_c(dc, &shape(apart)?, Color { a: veil.a * hf, ..veil })?;
            }
            // A thin line between two tabs, neither open, pointed at nor colored.
            let plain = |j: usize| j != b.active_tab && pointed != Some(j) && tab_color(j).is_none();
            // (On glass none at the end, and none where the pill is on its way.)
            let shown = if glass_tabs { i + 1 < n && !dragged && pill.is_none_or(|p| tr.right() < p.x - 1.0 || tr.right() > p.right() + 1.0) } else { i + 1 < n || bt > 0.5 };
            if n > 1 && !line_tabs && tr.w > 8.0 && plain(i) && (i + 1 == n || plain(i + 1)) && shown {
                let div = if glass_tabs { crate::glasstabs::line(light, bk) } else if light { rgba(0, 0, 0, 0.059 * bk) } else { rgba(255, 255, 255, 0.082 * bk) };
                let x = ((tr.right() - 1.0) * self.scale).round() / self.scale;
                r::fill_rect(dc, rf(Rect::new(x, mid - 8.0, 1.0, 16.0)), div)?;
            }
            // Underlined: the open tab's line, and a short one in its color under one that has one.
            let line = if active { Some(tc.unwrap_or(tab_accent)) } else { tc.map(|c| Color { a: 0.65, ..c }) };
            if let Some(lc) = line.filter(|_| n > 1 && line_tabs) {
                let w = if active { 4.0 + 12.0 * grown } else { 6.0_f32 }.min(tr.w * 0.5);
                let y = edge_y - if header_of(b) < 36.0 { 5.0 } else { 7.0 };
                r::fill_round(dc, rf(Rect::new(tr.x + (tr.w - w) / 2.0, y, w, 3.0)), 1.5, readable(lc, tab_bg, 3.0))?;
            }
            let bold = if glass_tabs { selected(i) >= 0.5 } else { active };
            let tf = if bold { &title_tf_bold } else { &title_tf };
            let center = n > 1 || look.align != "left";
            // A folder box's tab in a subfolder says which.
            let mut title = self.tab_label(b, i);
            // Below the width of a letter and an ellipsis, keep the initial.
            let compact = tr.w < look.title_size * 2.0 + 6.0;
            if compact {
                title.truncate(first_sign(&title));
            }
            // (Less room around it before any of it is cut.)
            let whole = self.gpu.label(tf, &title, 10_000.0, title_line_h, 1, false).map_or(0.0, |l| r::text_width(&l).ceil());
            if tr.w < look.title_size + 2.0 && (whole == 0.0 || whole + 2.0 > tr.w) {
                // Very crowded tabs still have a distinct, clickable mark.
                let d = (tr.w * 0.5).min(if active { 6.0 } else { 3.0 });
                if d >= 1.0 {
                    r::fill_round(dc, rf(Rect::new(tr.x + (tr.w - d) / 2.0, tr.y + (tr.h - d) / 2.0, d, d)), d / 2.0, c)?;
                }
                continue;
            }
            let pad = if compact { 1.0 } else { ((tr.w - whole) / 2.0).floor().clamp(3.0, 8.0) };
            if let Ok(l) = self.gpu.label(tf, &title, (tr.w - 2.0 * pad).floor(), title_line_h, 1, center) {
                let h = r::text_height(&l);
                let shadow = light_titles || (c.r + c.g + c.b > 1.5 && (clear || shaded));
                // (Carried out of the title, its place is only marked. Moved along it, it covers the others.)
                if dragged && !lifted {
                    c.a *= 0.45;
                }
                // (A name being typed on glass: what is under its field would show through.)
                let field = if glass_title { editing.and_then(|e| Some((e, self.box_edit_layout()?.0))) } else { None };
                let covered = held.filter(|_| lifted).or(field).filter(|(h, _)| *h != i).map(|(_, o)| {
                    let side = if tr.x + tr.w / 2.0 < o.x + o.w / 2.0 { Rect::new(tr.x, tr.y, (o.x - tr.x).max(0.0), tr.h) } else { Rect::new(o.right(), tr.y, (tr.right() - o.right()).max(0.0), tr.h) };
                    r::push_clip(dc, rf(side));
                });
                let (visible, masked) = self.privacy_opacity(self.settings.privacy.titles);
                let (x, y) = (tr.x + pad, mid - h / 2.0);
                // Something found in it: WinUI's InfoBadge, a dot at the end of its name.
                if !active && n > 1 && self.tab_has_matches(tab) {
                    let (ar, ag, ab) = accent_on(ink(tab_bg).r == 0.0);
                    let end = tr.x + (tr.w + r::text_width(&l).min(tr.w - 2.0 * pad)) / 2.0;
                    r::fill_round(dc, rf(Rect::new((end + 1.0).min(tr.right() - 5.0), mid - 9.0, 4.0, 4.0)), 2.0, rgba(ar, ag, ab, 1.0))?;
                }
                if masked > 0.0 {
                    // Privacy mode: the title as a dash per word, where its words would be.
                    let tw = r::text_width(&l).min(tr.w - 2.0 * pad);
                    let x0 = if center { x + (tr.w - 2.0 * pad - tw) / 2.0 } else { x };
                    self.paint_dashes(dc, &title, x0, mid, tw, Color { a: c.a * masked, ..c }, shadow)?;
                }
                c.a *= visible;
                let shade = crate::iconfx::blend_shadow(tab_bg, fade);
                // (Blurred, and faint where a box is behind the letters: that is a color we know, and they are read
                // on it. A sharp copy of them, a pixel lower, looked like dirt on a yellow one.)
                let on_wall = clear || fade.amount() > 0.0;
                if visible > 0.0 && shadow {
                    r::draw_text_soft_color(dc, &l, x, y, c, Color { a: shade.a * if on_wall { 1.0 } else { FAINT }, ..shade })?;
                } else if visible > 0.0 {
                    r::draw_text(dc, &l, x, y, c)?;
                }
                if covered.is_some() {
                    r::pop_clip(dc);
                }
            }
        }
        if let Some(at) = pill.filter(|_| editing != Some(b.active_tab)) {
            dc.lens(&self.gpu, rf(at), at.h / 2.0, r::LensLook { lift, thumb: false, light })?;
        }
        if editing.is_some() {
            self.paint_title_field(dc, light)?;
        }
        // A folder box: a folder at the left of its title, or the back arrow in a subfolder.
        if b.is_folder() && editing.is_none() && !searched_here {
            let g = self.folder_sign_rect(b);
            let back = b.tab_in_sub(b.active_tab);
            let hv = back && self.folder_back_hover == Some(b.id) && matches!(self.drag, Drag::None);
            if hv && !glass_title {
                r::fill_round(dc, rf(g), btn_rad, hover_fill)?;
            }
            let (glyph, a) = if back { ("\u{E72B}", if hv { 1.0 } else { 0.85 }) } else { ("\u{E8B7}", 0.6) };
            if glass_title && back {
                self.glass_button(dc, (b.id, Pressed::Back), g, light, if hv { 1.0 } else { 0.0 }, glyph, glyph_color(1.0))?;
            } else {
                self.title_glyph(dc, glyph, g, glyph_color(a))?;
            }
        }
        let lk = self.locks(b);
        // A locked box shows a lock in its title while the pointer is on it.
        if let Some(a) = self.title_lock_rect(b).filter(|_| bt > 0.01 && editing.is_none()) {
            self.title_glyph(dc, "\u{E72E}", a, button(0.6))?;
        }
        // Roll-up and menu buttons (Settings › Styles › Title-bar buttons), while the pointer is on
        // the title.
        if let (true, None, Some(btns)) = (bt > 0.01, editing, self.title_btn_rects(b)) {
            // (The way the box goes when pressed: at the screen's bottom it opens upward.)
            let d = self.dock(b);
            let rolled = !self.want_open(b);
            let down = rolled != (d.bottom && !d.top && self.rolls_up(b));
            let glyph = |i: usize| match (i, down) {
                (0, false) => "\u{E70E}",
                (0, true) => "\u{E70D}",
                _ => "\u{E712}",
            };
            let hv = |i: usize| self.title_btn_hover == Some((b.id, i as u8));
            if glass_title {
                let [a, z] = btns;
                self.flexed_tray(dc, b.id, false, Rect::new(a.x, a.y, z.right() - a.x, a.h), a.h / 2.0, || {
                    self.glass_pair(dc, btns, light, bt)?;
                    btns.iter().enumerate().try_for_each(|(i, g)| self.glass_sign(dc, (b.id, Pressed::Right(i as u8)), *g, light, if hv(i) { 1.0 } else { 0.0 }, glyph(i), button(1.0)))
                })?;
            }
            for (i, g) in btns.iter().enumerate().filter(|_| !glass_title) {
                if hv(i) {
                    r::fill_round(dc, rf(*g), btn_rad, hover_fill)?;
                }
                self.title_glyph(dc, glyph(i), *g, button(1.0))?;
            }
        }
        // The magnifier: search this box.
        if bt > 0.01 && editing.is_none() && self.title_search_rect(b).w > 0.0 {
            let a = self.header_search_rect(b);
            let hv = self.btn_hover(b.id, 1);
            if glass_title {
                self.glass_button(dc, (b.id, Pressed::Title(1)), a, light, hv, "\u{E721}", button(1.0))?;
            } else {
                if hv > 0.0 {
                    r::fill_round(dc, rf(a), btn_rad, Color { a: hover_fill.a * hv, ..hover_fill })?;
                }
                self.title_glyph(dc, "\u{E721}", a, button(1.0))?;
            }
        }
        self.paint_box_search(dc, b, light)?;
        if bt > 0.01 && editing.is_none() && !lk.tabs {
            let a = hl.add;
            let hv = self.btn_hover(b.id, 2);
            if glass_title {
                self.glass_button(dc, (b.id, Pressed::Title(2)), a, light, hv, "\u{E710}", button(1.0))?;
            } else {
                if hv > 0.0 {
                    r::fill_round(dc, rf(a), btn_rad, Color { a: hover_fill.a * hv, ..hover_fill })?;
                }
                self.title_glyph(dc, "\u{E710}", a, button(1.0))?;
            }
        }
        if header_layer {
            r::pop_layer(dc);
        }
        // The icons, also while the box rolls open or closed: in the part that is open (moving
        // with the title of a box that opens upward), fading with it.
        let o = self.openness(b);
        if o <= 0.01 {
            return Ok(());
        }
        // (Gliding to a new size or place: the icons go with the box as drawn, its left edge,
        // and nothing shows outside it.)
        let dx = rect.x - b.rect.x;
        let dy = rect.y - b.rect.y;
        let m = self.metrics(Some(b));
        // Details: the rows scroll under the column names, not through them.
        let head = if m.view == deskboxes_core::model::View::Details { crate::views::DETAILS_HEAD } else { 0.0 };
        let top = header_of(b) + crate::az::bar_h(b) + head;
        let vis = Rect::new(rect.x, rect.y + top, rect.w, (rect.bottom() - rect.y - top - 2.0).max(0.0));
        let fade = if open { 1.0 } else { o };
        let a = grown * fade;
        let shadow = shaded || self.light_letters(b);
        let icons = || r::translated(dc, dx, 0.0, || self.paint_box_icons(dc, b, vis.offset(-dx, 0.0), dy, &m, &th, shadow, a, crate::glasstabs::content_alpha(1.0 - glass_t) * fade));
        // (Only a box with more in it than there is room for, or one on its way, has anything in its lower corners.)
        if !open || self.max_scroll(b) > 0.0 {
            self.in_box(dc, b, rect, vis, icons)?;
        } else {
            r::push_clip(dc, rf(vis));
            let done = icons();
            r::pop_clip(dc);
            done?;
        }
        let narrow = rect.w < b.rect.w - 0.5;
        if m.view == deskboxes_core::model::View::Details {
            if narrow {
                r::push_clip(dc, rf(rect));
            }
            let r = r::translated(dc, dx, 0.0, || self.paint_details_head(dc, b, &m, th.text, dy, a));
            if narrow {
                r::pop_clip(dc);
            }
            r?;
        }
        if !open {
            return Ok(());
        }
        // An A–Z box's letter bar.
        if b.az {
            if narrow {
                r::push_clip(dc, rf(rect));
            }
            let r = r::translated(dc, dx, 0.0, || self.paint_az_bar(dc, b, th.text, dy, 1.0));
            if narrow {
                r::pop_clip(dc);
            }
            r?;
        }
        // Scroll indicator.
        let a = if look.scroll_on_hover { self.pointer_on(b.id) } else { 1.0 };
        if a > 0.01 {
            self.paint_bar(dc, crate::scrollbar::Bar::Box(b.id), th.text, a, 0.0)?;
        }
        Ok(())
    }

    /// A box's icons (and A–Z dividers) in `vis`, `dy` below where the box is laid out.
    #[allow(clippy::too_many_arguments)]
    fn paint_box_icons(&self, dc: &Dc, b: &BoxModel, vis: Rect, dy: f32, m: &crate::views::Metrics, th: &Theme, shadow: bool, a: f32, leaving: f32) -> r::R<()> {
        let m = *m;
        self.paint_az_dividers(dc, b, vis, dy, th.text, shadow, a)?;
        let fx = self.box_icon_fx(b);
        // Glass also stores 0.22 in opacity to identify its material. Only
        // clear glass needs the wallpaper selection contrast.
        let on_wall = if b.style.surface() == deskboxes_core::model::Surface::Liquid {
            b.style.clear.is_some_and(|c| c > 0.8)
        } else {
            b.style.opacity < 0.3
        };
        // The departing icons no longer belong to the hit-tested list.
        if leaving > 0.0 {
            for (k, cell, alpha) in &self.tab_departing {
                self.paint_item_now(dc, k, cell.offset(0.0, dy), th, shadow, on_wall, leaving * alpha, fx, &m)?;
            }
        }
        for (k, cell, alpha) in self.search_departing(b) {
            self.paint_item(dc, k, cell.offset(0.0, dy), th, shadow, on_wall, a * alpha, fx, &m)?;
        }
        // The selected icon's whole name over the icons below it: drawn last.
        let mut last = None;
        for (_, k, cell) in self.box_cells_in(b, vis.y - dy, vis.bottom() - dy) {
            if self.is_box_room_gap(b.id, &k) {
                continue;
            }
            let (cell, alpha) = self.search_cell(b, &k, self.box_glided(b, &k, cell));
            let cell = cell.offset(0.0, dy);
            if cell.bottom() < vis.y || cell.y > vis.bottom() {
                continue;
            }
            if self.is_full_label(&k) && !m.row() {
                last = Some((k.clone(), cell, alpha));
            } else {
                self.paint_item(dc, &k, cell, th, shadow, on_wall, a * alpha, fx, &m)?;
            }
        }
        if let Some((k, cell, alpha)) = last {
            self.paint_item(dc, &k, cell, th, shadow, on_wall, a * alpha, fx, &m)?;
        }
        self.paint_vanishing(dc, Some(b.id), th)
    }
}

impl App {
    /// A box's title while something dropped there would become a tab: accent, "+ Add as a tab".
    fn paint_header_target(&self, dc: &Dc, b: &BoxModel) -> r::R<()> {
        let r0 = self.shown_rect(b);
        let hr = Rect::new(r0.x, r0.y, r0.w, header_of(b));
        let (ar, ag, ab) = accent_on(self.box_is_light(b));
        let back = rgba(ar, ag, ab, 1.0);
        r::fill_round(dc, rf(hr), radius_of(b), back)?;
        let (_, title_tf_bold, line) = self.title_fonts(b);
        let text = format!("+  {}", deskboxes_i18n::t(self.lang, deskboxes_i18n::S::AddAsTab));
        if let Ok(l) = self.gpu.label(&title_tf_bold, &text, hr.w - 16.0, line, 1, true) {
            let h = r::text_height(&l);
            r::draw_text(dc, &l, hr.x + 8.0, hr.y + (header_of(b) - h) / 2.0, ink(back))?;
        }
        Ok(())
    }

    /// A tab carried away from its box: a small box-like card under the pointer.
    fn paint_tab_ghost(&self, dc: &Dc, b: &BoxModel, title: &str, at: Pt) -> r::R<()> {
        // (As a tab torn off in Windows' apps: the tab, on a piece of its page.)
        let light = self.box_is_light(b);
        let Ok(l) = self.gpu.label(&self.title_tf_bold, title, 180.0, self.title_line_h, 1, false) else { return Ok(()) };
        let g = Rect::new(at.x - 40.0, at.y - 16.0, r::text_width(&l) + 24.0, 32.0);
        let look = crate::widgets::win::flyout(dc, g, 8.0, light)?;
        r::draw_text(dc, &l, g.x + 12.0, g.y + (g.h - r::text_height(&l)) / 2.0, look.fg)
    }

    /// A 12 px icon in the middle of `r` (a title button), by its ink: on whole pixels, so that its thin
    /// lines stay sharp.
    pub(crate) fn title_glyph(&self, dc: &Dc, glyph: &str, r: Rect, c: Color) -> r::R<()> {
        let Ok(l) = self.gpu.label(&self.glyph_tf, glyph, 24.0, 24.0, 0, true) else { return Ok(()) };
        let ink = r::ink_rect(&l).unwrap_or(RectF { left: 0.0, top: 0.0, right: 12.0, bottom: 12.0 });
        let snap = |v: f32| (v * self.scale).round() / self.scale;
        r::draw_text(dc, &l, snap(r.x + (r.w - ink.left - ink.right) / 2.0), snap(r.y + (r.h - ink.top - ink.bottom) / 2.0), c)
    }

    /// A name being edited in place (box title or icon name): a Windows 11 text box, focused —
    /// rounded, the theme's field color, a hairline border and the accent underline — with
    /// selection and a blinking caret. It fades in.
    fn paint_title_field(&self, dc: &Dc, light: bool) -> r::R<()> {
        let (Some((field, l, x)), Some(be)) = (self.box_edit_layout(), self.box_edit.as_ref()) else {
            return Ok(());
        };
        let (ar, ag, ab) = accent_on(light);
        let fg = if light { rgba(0, 0, 0, 0.9) } else { rgba(255, 255, 255, 1.0) };
        let look = crate::widgets::controls_look(light, fg, fg, rgba(ar, ag, ab, 1.0), fg, false);
        let glass = self.box_by_id(be.id).is_some_and(|b| self.glass_title(b));
        let look = crate::widgets::Look { glass, ..look };
        // (Among tabs of glass it is the pill of its own.)
        if self.box_by_id(be.id).is_some_and(|b| self.glass_tabs(b)) {
            self.glass_rest(dc, field, light, 1.0)?;
        } else {
            self.win_text_box(dc, field, if glass { field.h / 2.0 } else { 4.0 }, 0.0, true, false, crate::widgets::win::BoxLine::Usual(1.0), &look)?;
        }
        r::push_clip(dc, rf(Rect::new(field.x + 4.0, field.y, field.w - 8.0, field.h)));
        let h = r::text_height(&l);
        let y = (field.y + (field.h - if glass { 0.0 } else { 2.0 } - h) / 2.0).round();
        let (s0, s1) = be.ed.sel();
        if s0 != s1 {
            let (x0, x1) = (r::caret_x(&l, be.ed.utf16_pos(s0)), r::caret_x(&l, be.ed.utf16_pos(s1)));
            let mark = Rect::new(x + x0, y, x1 - x0, h);
            if glass {
                r::fill_round(dc, rf(mark.inflate(1.0)), 4.0, rgba(ar, ag, ab, 0.45))?;
            } else {
                r::fill_rect(dc, rf(mark), rgba(ar, ag, ab, if light { 0.45 } else { 0.7 }))?;
            }
        }
        r::draw_text(dc, &l, x, y, fg)?;
        if be.caret_on {
            let cx = x + r::caret_x(&l, be.ed.utf16_pos(be.ed.caret));
            r::fill_rect(dc, rf(Rect::new((cx * self.scale).round() / self.scale, y, 1.0, h)), fg)?;
        }
        r::pop_clip(dc);
        Ok(())
    }
}

/// Where an icon bitmap goes in the icon square: square icons fill it; thumbnails keep their
/// aspect ratio, centred horizontally and standing on the bottom edge, as Explorer draws them.
fn fit_icon(b: &r::Bitmap, icon: Rect) -> Rect {
    let sz = unsafe { b.GetPixelSize() };
    if sz.width == sz.height || sz.width == 0 || sz.height == 0 {
        return icon;
    }
    let k = (icon.w / sz.width as f32).min(icon.h / sz.height as f32);
    let (w, h) = (sz.width as f32 * k, sz.height as f32 * k);
    Rect::new(icon.x + (icon.w - w) / 2.0, icon.bottom() - h, w, h)
}

thread_local! {
    /// Time spent making labels: (layouts, shadow pictures), ms (the first frame's report).
    static PREP_MS: std::cell::Cell<(f64, f64)> = const { std::cell::Cell::new((0.0, 0.0)) };
}

/// The label behind a name (drawn at `label`): for each line it shows, as wide as its letters and a little more, on
/// whole pixels.
fn label_lines(l: &r::TextLayout, label: Rect, scale: f32) -> Vec<Rect> {
    use windows::Win32::Graphics::DirectWrite::{DWRITE_HIT_TEST_METRICS, DWRITE_LINE_METRICS};
    const ROOM: f32 = 5.0;
    let mut n = 0u32;
    unsafe {
        let _ = l.GetLineMetrics(None, &mut n);
    }
    let mut m = vec![DWRITE_LINE_METRICS::default(); n as usize];
    if n == 0 || unsafe { l.GetLineMetrics(Some(&mut m), &mut n) }.is_err() {
        return vec![];
    }
    let snap = |v: f32| (v * scale).round() / scale;
    let room = unsafe { l.GetMaxHeight() }.min(label.h.max(1.0));
    let (mut out, mut at, mut top): (Vec<Rect>, u32, f32) = (vec![], 0, 0.0);
    for lm in &m {
        // (The lines cut off after the ellipsis come with no height.)
        if lm.height <= 0.0 || top > 0.0 && top + lm.height > room + 1.0 {
            break;
        }
        let mut hits = [DWRITE_HIT_TEST_METRICS::default(); 8];
        let mut count = 0;
        // (Text both ways round is several pieces. A cut-off line is as wide as the ellipsis goes.)
        let ok = unsafe { l.HitTestTextRange(at, lm.length.saturating_sub(lm.trailingWhitespaceLength).max(1), label.x, label.y, Some(&mut hits), &mut count) }.is_ok();
        let hits = &hits[..if ok { count.min(8) as usize } else { 0 }];
        let (l, r) = hits.iter().filter(|h| h.width > 0.0).fold((f32::MAX, f32::MIN), |(l, r), h| (l.min(h.left), r.max(h.left + h.width)));
        if r > l {
            let y = out.last().map_or_else(|| snap(label.y + top - 1.0), |p| p.bottom());
            // (Not beyond its place: at the edge of the screen it would be cut off.)
            let (x, end) = (snap((l - ROOM).max(label.x - 2.0)), snap((r + ROOM).min(label.right() + 2.0)));
            out.push(Rect::new(x, y, end - x, snap(label.y + top + lm.height) - y));
        }
        at += lm.length;
        top += lm.height;
    }
    if let Some(p) = out.last_mut() {
        p.h += snap(1.0).max(1.0 / scale);
    }
    out
}

/// Privacy mode's lines of a name: for each line the name shows, how long its words are and the
/// line's middle. From the name's layout when there is one (its lines as drawn: two, or all of a
/// selected one), else two at most, about as the name would wrap.
fn private_lines(name: &str, lay: Option<&r::TextLayout>, beside: bool, label: Rect) -> Vec<(usize, f32)> {
    let count = |s: &str| s.trim().chars().count();
    if let Some(l) = lay {
        let units: Vec<u16> = name.encode_utf16().collect();
        let mut n = 0u32;
        unsafe {
            let _ = l.GetLineMetrics(None, &mut n);
        }
        let mut m = vec![windows::Win32::Graphics::DirectWrite::DWRITE_LINE_METRICS::default(); n as usize];
        if n > 0 && unsafe { l.GetLineMetrics(Some(&mut m), &mut n) }.is_ok() {
            let mut out = vec![];
            let (mut at, mut top) = (0usize, label.y);
            // Only the lines the name shows: the label's own height (two lines, or all of a
            // selected name's), its ellipsis ending the last.
            let room = unsafe { l.GetMaxHeight() }.min(label.h.max(1.0));
            for lm in m.iter().take(if beside { 1 } else { usize::MAX }) {
                // (The lines cut off after the ellipsis come with no height.)
                if lm.height <= 0.0 || top > label.y && top - label.y + lm.height > room + 1.0 {
                    break;
                }
                let end = (at + lm.length as usize).min(units.len());
                let c = count(&String::from_utf16_lossy(&units[at.min(end)..end]));
                if c > 0 {
                    out.push((c, if beside { label.y + label.h / 2.0 } else { top + lm.baseline - lm.height * 0.28 }));
                }
                at = end;
                top += lm.height;
            }
            if !out.is_empty() {
                return out;
            }
        }
    }
    vec![(count(name).min(18), if beside { label.y + label.h / 2.0 } else { label.y + 9.0 })]
}

fn commit_frame<E>(presented: bool, unchanged: bool, commit: impl FnOnce() -> Result<(), E>) -> Result<(), E> {
    if unchanged && presented { Ok(()) } else { commit() }
}

#[cfg(test)]
mod icon_name_tests {
    use super::*;

    #[test]
    fn unchanged_full_shadow_across_icon_surfaces() {
        let white = rgba(255, 255, 255, 1.0);
        let black = rgba(0, 0, 0, 1.0);
        let cases = [
            ("loose on wallpaper", white),
            ("yellow box", ink(rgba(255, 213, 30, 1.0))),
            ("light box", ink(rgba(243, 243, 243, 1.0))),
            ("colored box", ink(rgba(0, 120, 212, 1.0))),
            ("glass", white),
            ("dark Mica", ink(rgba(32, 32, 32, 1.0))),
        ];
        for (case, fg) in cases {
            // As in theme_on, bright boxes keep their 90%-opaque dark lettering.
            let fg = if fg == black { rgba(0, 0, 0, 0.9) } else { fg };
            let name = NamePaint::new(fg, None, 1.0, None);
            assert_eq!(name.text, fg, "{case}");
            assert_eq!(name.shadow, if fg.r < 0.5 { white } else { black }, "{case}");
        }
    }

    #[test]
    fn stronger_halo_never_swallows_dark_names_on_yellow_or_light_boxes() {
        let contrast = |a: Color, b: Color| {
            let a = crate::appearance::luminance(a) + 0.05;
            let b = crate::appearance::luminance(b) + 0.05;
            a.max(b) / a.min(b)
        };
        for bg in [rgba(255, 213, 30, 1.0), rgba(243, 243, 243, 1.0), rgba(0, 120, 212, 1.0), rgba(32, 32, 32, 1.0)] {
            let fg = ink(bg);
            let fg = Color { a: if fg.r < 0.5 { 0.9 } else { 1.0 }, ..fg };
            let name = NamePaint::new(fg, None, 1.0, None);
            let bare = contrast(mix(bg, fg, fg.a), bg);
            for coverage in [0.0, 0.25, 0.5, 0.75, 1.0] {
                let halo = mix(bg, name.shadow, coverage * name.shadow.a);
                let glyph = mix(halo, name.text, name.text.a);
                assert!(contrast(glyph, halo) + 0.001 >= bare && contrast(glyph, halo) >= 4.5);
            }
        }
    }

    #[test]
    fn user_blend_selection_and_visibility_affect_the_whole_name() {
        let white = rgba(255, 255, 255, 1.0);
        let black = rgba(0, 0, 0, 1.0);
        let blended = rgba(220, 190, 245, 0.5);
        let plain = NamePaint::new(white, Some(blended), 1.0, None);
        assert_eq!(plain.text, blended);
        assert_eq!(plain.shadow, rgba(0, 0, 0, 0.5));
        let half = NamePaint::new(white, Some(blended), 0.5, Some((black, 0.5)));
        assert_eq!(half.text, Color { a: 0.375, ..mix(blended, black, 0.5) });
        assert_eq!(half.shadow, rgba(0, 0, 0, 0.125));
        let selected = NamePaint::new(white, None, 1.0, Some((black, 1.0)));
        assert_eq!(selected.text, black);
        assert_eq!(selected.shadow.a, 0.0);
        let hidden = NamePaint::new(white, None, 0.0, None);
        assert_eq!((hidden.text.a, hidden.shadow.a), (0.0, 0.0));
    }
}

#[cfg(test)]
mod audit_commit {
    use super::commit_frame;
    #[test]
    fn audit_failed_commit_is_retried_on_unchanged_frame() {
        let mut attempts = 0;
        let first = commit_frame(false, false, || { attempts += 1; Err("commit failed") });
        let retry = commit_frame(first.is_ok(), true, || { attempts += 1; Ok::<_, &str>(()) });
        let still = commit_frame(retry.is_ok(), true, || { attempts += 1; Ok::<_, &str>(()) });
        assert_eq!((first.is_err(), retry.is_ok(), still.is_ok(), attempts), (true, true, true, 2));
    }
}

/// Never put a failed ID straight back into the per-frame upload loop. One timer services the
/// whole failed batch; independent retry budgets prevent one bad icon starving the rest.
#[derive(Default)]
pub struct UploadRetries {
    waiting: std::collections::BTreeSet<u32>,
    attempts: std::collections::BTreeMap<u32, u8>,
}
impl UploadRetries {
    fn attempt<B, E>(&mut self, queue: &mut std::collections::BTreeSet<u32>, id: u32,
        make: impl FnOnce() -> Result<Option<B>, E>) -> Option<(Result<Option<B>, E>, bool)> {
        if !queue.remove(&id) { return None; }
        let result = make();
        let mut arm = false;
        if result.is_err() {
            let tries = self.attempts.entry(id).or_default();
            if *tries < 3 {
                *tries += 1;
                arm = self.waiting.is_empty(); // existing timer will service the rest of the batch
                self.waiting.insert(id);
            } else {
                self.attempts.remove(&id);
            }
        } else {
            self.attempts.remove(&id);
            self.waiting.remove(&id);
        }
        Some((result, arm))
    }
    pub fn due(&mut self, queue: &mut std::collections::BTreeSet<u32>) {
        queue.append(&mut self.waiting);
    }
}

#[cfg(test)]
mod audit_upload {
    use super::*;
    #[test]
    fn audit_failed_upload_waits_then_reuses_the_cpu_image_and_stops_on_persistent_failure() {
        let mut retries = UploadRetries::default();
        let mut queue = [17].into_iter().collect();
        let image = vec![2_u8, 3];
        let (failed, arm) = retries.attempt(&mut queue, 17, || Err::<Option<u8>, _>("busy")).unwrap();
        assert!(failed.is_err() && arm && queue.is_empty());
        retries.due(&mut queue);
        let (bitmap, arm) = retries.attempt(&mut queue, 17, || Ok::<_, &str>(Some(image.iter().sum::<u8>()))).unwrap();
        assert_eq!((bitmap.unwrap(), arm), (Some(5), false));
        queue.insert(18);
        let mut calls = 0;
        while queue.contains(&18) && calls < 20 {
            retries.attempt(&mut queue, 18, || { calls += 1; Err::<Option<u8>, _>("invalid") }).unwrap().0.unwrap_err();
            assert!(queue.is_empty());
            retries.due(&mut queue);
        }
        assert_eq!(calls, 4);
    }
}
