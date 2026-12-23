//! Stock prices: a symbol's price, its change today and a line of the day's prices (small),
//! three rows (medium), or one large with its chart over the others (large). A click on a row
//! makes it the large one. The line draws itself when the prices come (and its rows come in one
//! after another); a price that changes flashes green or red; an open market's line ends in a
//! pulsing dot.

use super::gfx::{alpha, polyline, Face};
use super::sources::{self, StocksFrom};
use super::{data, size_of, Look, Part, FLASH_S};
use crate::app::{ease_out, App};
use deskboxes_core::{Rect, SourceSettings, Widget};
use deskboxes_render::{self as r, rgba, Color, Dc, Paint, Shape};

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

/// How long a chart takes to draw itself (and its rows to come in).
pub const DRAW_S: f32 = 1.1;
/// A large widget's rows of the other symbols.
const ROW_L: f32 = 44.0;

/// Where a large widget's rows of the other symbols start: under the chart, low enough that
/// the rows end at its bottom (three at most).
fn rows_top(n: usize, h: f32) -> f32 {
    h - 8.0 - n.saturating_sub(1).min(3) as f32 * ROW_L
}

/// The live dot's pulse: 0…1, again every 1.8 s.
fn pulse_phase() -> f32 {
    let ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
    (ms % 1800) as f32 / 1800.0
}

impl App {
    /// Its prices' key: the source and the symbols.
    pub(super) fn quotes_key(&self, w: &Widget) -> String {
        format!("{}|{}", self.settings.sources.stocks, symbols(w, &self.settings.sources).join(","))
    }

    /// What it waits for from the user: a source, its key, or another key (the one given was
    /// turned away). The whole widget then opens Settings › Widgets.
    fn stocks_wants(&self, w: &Widget) -> Option<(&'static str, &'static str)> {
        let l = self.lang;
        let from = StocksFrom::of(&self.settings.sources);
        let (got, err) = self.quotes_of(w);
        if from == StocksFrom::Nothing {
            Some((deskboxes_i18n::t(l, deskboxes_i18n::S::WChooseWherePricesComeFrom), deskboxes_i18n::t(l, deskboxes_i18n::S::WInSettingsWidgets)))
        } else if from.wants_key() {
            Some((deskboxes_i18n::t(l, deskboxes_i18n::S::WAddYourKeyForPrices), deskboxes_i18n::t(l, deskboxes_i18n::S::WInSettingsWidgets)))
        } else if got.is_none() && err.map(sources::key_refused).unwrap_or(false) {
            Some((deskboxes_i18n::t(l, deskboxes_i18n::S::WTheKeyWasNotAccepted), deskboxes_i18n::t(l, deskboxes_i18n::S::WCheckItInSettingsWidgets)))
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

    /// Whether one of widget `w`'s markets is open (its line has a live dot).
    pub(super) fn stocks_live(&self, w: &Widget) -> bool {
        let Some(q) = self.quotes_of(w).0 else { return false };
        let live = |x: &data::Quote| x.live && x.series.len() >= 2;
        match size_of(w) {
            "s" => q.get(self.picked(w, q.len())).is_some_and(live),
            "m" => q.iter().take(3).any(live),
            _ => {
                let selected = self.picked(w, q.len());
                q.get(selected).is_some_and(live) || q.iter().enumerate().filter(|(i, _)| *i != selected).take(3).any(|(_, x)| live(x))
            }
        }
    }

    fn picked(&self, w: &Widget, n: usize) -> usize {
        w.opt("pick").parse::<usize>().unwrap_or(0).min(n.saturating_sub(1))
    }

    pub(super) fn stocks_parts(&self, w: &Widget, rc: Rect) -> Vec<(Rect, Part)> {
        if self.stocks_wants(w).is_some() {
            return vec![(rc, Part::Setup)];
        }
        let (Some(q), _) = self.quotes_of(w) else { return vec![] };
        match size_of(w) {
            "l" => {
                let sel = self.picked(w, q.len());
                let top = rows_top(q.len(), rc.h);
                (0..q.len()).filter(|i| *i != sel).take(3).enumerate().map(|(k, i)| (Rect::new(0.0, top + k as f32 * ROW_L, rc.w, ROW_L), Part::Row(i))).collect()
            }
            _ => vec![],
        }
    }

    pub(super) fn paint_stocks(&self, dc: &Dc, w: &Widget, rc: Rect, look: &Look) -> r::R<()> {
        let l = self.lang;
        let (got, err) = self.quotes_of(w);
        if let Some((t, t2)) = self.stocks_wants(w) {
            self.widget_mark(dc, "\u{E9D2}", rc.w / 2.0, rc.h / 2.0 - 20.0 - self.widget_hot(w.id, Part::Setup) * 2.0, look)?;
            self.text(dc, t, Face::Text, 13.5, 600, rc.w / 2.0, rc.h / 2.0 + 25.0, 0.5, rc.w - 24.0, look.fg)?;
            self.text(dc, t2, Face::Text, 12.0, 400, rc.w / 2.0, rc.h / 2.0 + 44.0, 0.5, rc.w - 24.0, look.fg2)?;
            return Ok(());
        }
        let Some(qs) = got.filter(|q| !q.is_empty()) else {
            let t = if err.is_some() { deskboxes_i18n::t(l, deskboxes_i18n::S::WCanTGetPrices) } else { deskboxes_i18n::t(l, deskboxes_i18n::S::WGettingPrices) };
            self.widget_mark(dc, "\u{E9D2}", rc.w / 2.0, rc.h / 2.0 - 15.0, look)?;
            self.text(dc, t, Face::Text, 13.0, 400, rc.w / 2.0, rc.h / 2.0 + 30.0, 0.5, rc.w - 24.0, look.fg2)?;
            return Ok(());
        };
        let p = 16.0;
        let mv = self.moves(w);
        // How far the chart has drawn itself (and the rows come in, one after another).
        let t = if mv { self.anim_t(w.id, "chart") } else { 1.0 };
        let k = ease_out(t);
        let row_in = |i: usize| if mv { ease_out(((t * DRAW_S - 0.1 - i as f32 * 0.09) / 0.45).clamp(0.0, 1.0)) } else { 1.0 };
        let color = |q: &data::Quote| if q.change() >= 0.0 { look.up } else { look.down };
        match size_of(w) {
            "s" => {
                let q = &qs[self.picked(w, qs.len())];
                self.text(dc, title(q), Face::Text, 14.0, 600, p, 30.0, 0.0, rc.w - 2.0 * p - 14.0, look.fg)?;
                if !q.symbol.starts_with('^') {
                    self.text(dc, &q.name, Face::Text, 12.0, 400, p, 47.0, 0.0, rc.w - 2.0 * p, look.fg2)?;
                }
                let pw = self.text_width(&price(q.price), Face::Display, 26.0, 600);
                self.flash_behind(dc, q, Rect::new(p - 5.0, 84.0 - 21.0, pw + 10.0, 26.0), look)?;
                self.text(dc, &price(q.price), Face::Display, 26.0, 600, p, 84.0, 0.0, rc.w - 2.0 * p, look.fg)?;
                self.text(dc, &pct(q), Face::Text, 13.0, 600, p, 104.0, 0.0, rc.w - 2.0 * p, color(q))?;
                self.spark(dc, q, Rect::new(p, 116.0, rc.w - 2.0 * p, 32.0), color(q), true, look, k, mv)
            }
            "m" => {
                let rh = (rc.h - 16.0) / 3.0;
                for (i, q) in qs.iter().take(3).enumerate() {
                    let y = 8.0 + i as f32 * rh;
                    if i > 0 {
                        r::fill_rect(dc, r::rect(p, y, rc.w - 2.0 * p, 1.0), look.line)?;
                    }
                    self.row_in(dc, Rect::new(p, y, rc.w - 2.0 * p, rh), row_in(i), || self.quote_row(dc, q, Rect::new(p, y, rc.w - 2.0 * p, rh), look, k, mv))?;
                }
                Ok(())
            }
            _ => {
                let sel = self.picked(w, qs.len());
                let q = &qs[sel];
                // (Another one picked: its name and price come in.)
                let h = if mv { ease_out(self.anim_t(w.id, "head")) } else { 1.0 };
                self.row_in(dc, Rect::new(0.0, 0.0, rc.w, 96.0), h, || {
                    self.text(dc, title(q), Face::Text, 15.0, 600, p, 32.0, 0.0, rc.w - 2.0 * p - 30.0, look.fg)?;
                    if !q.symbol.starts_with('^') {
                        self.text(dc, &q.name, Face::Text, 12.0, 400, p, 49.0, 0.0, rc.w / 2.0, look.fg2)?;
                    }
                    let pw = self.text_width(&price(q.price), Face::Display, 30.0, 600);
                    self.flash_behind(dc, q, Rect::new(p - 6.0, 86.0 - 24.0, pw + 12.0, 30.0), look)?;
                    self.text(dc, &price(q.price), Face::Display, 30.0, 600, p, 86.0, 0.0, rc.w / 2.0, look.fg)?;
                    let ch = format!("{}{}  {}", if q.change() >= 0.0 { "+" } else { "\u{2212}" }, price(q.change().abs()), pct(q));
                    self.text(dc, &ch, Face::Text, 13.0, 600, p + pw + 10.0, 86.0, 0.0, rc.w - pw - 2.0 * p, color(q))?;
                    self.text(dc, &q.currency, Face::Small, 11.0, 400, rc.w - p, 86.0, 1.0, 60.0, look.fg3)?;
                    Ok(())
                })?;
                // (Fewer than three others: the chart takes their room.)
                let top = rows_top(qs.len(), rc.h);
                self.spark(dc, q, Rect::new(p, 104.0, rc.w - 2.0 * p, top - 118.0), color(q), true, look, k, mv)?;
                for (n, (i, q)) in qs.iter().enumerate().filter(|(i, _)| *i != sel).take(3).enumerate() {
                    let y = top + n as f32 * ROW_L;
                    r::fill_rect(dc, r::rect(p, y, rc.w - 2.0 * p, 1.0), look.line)?;
                    let hot = self.widget_hot(w.id, Part::Row(i));
                    if hot > 0.0 {
                        r::fill_round(dc, r::rect(p - 6.0, y + 3.0, rc.w - 2.0 * p + 12.0, ROW_L - 6.0), 6.0, alpha(look.fg, 0.06 * hot))?;
                    }
                    let row = Rect::new(p, y, rc.w - 2.0 * p, ROW_L);
                    self.row_in(dc, row, row_in(n + 1), || self.quote_row(dc, q, row, look, k, mv))?;
                }
                Ok(())
            }
        }
    }

    /// What `f` draws, coming in (`e` 0…1): fading in, rising into place.
    fn row_in(&self, dc: &Dc, at: Rect, e: f32, f: impl FnOnce() -> r::R<()>) -> r::R<()> {
        self.coming_in(dc, at.inflate(12.0), e, 0.0, 8.0, f)
    }

    /// A price that just changed: a glow of its color behind it, fading.
    fn flash_behind(&self, dc: &Dc, q: &data::Quote, at: Rect, look: &Look) -> r::R<()> {
        let Some((t0, up)) = self.wid.flash.get(&q.symbol) else { return Ok(()) };
        let t = t0.elapsed().as_secs_f32() / FLASH_S;
        if t >= 1.0 {
            return Ok(());
        }
        let a = if t < 0.08 { t / 0.08 } else { 1.0 - ease_out((t - 0.08) / 0.92) };
        let c = if *up { look.up } else { look.down };
        r::fill_round(dc, super::gfx::rf(at), 5.0, alpha(c, 0.3 * a))
    }

    /// A row: the symbol and name on the left, the day's line, the price over a pill with the
    /// change on the right; the two lines of each side on the same baselines, the whole in the
    /// row's middle.
    #[allow(clippy::too_many_arguments)]
    fn quote_row(&self, dc: &Dc, q: &data::Quote, row: Rect, look: &Look, k: f32, mv: bool) -> r::R<()> {
        let up = q.change() >= 0.0;
        let c = if up { look.up } else { look.down };
        let mid = row.y + row.h / 2.0;
        // (The price's digits, 5 apart, then an 18 high pill: 33 high, its middle the row's.)
        let (top_base, low_base, pill_y) = (mid - 6.5, mid + 11.4, mid - 1.5);
        let index = q.symbol.starts_with('^');
        self.text(dc, title(q), Face::Text, 13.5, 600, row.x, if index { mid + 4.8 } else { top_base }, 0.0, 110.0, look.fg)?;
        if !index {
            self.text(dc, &q.name, Face::Text, 11.5, 400, row.x, low_base, 0.0, 110.0, look.fg2)?;
        }
        self.spark(dc, q, Rect::new(row.x + 122.0, mid - 12.0, 76.0, 24.0), c, true, look, k, mv)?;
        let rx = row.right();
        let pr = price(q.price);
        let pw = self.text_width(&pr, Face::Text, 13.5, 600);
        self.flash_behind(dc, q, Rect::new(rx - pw - 5.0, top_base - 12.5, pw + 10.0, 16.0), look)?;
        self.text(dc, &pr, Face::Text, 13.5, 600, rx, top_base, 1.0, 100.0, look.fg)?;
        // (The change in white on green or red, as Windows' widgets show it.)
        let t = pct(q);
        let tw = self.text_width(&t, Face::Text, 11.0, 600);
        let pill = Rect::new(rx - tw - 12.0, pill_y, tw + 12.0, 18.0);
        let fill: Color = if look.light { c } else { alpha(c, 0.9) };
        r::fill_round(dc, super::gfx::rf(pill), 5.0, fill)?;
        let on = if look.light { rgba(255, 255, 255, 1.0) } else { rgba(0, 0, 0, 0.85) };
        self.text(dc, &t, Face::Text, 11.0, 600, pill.x + 6.0, low_base + 1.5, 0.0, tw + 2.0, on)?;
        Ok(())
    }

    /// The day's prices as a line (filled under it), the close before as a dotted line. Drawn
    /// as far as `k` (0…1: drawing itself, a dot at its head); then, while its market is open, a
    /// dot pulsing at its end.
    #[allow(clippy::too_many_arguments)]
    fn spark(&self, dc: &Dc, q: &data::Quote, at: Rect, c: Color, area: bool, look: &Look, k: f32, mv: bool) -> r::R<()> {
        let s = &q.series;
        if s.len() < 2 || k <= 0.0 {
            return Ok(());
        }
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
        dc.stroke(Shape::Line(at.x, py, at.right(), py), alpha(look.fg3, 0.8 * k), 1.0, Some(&self.gpu.dash))?;
        let end = pts.last().copied().unwrap_or((at.x, at.y));
        let head_x = at.x + (end.0 - at.x) * k;
        r::push_clip(dc, r::rect(at.x - 4.0, at.y - 6.0, head_x - at.x + 4.0, at.h + 12.0));
        let res = (|| {
            if area {
                let mut poly = pts.clone();
                poly.push((end.0, at.bottom()));
                poly.push((at.x, at.bottom()));
                let g = polyline(f, &poly, true)?;
                let br = Paint::linear(0.0, at.y, 0.0, at.bottom(), &[(0.0, alpha(c, 0.28)), (1.0, alpha(c, 0.0))]);
                super::gfx::fill(dc, &g, &br)?;
            }
            let g = polyline(f, &pts, false)?;
            let sh = self.shapes()?;
            super::gfx::stroke_c(dc, &g, c, if area { 1.8 } else { 1.5 }, &sh.round)
        })();
        r::pop_clip(dc);
        res?;
        // The head: where the line has got to (between its two prices there).
        let hy = pts.windows(2).find(|w| w[1].0 >= head_x).map(|w| {
            let u = ((head_x - w[0].0) / (w[1].0 - w[0].0).max(1e-3)).clamp(0.0, 1.0);
            w[0].1 + (w[1].1 - w[0].1) * u
        });
        let hy = hy.unwrap_or(end.1);
        let dot = if area { 3.0 } else { 2.2 };
        if k < 1.0 {
            fill_circle(dc, head_x, hy, dot * 2.4, alpha(c, 0.25))?;
            fill_circle(dc, head_x, hy, dot, c)?;
        } else if q.live {
            if mv {
                let ph = pulse_phase();
                fill_circle(dc, end.0, end.1, dot + dot * 3.2 * ease_out(ph), alpha(c, 0.42 * (1.0 - ph)))?;
            }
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
