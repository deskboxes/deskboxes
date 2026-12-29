//! Stock prices: a symbol's price, its change today and a line of the day's prices (small),
//! a list of them (medium), or one large with its chart over the others (large). A click on a row
//! makes it the large one. The line draws itself when the prices come (and its rows come in one
//! after another); a price that changes flashes green or red; an open market's line ends in a
//! pulsing dot.

use crate::beat::Gone;
use super::gfx::{alpha, cut_off, polyline, Face};
use super::sources::{self, StocksFrom};
use super::win::{self, Type, EDGE};
use super::motion::{in_view, list_stops};
use super::{data, icons, size_of, Look, Part, FLASH_S};
use crate::app::{ease_out, App};
use crate::scrollbar::{Bar, Track};
use deskboxes_core::{Rect, SourceSettings, Widget};
use deskboxes_render::{self as r, Color, Dc, Paint, Shape};

/// Its symbols: the user's, or the source's defaults.
pub fn symbols(w: &Widget, src: &SourceSettings) -> Vec<String> {
    let s = if w.opt("symbols").is_empty() { sources::default_symbols(src) } else { w.opt("symbols") };
    s.split(',').map(|x| x.trim().to_uppercase()).filter(|x| !x.is_empty()).take(8).collect()
}

/// A price with the user's decimal sign and digit grouping.
fn price(x: f64) -> String {
    let dec = if x.abs() >= 10_000.0 { 0 } else { 2 };
    let s = format!("{:.*}", dec, x.abs());
    let (int, frac) = s.split_once('.').map(|(a, b)| (a.to_string(), Some(b.to_string()))).unwrap_or((s.clone(), None));
    let (sep, point) = data::number_signs();
    let mut g = String::new();
    for (i, c) in int.chars().enumerate() {
        if i > 0 && (int.len() - i) % 3 == 0 {
            g.push_str(&sep);
        }
        g.push(c);
    }
    let mut out = if x < 0.0 { format!("\u{2212}{g}") } else { g };
    if let Some(f) = frac {
        out.push_str(&point);
        out.push_str(&f);
    }
    out
}

/// A quote as its widget writes it.
#[cfg(test)]
pub fn shown(q: &data::Quote) -> [String; 3] {
    [price(q.price), pct(q), title(q).into()]
}

fn pct(q: &data::Quote) -> String {
    let p = q.pct();
    let s = format!("{:.2}%", p.abs()).replace('.', &data::number_signs().1);
    if p >= 0.0 {
        format!("+{s}")
    } else {
        format!("\u{2212}{s}")
    }
}

/// An index by its name, a stock by its symbol.
fn title(q: &data::Quote) -> &str {
    if q.symbol.starts_with('^') && !q.name.is_empty() {
        &q.name
    } else {
        &q.symbol
    }
}

/// How long new prices take to come in, all at once.
pub const DRAW_S: f32 = crate::pace::LARGE;
/// A large widget's rows of the other symbols.
const ROW_L: f32 = 42.0;

/// Where a large widget's rows of the other symbols start: under the chart, low enough that
/// the rows end at its bottom (three at most).
fn rows_top(n: usize, h: f32) -> f32 {
    h - 12.0 - n.saturating_sub(1).min(3) as f32 * ROW_L
}

/// The same in the style Glass, where the rows are higher and end nearer to the bottom.
const ROW_GLASS: f32 = 50.0;
fn glass_rows_top(n: usize, h: f32) -> f32 {
    h - 5.0 - n.saturating_sub(1).min(3) as f32 * ROW_GLASS
}

/// The list of a widget: where it shows, how high its rows are, and which quotes they are.
struct List {
    view: Rect,
    row: f32,
    of: Vec<usize>,
    /// Its scroll bar lies over it, beside its text.
    over: bool,
}

impl List {
    /// Of `n` quotes, `sel` the large one: all of them (medium), the others (large).
    fn new(size: &str, rc: Rect, n: usize, sel: usize, glass: bool) -> Option<List> {
        match size {
            "s" => None,
            "l" if glass => {
                let top = glass_rows_top(n, rc.h);
                Some(List { view: Rect::new(0.0, top, rc.w, rc.h - 5.0 - top), row: ROW_GLASS, of: (0..n).filter(|i| *i != sel).collect(), over: true })
            }
            // (No name of its own over them: three rows are the whole of it.)
            _ if glass => Some(List { view: Rect::new(0.0, 5.0, rc.w, rc.h - 10.0), row: (rc.h - 10.0) / 3.0, of: (0..n).collect(), over: true }),
            "l" => {
                let top = rows_top(n, rc.h);
                Some(List { view: Rect::new(0.0, top, rc.w, rc.h - 12.0 - top), row: ROW_L, of: (0..n).filter(|i| *i != sel).collect(), over: false })
            }
            _ => Some(List { view: Rect { x: 0.0, w: rc.w, ..win::content(rc) }, row: win::row_h(rc), of: (0..n).collect(), over: false }),
        }
    }

    fn stops(&self) -> Vec<f32> {
        list_stops(std::iter::repeat_n(self.row, self.of.len()), self.view.h)
    }

    fn max(&self) -> f32 {
        self.stops().pop().unwrap_or(0.0)
    }

    /// Row `k`, scrolled by `off`. (It ends before the scroll bar.)
    fn at(&self, k: usize, off: f32) -> Rect {
        let bar = if self.max() > 0.0 && !self.over { win::BAR_ROOM } else { 0.0 };
        Rect::new(EDGE / 2.0, self.view.y + k as f32 * self.row - off, self.view.w - EDGE - bar, self.row)
    }
}

/// How large the glow around the dot is, in dots.
const GLOW: f32 = 2.4;
impl App {
    /// Its prices' key: the source and the symbols.
    pub(super) fn quotes_key(&self, w: &Widget) -> String {
        format!("{}|{}", self.settings.sources.stocks, symbols(w, &self.settings.sources).join(","))
    }

    /// What it waits for from the user: a source, its key, or another key (the one given was
    /// turned away). Its button then opens the widget's settings.
    fn stocks_wants(&self, w: &Widget) -> Option<&'static str> {
        let l = self.lang;
        let from = StocksFrom::of(&self.settings.sources);
        let (got, err) = self.quotes_of(w);
        if from == StocksFrom::Nothing {
            Some(deskboxes_i18n::t(l, deskboxes_i18n::S::WChooseWherePricesComeFrom))
        } else if from.wants_key() {
            Some(deskboxes_i18n::t(l, deskboxes_i18n::S::WAddYourKeyForPrices))
        } else if got.is_none() && err.map(sources::key_refused).unwrap_or(false) {
            Some(deskboxes_i18n::t(l, deskboxes_i18n::S::WTheKeyWasNotAccepted))
        } else {
            None
        }
    }

    fn quotes_of(&self, w: &Widget) -> (Option<&Vec<data::Quote>>, Option<&str>) {
        match self.wid.quotes.get(&self.quotes_key(w)) {
            Some(f) => (f.got.as_ref(), f.err.as_deref()),
            None => (None, None),
        }
    }

    fn picked(&self, w: &Widget, n: usize) -> usize {
        w.opt("pick").parse::<usize>().unwrap_or(0).min(n.saturating_sub(1))
    }

    pub(super) fn stocks_parts(&self, w: &Widget, rc: Rect) -> Vec<(Rect, Part)> {
        if let Some(wants) = self.stocks_wants(w) {
            return vec![(self.win_ask_places(win::under_header(rc), wants, self.widget_label("wOpenSettings")).3, Part::Setup)];
        }
        let (Some(q), _) = self.quotes_of(w) else { return vec![] };
        // (Those of the medium one are only read.)
        let Some(list) = List::new(size_of(w), rc, q.len(), self.picked(w, q.len()), super::is_glass(w)).filter(|_| size_of(w) == "l") else { return vec![] };
        let off = self.scrolled(w.id, list.max());
        list.of.iter().enumerate().filter_map(|(k, i)| Some((in_view(list.at(k, off), list.view)?, Part::Row(*i)))).collect()
    }

    /// The list it shows, once there is one.
    fn stocks_list(&self, w: &Widget, rc: Rect) -> Option<List> {
        let n = self.quotes_of(w).0.map(|q| q.len()).filter(|n| *n > 0 && self.stocks_wants(w).is_none())?;
        List::new(size_of(w), rc, n, self.picked(w, n), super::is_glass(w))
    }

    pub(super) fn stocks_track(&self, w: &Widget, rc: Rect) -> Option<Track> {
        let list = self.stocks_list(w, rc).filter(|_| !self.widget_hidden(w))?;
        win::track(w, rc, false, (list.view.y, list.view.h), list.max(), self.scrolled(w.id, list.max()))
    }

    pub(super) fn stocks_wheel(&mut self, w: &Widget, notches: f32) -> bool {
        let (width, height) = super::inner_dims(w);
        let Some(list) = self.stocks_list(w, Rect::new(0.0, 0.0, width, height)) else { return false };
        self.wheel_rows(w.id, notches, &list.stops(), list.row)
    }

    /// When the prices it shows are from, once they could not be fetched again.
    pub(super) fn stocks_old(&self, w: &Widget) -> Option<u64> {
        self.wid.quotes.get(&self.quotes_key(w))?.old()
    }

    /// The rows of its list, and the scroll bar.
    #[allow(clippy::too_many_arguments)]
    fn paint_quotes(&self, dc: &Dc, w: &Widget, rc: Rect, qs: &[data::Quote], k: f32, look: &Look) -> r::R<()> {
        let Some(list) = List::new(size_of(w), rc, qs.len(), self.picked(w, qs.len()), look.glass) else { return Ok(()) };
        let off = self.scrolled(w.id, list.max());
        // (On glass the first row says when old prices are from.)
        let age = self.stocks_old(w).filter(|_| look.glass && size_of(w) == "m").map(|t| self.ai_sample_age(t, sources::now_ms() as u64, 120.0));
        cut_off(dc, list.view, || {
            for (n, i) in list.of.iter().enumerate() {
                let row = list.at(n, off);
                if in_view(row, list.view).is_none() {
                    continue;
                }
                if size_of(w) == "l" {
                    self.win_row(dc, row, self.widget_hot(w.id, Part::Row(*i)), false, look)?;
                }
                self.row_in(dc, row, k, || if look.glass { self.glass_quote_row(dc, &qs[*i], row, n > 0 || size_of(w) == "l", age.as_deref().filter(|_| n == 0), look) } else { self.quote_row(dc, &qs[*i], row, look) })?;
            }
            Ok(())
        })?;
        match self.stocks_track(w, rc) {
            Some(t) => self.paint_scroll(dc, &t, self.bar_grown(Bar::Widget(w.id)), look.fg, self.bar_there(w.id, look), 0.0),
            None => Ok(()),
        }
    }

    pub(super) fn paint_stocks(&self, dc: &Dc, w: &Widget, rc: Rect, look: &Look) -> r::R<()> {
        let l = self.lang;
        let (got, err) = self.quotes_of(w);
        // (Old, as the last ones did not come: it says when they are from.)
        let (title, mut right) = (self.widget_label("wStocks"), rc.w - EDGE);
        let old = self.stocks_old(w);
        if let Some(t) = old.filter(|_| !look.glass || got.is_none_or(|q| q.is_empty())) {
            let room = right - win::TEXT - self.win_width(title, Type::Caption) - 12.0;
            right -= self.win_text(dc, &self.ai_sample_age(t, sources::now_ms() as u64, room), Type::Caption, right, win::HEADER / 2.0, 1.0, room, look.fg2)? + 8.0;
        }
        // (On glass the prices are all of it: its name is there only while there are none.)
        let ready = got.is_some_and(|q| !q.is_empty()) && self.stocks_wants(w).is_none();
        if !(look.glass && ready) {
            self.win_header(dc, &icons::CHART, title, right, look)?;
        }
        if let Some(wants) = self.stocks_wants(w) {
            return self.win_ask(dc, win::under_header(rc), &icons::CHART, wants, self.widget_label("wOpenSettings"), self.widget_hot(w.id, Part::Setup), look);
        }
        let qs = got.filter(|q| !q.is_empty());
        let at = win::content(rc);
        let Some(qs) = qs else {
            let t = deskboxes_i18n::t(l, if err.is_some() { deskboxes_i18n::S::WCanTGetPrices } else { deskboxes_i18n::S::WGettingPrices });
            return self.win_empty(dc, win::under_header(rc), &icons::CHART, t, "", look);
        };
        // (The dot of an open market says that it is the price now.)
        let still: Vec<data::Quote>;
        let qs = if old.is_some() {
            still = qs.iter().map(|q| data::Quote { live: false, ..q.clone() }).collect();
            &still
        } else {
            qs
        };
        let mv = self.moves(w);
        // How far they have come in.
        let t = if mv { self.anim_t(w.id, "chart") } else { 1.0 };
        let k = crate::app::ease_out(t);
        let color = |q: &data::Quote| if q.change() >= 0.0 { look.up } else { look.down };
        if look.glass {
            let age = old.map(|t| self.ai_sample_age(t, sources::now_ms() as u64, 80.0));
            return match size_of(w) {
                "m" => self.paint_quotes(dc, w, rc, qs, k, look),
                size => {
                    let q = &qs[self.picked(w, qs.len())];
                    self.glass_quote(dc, w, q, rc, size == "l", (k, if size == "l" { glass_rows_top(qs.len(), rc.h) } else { rc.h }), age, look)?;
                    if size == "l" { self.paint_quotes(dc, w, rc, qs, k, look) } else { Ok(()) }
                }
            };
        }
        match size_of(w) {
            "s" => {
                let q = &qs[self.picked(w, qs.len())];
                self.quote_name(dc, q, at.x, at.y + 6.0, at.w, look)?;
                self.stock_price(dc, q, at.x, at.y + 32.0, at.w, look)?;
                self.win_text(dc, &pct(q), Type::Caption, at.x, at.y + 58.0, 0.0, at.w, color(q))?;
                self.row_in(dc, Rect::new(at.x, at.y + 72.0, at.w, 26.0), k, || self.spark(dc, q, Rect::new(at.x + 1.0, at.y + 72.0, at.w - 1.0, 26.0), color(q), true, look))
            }
            "m" => self.paint_quotes(dc, w, rc, qs, k, look),
            _ => {
                let sel = self.picked(w, qs.len());
                let q = &qs[sel];
                // (Another one picked: its name and price come in.)
                let h = if mv { crate::app::ease_out(self.anim_t(w.id, "head")) } else { 1.0 };
                self.row_in(dc, Rect::new(0.0, at.y, rc.w, 60.0), h, || {
                    self.quote_name(dc, q, at.x, at.y + 8.0, at.w, look)?;
                    let pw = self.stock_price(dc, q, at.x, at.y + 38.0, at.w / 2.0, look)?;
                    let ch = format!("{}{}  {}", if q.change() >= 0.0 { "+" } else { "\u{2212}" }, price(q.change().abs()), pct(q));
                    self.win_text(dc, &ch, Type::Body, at.x + pw + 12.0, at.y + 42.0, 0.0, at.w - pw - 52.0, color(q))?;
                    self.win_text(dc, &q.currency, Type::Caption, at.right(), at.y + 42.0, 1.0, 40.0, look.fg2).map(|_| ())
                })?;
                // (Fewer than three others: the chart takes their room.)
                let (top, y) = (rows_top(qs.len(), rc.h), at.y + 68.0);
                // (Its line is 2 wide.)
                let chart = Rect::new(at.x + 1.0, y, at.w - 1.0, top - 12.0 - y);
                self.row_in(dc, chart, k, || self.spark(dc, q, chart, color(q), true, look))?;
                self.paint_quotes(dc, w, rc, qs, k, look)
            }
        }
    }

    /// Whether it rose or fell: a small triangle, its foot on the line `y`. The room it takes.
    fn way_sign(&self, dc: &Dc, up: bool, x: f32, y: f32, c: Color) -> r::R<f32> {
        let (top, foot) = if up { (y - 8.0, y - 0.5) } else { (y - 0.5, y - 8.0) };
        super::gfx::fill_c(dc, &polyline(&self.gpu.factory, &[(x, foot), (x + 4.5, top), (x + 9.0, foot)], true)?, c)?;
        Ok(13.0)
    }

    /// How much it changed, in its currency.
    fn changed(q: &data::Quote) -> String {
        format!("{}{}", if q.change() >= 0.0 { "+" } else { "\u{2212}" }, price(q.change().abs()))
    }

    /// One symbol on glass (small, or the top of a large one, down to `end`): its name and how it changed over the
    /// chart, the price large and thin.
    #[allow(clippy::too_many_arguments)]
    fn glass_quote(&self, dc: &Dc, w: &Widget, q: &data::Quote, rc: Rect, large: bool, (k, end): (f32, f32), old: Option<String>, look: &Look) -> r::R<()> {
        let c = if q.change() >= 0.0 { look.up } else { look.down };
        let (x, right) = (EDGE, rc.w - EDGE);
        let h = if large && self.moves(w) { ease_out(self.anim_t(w.id, "head")) } else { 1.0 };
        self.row_in(dc, Rect::new(0.0, 0.0, rc.w, 100.0), h, || {
            let ch = self.text(dc, &Self::changed(q), Face::Text, 13.0, 600, right, 27.0, 1.0, 72.0, c)?;
            self.text(dc, &pct(q), Face::Text, 13.0, 600, right, 44.0, 1.0, 72.0, c)?;
            let s = self.way_sign(dc, q.change() >= 0.0, x, 27.0, c)?;
            self.text(dc, title(q), Face::Text, 14.0, 600, x + s, 27.0, 0.0, right - ch - 6.0 - x - s, look.fg)?;
            let under = old.as_deref().unwrap_or(if q.symbol.starts_with('^') { &q.symbol } else { &q.name });
            self.text(dc, under, Face::Text, 12.0, 400, x, 44.0, 0.0, right - x - 58.0, look.fg2)?;
            let said = price(q.price);
            // (As large as there is room for it.)
            let size = (40.0_f32).min(40.0 * (right - x) / self.text_width(&said, Face::Display, 40.0, 300).max(1.0));
            let (at, base, align) = if large { (x, 90.0, 0.0) } else { (right, rc.h - 17.0, 1.0) };
            let pw = self.text_width(&said, Face::Display, size, 300);
            self.flash_behind(dc, q, Rect::new(at - pw * align - 4.0, base - size * 0.8, pw + 8.0, size * 0.9), look)?;
            self.figure(dc, &said, size, 300, at, base, align, right - x + 1.0, look.fg)?;
            if large {
                self.text(dc, &q.currency, Face::Text, 12.0, 400, x + pw + 8.0, base, 0.0, 60.0, look.fg2)?;
            }
            Ok(())
        })?;
        // (Its line is 2 wide.)
        let (cx, wide) = (x + 1.0, right - x - 2.0);
        let chart = if large { Rect::new(cx, 108.0, wide, end - 122.0) } else { Rect::new(cx, 58.0, wide, rc.h - 58.0 - 58.0) };
        self.row_in(dc, chart, k, || self.spark(dc, q, chart, c, true, look))
    }

    /// A row of several on glass: `line`, a thin one over it, to the edge.
    fn glass_quote_row(&self, dc: &Dc, q: &data::Quote, row: Rect, line: bool, old: Option<&str>, look: &Look) -> r::R<()> {
        let c = if q.change() >= 0.0 { look.up } else { look.down };
        let (x, right, mid) = (row.x + EDGE / 2.0, row.right() - EDGE / 2.0, row.y + row.h / 2.0);
        if line {
            self.glass_line(dc, x, row.right() + EDGE / 2.0, row.y, look)?;
        }
        let s = self.way_sign(dc, q.change() >= 0.0, x, mid - 3.5, c)?;
        let chart = Rect::new(x + (right - x) * 0.56, mid - 11.0, 64.0, 22.0);
        self.text(dc, title(q), Face::Text, 14.0, 600, x + s, mid - 3.5, 0.0, chart.x - 10.0 - x - s, look.fg)?;
        let under = old.unwrap_or(if q.symbol.starts_with('^') { &q.symbol } else { &q.name });
        self.text(dc, under, Face::Text, 12.0, 400, x, mid + 13.5, 0.0, chart.x - 10.0 - x, look.fg2)?;
        self.spark(dc, q, chart, c, false, look)?;
        let said = price(q.price);
        let pw = self.text_width(&said, Face::Text, 14.0, 600);
        self.flash_behind(dc, q, Rect::new(right - pw - 4.0, mid - 18.0, pw + 8.0, 20.0), look)?;
        self.text(dc, &said, Face::Text, 14.0, 600, right, mid - 3.5, 1.0, 72.0, look.fg)?;
        self.text(dc, &pct(q), Face::Text, 12.0, 600, right, mid + 13.5, 1.0, 72.0, c).map(|_| ())
    }

    /// The price as the widget's figure, in the middle of the line `cy`. Its width.
    fn stock_price(&self, dc: &Dc, q: &data::Quote, x: f32, cy: f32, room: f32, look: &Look) -> r::R<f32> {
        let said = price(q.price);
        let size = if self.win_width(&said, Type::Title) <= room { Type::Title } else { Type::Subtitle };
        self.flash_behind(dc, q, Rect::new(x - 4.0, cy - 16.0, self.win_width(&said, size) + 8.0, 32.0), look)?;
        self.win_text(dc, &said, size, x, cy, 0.0, room, look.fg)
    }

    /// The symbol and, as far as there is room, whose it is.
    fn quote_name(&self, dc: &Dc, q: &data::Quote, x: f32, cy: f32, room: f32, look: &Look) -> r::R<()> {
        let w = self.win_text(dc, title(q), Type::Strong, x, cy, 0.0, room, look.fg)? + 8.0;
        if !q.symbol.starts_with('^') && room - w > 24.0 {
            self.win_text(dc, &q.name, Type::Caption, x + w, cy + 0.7, 0.0, room - w, look.fg2)?;
        }
        Ok(())
    }

    /// What `f` draws, coming in (`e` 0…1): fading in, rising into place.
    fn row_in(&self, dc: &Dc, at: Rect, e: f32, f: impl FnOnce() -> r::R<()>) -> r::R<()> {
        self.coming_in(dc, at.inflate(12.0), e, 0.0, 8.0, f)
    }

    /// A price that just changed: a glow of its color behind it, fading.
    fn flash_behind(&self, dc: &Dc, q: &data::Quote, at: Rect, look: &Look) -> r::R<()> {
        let Some((t0, up)) = self.wid.flash.get(&q.symbol) else { return Ok(()) };
        let t = t0.gone() / FLASH_S;
        if t >= 1.0 {
            return Ok(());
        }
        let a = if t < 0.08 { t / 0.08 } else { 1.0 - ease_out((t - 0.08) / 0.92) };
        let c = if *up { look.up } else { look.down };
        r::fill_round(dc, super::gfx::rf(at), look.button_rad(at), alpha(c, 0.3 * a))
    }

    /// A row: the symbol and name on the left (under each other where there is room), the day's line, the price and how it changed.
    #[allow(clippy::too_many_arguments)]
    fn quote_row(&self, dc: &Dc, q: &data::Quote, row: Rect, look: &Look) -> r::R<()> {
        let c = if q.change() >= 0.0 { look.up } else { look.down };
        let (x, right, mid) = (row.x + EDGE / 2.0, row.right() - EDGE / 2.0, row.y + row.h / 2.0);
        if row.h < ROW_L || q.symbol.starts_with('^') || q.name.is_empty() {
            self.quote_name(dc, q, x, mid, 118.0, look)?;
        } else {
            self.win_text(dc, title(q), Type::Strong, x, mid - 8.0, 0.0, 118.0, look.fg)?;
            self.win_text(dc, &q.name, Type::Caption, x, mid + 9.0, 0.0, 118.0, look.fg2)?;
        }
        self.spark(dc, q, Rect::new(x + 128.0, mid - 9.0, 52.0, 18.0), c, false, look)?;
        self.win_text(dc, &pct(q), Type::Caption, right, mid + 0.7, 1.0, 56.0, c)?;
        let said = price(q.price);
        let pw = self.win_width(&said, Type::Strong);
        self.flash_behind(dc, q, Rect::new(right - 60.0 - pw - 4.0, mid - 10.0, pw + 8.0, 20.0), look)?;
        self.win_text(dc, &said, Type::Strong, right - 60.0, mid, 1.0, 72.0, look.fg).map(|_| ())
    }

    /// The day's prices as a line (filled under it), the close before as a dotted line. Drawn
    /// as far as `k` (0…1: drawing itself, a dot at its head); then, while its market is open, a
    /// dot pulsing at its end.
    #[allow(clippy::too_many_arguments)]
    fn spark(&self, dc: &Dc, q: &data::Quote, at: Rect, c: Color, area: bool, look: &Look) -> r::R<()> {
        let s = &q.series;
        if s.len() < 2 {
            return Ok(());
        }
        // (The glow of the dot at its end stays inside too.)
        let dot = if area { 3.0 } else { 2.2 };
        // (On glass it has none: its line ends where the day is.)
        let at = if look.glass { at } else { Rect::new(at.x, at.y, at.w - dot * GLOW, at.h) };
        let prev = q.prev as f32;
        let lo = s.iter().copied().fold(prev, f32::min);
        let hi = s.iter().copied().fold(prev, f32::max);
        let span = (hi - lo).max(1e-6);
        // (A day has 78 five-minute prices: a day not over yet fills the line part way.)
        let n = s.len().max(78) as f32;
        let pt = |i: usize, v: f32| (at.x + i as f32 / (n - 1.0) * at.w, at.y + (1.0 - (v - lo) / span) * at.h);
        let pts: Vec<(f32, f32)> = s.iter().enumerate().map(|(i, v)| pt(i, *v)).collect();
        let f = &self.gpu.factory;
        let py = pt(0, prev).1;
        dc.stroke(Shape::Line(at.x, py, at.right(), py), if look.glass { alpha(c, 0.55) } else { alpha(look.fg3, 0.8) }, 1.0, Some(&self.gpu.dash))?;
        let end = pts.last().copied().unwrap_or((at.x, at.y));
        if area || look.glass {
            let mut poly = pts.clone();
            poly.push((end.0, at.bottom()));
            poly.push((at.x, at.bottom()));
            let g = polyline(f, &poly, true)?;
            let br = Paint::linear(0.0, at.y, 0.0, at.bottom(), &[(0.0, alpha(c, if look.glass { 0.55 } else { 0.28 })), (1.0, alpha(c, 0.0))]);
            super::gfx::fill(dc, &g, &br)?;
        }
        let g = polyline(f, &pts, false)?;
        super::gfx::stroke_c(dc, &g, c, if area { 1.8 } else { 1.5 }, &self.shapes()?.round)?;
        // (Its market open: a dot at its end, with a glow.)
        if look.glass {
            return Ok(());
        }
        if q.live {
            fill_circle(dc, end.0, end.1, dot * GLOW, alpha(c, 0.25))?;
            fill_circle(dc, end.0, end.1, dot, c)?;
        } else if area {
            fill_circle(dc, end.0, end.1, dot - 0.5, c)?;
        }
        Ok(())
    }
}

fn fill_circle(dc: &Dc, x: f32, y: f32, rad: f32, c: Color) -> r::R<()> {
    r::fill_round(dc, r::rect(x - rad, y - rad, 2.0 * rad, 2.0 * rad), rad, c)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_symbol_can_be_scrolled_to() {
        for (size, h, glass) in [("m", 164.0, false), ("l", 344.0, false), ("m", 164.0, true), ("l", 344.0, true)] {
            for n in 1..=8 {
                let rc = Rect::new(0.0, 0.0, 344.0, h);
                let list = List::new(size, rc, n, 0, glass).unwrap();
                assert_eq!(list.of.len(), if size == "l" { n - 1 } else { n });
                let Some(last) = list.of.len().checked_sub(1) else { continue };
                let row = list.at(last, list.max());
                assert!(row.bottom() <= list.view.bottom() + 0.01 && row.y >= list.view.y - 0.01, "{size} {n}: {row:?} in {:?}", list.view);
                // The rows leave room for the scroll bar once there is one.
                assert_eq!(row.right() < rc.w - EDGE, list.max() > 0.0 && !glass, "{size} {n}");
            }
        }
    }

    #[test]
    fn prices_are_old_only_once_they_could_not_be_fetched_again() {
        let mut f = super::super::Fetched::<u8> { at: 5, ..Default::default() };
        assert_eq!(f.old(), None);
        f.err = Some("HTTP 500".into());
        assert_eq!(f.old(), None);
        f.got = Some(1);
        assert_eq!(f.old(), Some(5));
        f.err = None;
        assert_eq!(f.old(), None);
    }
}
