//! Drawing widgets: their own surface (glass, a solid color or nothing; corners, border, shadow;
//! no title bar), then each kind in its style with its options.

use super::*;
use crate::app::{accent, ease_out, radius};
use deskboxes_render::rgba;

/// How long a photo takes to change (its transition), and the customize button to fade in.
pub(super) const CHANGE_S: f32 = 0.8;
pub(super) const HOVER_S: f32 = 0.15;
const PAD: f32 = 14.0;

/// How a widget's text and marks look on its surface.
#[derive(Clone)]
pub(crate) struct Ink {
    pub fg: Color,
    pub dim: Color,
    pub faint: Color,
    pub accent: Color,
    pub up: Color,
    pub down: Color,
    pub red: Color,
    /// Dark text (on a light ground).
    pub dark: bool,
    /// Text with a shadow (on the bare wallpaper).
    pub shadow: bool,
    pub font: usize,
    /// The weight of the big numbers.
    pub big: i32,
    /// The small text's scale.
    pub k: f32,
}

impl Ink {
    /// The same ink on a ground of its own (a clock face, a page, a sky): contrasting with it.
    fn on(&self, dark_text: bool) -> Ink {
        let fg = if dark_text { rgba(20, 20, 20, 0.92) } else { rgba(255, 255, 255, 1.0) };
        Ink { fg, dim: with_a(fg, 0.62), faint: with_a(fg, 0.14), dark: dark_text, shadow: false, red: red(dark_text), up: up(dark_text), down: down(dark_text), ..self.clone() }
    }
}

fn red(dark_text: bool) -> Color {
    if dark_text {
        rgba(196, 43, 28, 1.0)
    } else {
        rgba(255, 128, 116, 1.0)
    }
}

fn up(dark_text: bool) -> Color {
    if dark_text {
        rgba(16, 124, 16, 1.0)
    } else {
        rgba(108, 203, 95, 1.0)
    }
}

fn down(dark_text: bool) -> Color {
    if dark_text {
        rgba(196, 43, 28, 1.0)
    } else {
        rgba(255, 153, 164, 1.0)
    }
}

fn lum(c: Color) -> f32 {
    0.2126 * c.r + 0.7152 * c.g + 0.0722 * c.b
}

fn col(c: Rgba) -> Color {
    rgba(c.r, c.g, c.b, 1.0)
}

/// A soft shadow under a rounded rectangle (layers growing outward, a little lower).
pub(crate) fn soft_shadow(dc: &r::Dc, rr: Rect, radius: f32, strength: f32) -> r::R<()> {
    for i in 1..=7 {
        let g = i as f32 * 1.6;
        r::fill_round(dc, rf(rr.inflate(g).offset(0.0, 1.5 + i as f32 * 0.7)), radius + g, rgba(0, 0, 0, strength / 7.0 * (1.0 - i as f32 / 9.0)))?;
    }
    Ok(())
}

fn soft_shadow_circle(dc: &r::Dc, cx: f32, cy: f32, rad: f32, strength: f32) -> r::R<()> {
    for i in 1..=7 {
        let g = i as f32 * 1.6;
        r::fill_ellipse(dc, cx, cy + 1.5 + i as f32 * 0.7, rad + g, rad + g, rgba(0, 0, 0, strength / 7.0 * (1.0 - i as f32 / 9.0)))?;
    }
    Ok(())
}

pub(super) struct MonthLay {
    pub title: Rect,
    pub prev: Rect,
    pub next: Rect,
    pub band: Option<Rect>,
    pub wd_y: f32,
    pub grid: Rect,
    /// The week numbers' column.
    pub weeks: Option<f32>,
    pub start: i64,
    pub footer: Option<Rect>,
}

pub(super) struct DayLay {
    pub back: Rect,
    pub title: Rect,
    pub rows: Vec<(Rect, Mark)>,
    pub add: Rect,
}

#[derive(Clone, Copy, PartialEq)]
enum Sky {
    Clear,
    Part,
    Cloud,
    Fog,
    Drizzle,
    Rain,
    Snow,
    Storm,
}

fn sky(code: u32) -> Sky {
    match code {
        0 => Sky::Clear,
        1 | 2 => Sky::Part,
        45 | 48 => Sky::Fog,
        51..=57 => Sky::Drizzle,
        61..=67 | 80..=82 => Sky::Rain,
        71..=77 | 85 | 86 => Sky::Snow,
        95..=99 => Sky::Storm,
        _ => Sky::Cloud,
    }
}

/// What the weather is, in words.
fn weather_words(code: u32, l: Lang) -> &'static str {
    match code {
        0 => tr(l, "Bezchmurnie", "Clear"),
        1 => tr(l, "Przeważnie pogodnie", "Mostly clear"),
        2 => tr(l, "Częściowe zachmurzenie", "Partly cloudy"),
        3 => tr(l, "Pochmurno", "Overcast"),
        45 | 48 => tr(l, "Mgła", "Fog"),
        51..=57 => tr(l, "Mżawka", "Drizzle"),
        61..=67 => tr(l, "Deszcz", "Rain"),
        71..=77 => tr(l, "Śnieg", "Snow"),
        80..=82 => tr(l, "Przelotny deszcz", "Showers"),
        85 | 86 => tr(l, "Przelotny śnieg", "Snow showers"),
        95..=99 => tr(l, "Burza", "Thunderstorm"),
        _ => "",
    }
}

fn deg(t: f32) -> String {
    format!("{}°", t.round() as i32).replace('-', "\u{2212}")
}

fn money(v: f64) -> String {
    let s = if v.abs() >= 1000.0 { format!("{v:.0}") } else { format!("{v:.2}") };
    // Thousands apart, as prices are read.
    let (int, frac) = s.split_once('.').map(|(a, b)| (a.to_string(), format!(".{b}"))).unwrap_or((s.clone(), String::new()));
    let neg = int.starts_with('-');
    let digits: Vec<char> = int.trim_start_matches('-').chars().collect();
    let mut out = String::new();
    for (i, c) in digits.iter().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push('\u{202F}');
        }
        out.push(*c);
    }
    format!("{}{out}{frac}", if neg { "\u{2212}" } else { "" })
}

impl App {
    // ------------------------------------------------------------------ the surface

    /// How text looks on widget `b` (from its background, color and options).
    pub(crate) fn ink_for(&self, b: &BoxModel, w: &Widget) -> Ink {
        let bg = App::wopt(w, "bg");
        let op = b.style.opacity.clamp(0.0, 1.0);
        let dark = match App::wopt(w, "ink").as_str() {
            "black" => true,
            "white" => false,
            _ if bg == "none" => false,
            _ => match b.style.color {
                Some(c) => lum(col(c)) > 0.6 && op >= 0.35,
                None => self.light && op >= 0.35,
            },
        };
        let fg = if dark { rgba(0, 0, 0, 0.9) } else { rgba(255, 255, 255, 1.0) };
        let accent = parse_hex(w.opt("accent")).map(col).unwrap_or_else(|| {
            let (r_, g, b_) = accent();
            rgba(r_, g, b_, 1.0)
        });
        Ink {
            fg,
            dim: with_a(fg, 0.62),
            faint: with_a(fg, 0.14),
            accent,
            up: up(dark),
            down: down(dark),
            red: red(dark),
            dark,
            shadow: bg == "none" && !dark,
            font: FONTS.iter().position(|f| f.0 == w.opt("font")).unwrap_or(0),
            big: match App::wopt(w, "weight").as_str() {
                "thin" => 300,
                "bold" => 700,
                _ => 450,
            },
            k: match App::wopt(w, "tsize").as_str() {
                "s" => 0.88,
                "l" => 1.16,
                _ => 1.0,
            },
        }
    }

    fn wradius(w: &Widget, r0: Rect) -> f32 {
        w.opt("radius").parse::<f32>().unwrap_or_else(|_| radius()).clamp(0.0, 40.0).min(r0.w.min(r0.h) / 2.0)
    }

    pub(crate) fn paint_widget(&self, dc: &r::Dc, b: &BoxModel, rect: Rect, _light: bool) -> r::R<()> {
        let Some(w) = b.widget.as_ref() else { return Ok(()) };
        let ink = self.ink_for(b, w);
        let rad = App::wradius(w, rect);
        self.paint_surface(dc, b, w, rect, rad)?;
        r::push_clip(dc, rf(rect.inflate(14.0)));
        let res = match w.kind.as_str() {
            "clock" => self.paint_clock(dc, b, w, rect, &ink),
            "calendar" => self.paint_calendar(dc, b, w, rect, &ink, rad),
            "weather" => self.paint_weather(dc, b, w, rect, &ink, rad),
            "photos" => self.paint_photos(dc, b, w, rect, &ink, rad),
            _ => self.paint_stocks(dc, b, w, rect, &ink),
        };
        r::pop_clip(dc);
        res?;
        self.paint_gear(dc, b.id, rect)
    }

    fn paint_surface(&self, dc: &r::Dc, b: &BoxModel, w: &Widget, rect: Rect, rad: f32) -> r::R<()> {
        let bg = App::wopt(w, "bg");
        let op = b.style.opacity.clamp(0.0, 1.0);
        let auto_tint = if self.light { rgba(0xF3, 0xF3, 0xF3, 1.0) } else { rgba(0x20, 0x20, 0x20, 1.0) };
        let tint = b.style.color.map(col).unwrap_or(auto_tint);
        let lifted = matches!(self.drag, crate::app::Drag::MoveBox { id, .. } if id == b.id);
        if bg != "none" {
            if lifted {
                let k = ease_out(self.move_t0.elapsed().as_secs_f32() / crate::app::LIFT_S);
                soft_shadow(dc, rect, rad, 0.3 * k)?;
            } else if App::on(w, "shadow") {
                soft_shadow(dc, rect, rad, 0.22)?;
            }
        }
        match bg.as_str() {
            "glass" => {
                let blur = b.style.blur;
                if blur < 1.0 {
                    if let Some(wl) = self.above_wall.as_ref().filter(|_| self.is_above()).or(self.wall.as_ref()) {
                        r::fill_with_backdrop(dc, wl, 1.0 / self.scale, self.mon_offset(), rf(rect), rad)?;
                    }
                } else if let Some(bd) = self.backdrops.get(&(blur as i32)) {
                    r::fill_with_backdrop(dc, bd, self.backdrop_down as f32 / self.scale, self.mon_offset(), rf(rect), rad)?;
                }
                let lightish = lum(tint) > 0.6;
                r::fill_round(dc, rf(rect), rad, if lightish { rgba(255, 255, 255, 0.10 + 0.2 * op) } else { rgba(0, 0, 0, 0.10 + 0.2 * op) })?;
                r::fill_round(dc, rf(rect), rad, Color { a: op, ..tint })?;
            }
            "solid" => r::fill_round(dc, rf(rect), rad, Color { a: op.max(0.05), ..tint })?,
            _ => {}
        }
        let border = match App::wopt(w, "border").as_str() {
            "faint" => Some(if lum(tint) > 0.6 && bg != "none" { rgba(0, 0, 0, 0.10) } else { rgba(255, 255, 255, 0.12) }),
            "accent" => Some(self.ink_for(b, w).accent),
            "strong" => Some(if self.ink_for(b, w).dark { rgba(0, 0, 0, 0.5) } else { rgba(255, 255, 255, 0.6) }),
            _ => None,
        };
        if let Some(c) = border {
            r::stroke_round(dc, rf(rect.inflate(-0.5)), (rad - 0.5).max(0.0), c, 1.0)?;
        }
        Ok(())
    }

    /// The customize button, faded in while the widget is pointed at (lit while its panel is open).
    fn paint_gear(&self, dc: &r::Dc, id: u32, rect: Rect) -> r::R<()> {
        let open = self.wid.panel.as_ref().map(|p| p.id == id).unwrap_or(false);
        let a = match self.wid.hover {
            Some((h, t0)) if h == id => ease_out(t0.elapsed().as_secs_f32() / HOVER_S),
            _ if open => 1.0,
            _ => 0.0,
        };
        if a <= 0.01 || rect.w < 90.0 || rect.h < 60.0 {
            return Ok(());
        }
        let g = App::gear_rect(rect);
        let (cx, cy) = (g.x + g.w / 2.0, g.y + g.h / 2.0);
        let bg = if open { with_a(self.ink_accent(), a) } else { rgba(0, 0, 0, 0.42 * a) };
        r::fill_ellipse(dc, cx, cy, g.w / 2.0, g.h / 2.0, bg)?;
        self.draw_icon(dc, "\u{E713}", 13.0, cx, cy, rgba(255, 255, 255, a))
    }

    fn ink_accent(&self) -> Color {
        let (r_, g, b_) = accent();
        rgba(r_, g, b_, 1.0)
    }

    /// Text in a widget, in its font (and shadow).
    #[allow(clippy::too_many_arguments)]
    fn t(&self, dc: &r::Dc, ink: &Ink, s: &str, size: f32, weight: i32, x: f32, y: f32, max_w: f32, align: u8, c: Color) -> r::R<f32> {
        self.draw_str(dc, ink.font, s, size, weight, x, y, max_w, align, c, ink.shadow)
    }

    /// The same, centred on `cy`.
    #[allow(clippy::too_many_arguments)]
    fn tm(&self, dc: &r::Dc, ink: &Ink, s: &str, size: f32, weight: i32, x: f32, cy: f32, max_w: f32, align: u8, c: Color) -> r::R<f32> {
        self.t(dc, ink, s, size, weight, x, cy - size * 0.66, max_w, align, c)
    }

    fn tw(&self, ink: &Ink, s: &str, size: f32, weight: i32) -> f32 {
        self.measure(ink.font, s, size, weight)
    }

    // ------------------------------------------------------------------ the clock

    fn paint_clock(&self, dc: &r::Dc, b: &BoxModel, w: &Widget, r0: Rect, ink: &Ink) -> r::R<()> {
        let n = time_in(w.opt("tz"));
        let t = n.st;
        let (hh, mm, ss) = (t.wHour as u32, t.wMinute as u32, t.wSecond as u32);
        let secs = App::on(w, "seconds");
        let h24 = App::clock_24h(w);
        let time = if h24 { format!("{hh}:{mm:02}") } else { format!("{}:{mm:02}", (hh + 11) % 12 + 1) };
        let ampm = if h24 { "" } else if hh < 12 { "AM" } else { "PM" };
        let z = cal::days(t.wYear as i32, t.wMonth as u32, t.wDay as u32);
        let date = match App::wopt(w, "date").as_str() {
            "none" => String::new(),
            "short" => self.fmt_day(z, tr(self.lang, "ddd, d MMM", "ddd, MMM d")),
            _ => self.long_day(z),
        };
        // Another city: its name and how far ahead it is.
        let city = w.opt("city");
        let place = if city.is_empty() {
            String::new()
        } else if n.ahead == 0 {
            city.to_string()
        } else {
            let h = n.ahead as f32 / 60.0;
            let hs = if n.ahead % 60 == 0 { format!("{}", h.abs() as i32) } else { format!("{:.1}", h.abs()) };
            format!("{city} {}{hs} h", if n.ahead > 0 { "+" } else { "\u{2212}" })
        };
        let sub = [place.as_str(), date.as_str()].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ");
        let (cx, cy) = (r0.x + r0.w / 2.0, r0.y + r0.h / 2.0);
        let k = ink.k;
        match w.style.as_str() {
            "shaped" => {
                // A clock face: the widget's color (or paper), with its marks and hands.
                let rad = (r0.w.min(r0.h) / 2.0 - 8.0).max(10.0);
                let face = b.style.color.map(col).unwrap_or(if self.light { rgba(252, 252, 250, 1.0) } else { rgba(34, 34, 36, 1.0) });
                let fi = ink.on(match App::wopt(w, "ink").as_str() {
                    "black" => true,
                    "white" => false,
                    _ => lum(face) > 0.55,
                });
                if App::on(w, "shadow") {
                    soft_shadow_circle(dc, cx, cy, rad, 0.3)?;
                }
                r::fill_ellipse(dc, cx, cy, rad, rad, face)?;
                r::stroke_ellipse(dc, cx, cy, rad - 0.5, rad - 0.5, fi.faint, 1.0)?;
                let face_style = App::wopt(w, "face");
                for i in 0..60 {
                    let a = i as f32 / 60.0 * std::f32::consts::TAU;
                    let (s, c) = a.sin_cos();
                    let hour = i % 5 == 0;
                    let quarter = i % 15 == 0;
                    match face_style.as_str() {
                        "numbers" if hour => {
                            let nr = rad * 0.8;
                            let num = if i == 0 { 12 } else { i / 5 };
                            self.tm(dc, &fi, &num.to_string(), (rad * 0.17).max(9.0), 500, cx + s * nr, cy - c * nr + rad * 0.015, rad, 1, fi.fg)?;
                        }
                        "numbers" if rad >= 60.0 => {
                            r::fill_ellipse(dc, cx + s * rad * 0.92, cy - c * rad * 0.92, 1.0, 1.0, fi.dim)?;
                        }
                        "minimal" if quarter => {
                            r::line(dc, cx + s * rad * 0.82, cy - c * rad * 0.82, cx + s * rad * 0.92, cy - c * rad * 0.92, fi.fg, (rad * 0.04).max(2.0))?;
                        }
                        "ticks" if hour || rad >= 60.0 => {
                            let (r1, r2) = (rad * if hour { 0.82 } else { 0.88 }, rad * 0.92);
                            r::line(dc, cx + s * r1, cy - c * r1, cx + s * r2, cy - c * r2, if hour { with_a(fi.fg, 0.85) } else { fi.faint }, if hour { (rad * 0.035).max(1.5) } else { 1.0 })?;
                        }
                        _ => {}
                    }
                }
                if !city.is_empty() {
                    self.tm(dc, &fi, &city.to_uppercase(), (rad * 0.1).max(8.0), 700, cx, cy - rad * 0.38, rad * 1.1, 1, fi.dim)?;
                }
                if !date.is_empty() {
                    self.tm(dc, &fi, &self.fmt_day(z, "ddd d").to_uppercase(), (rad * 0.11).max(8.0), 600, cx, cy + rad * 0.4, rad, 1, fi.dim)?;
                }
                let hand = |frac: f32, len: f32, width: f32, c: Color| -> r::R<()> {
                    let (s, co) = (frac * std::f32::consts::TAU).sin_cos();
                    r::line(dc, cx - s * len * 0.14, cy + co * len * 0.14, cx + s * len, cy - co * len, c, width)
                };
                let m = mm as f32 + ss as f32 / 60.0;
                hand(((hh % 12) as f32 + m / 60.0) / 12.0, rad * 0.5, (rad * 0.06).max(3.0), fi.fg)?;
                hand(m / 60.0, rad * 0.74, (rad * 0.04).max(2.0), fi.fg)?;
                if secs {
                    hand(ss as f32 / 60.0, rad * 0.82, (rad * 0.014).max(1.2), ink.accent)?;
                }
                r::fill_ellipse(dc, cx, cy, (rad * 0.05).max(3.0), (rad * 0.05).max(3.0), if secs { ink.accent } else { fi.fg })?;
            }
            "bold" => {
                let wgt = ink.big;
                let size = (r0.h * 0.6).min(r0.w / (time.chars().count() as f32 * 0.58 + if secs { 0.9 } else { 0.0 }));
                let twid = self.tw(ink, &time, size, wgt);
                let sw = if secs { self.tw(ink, &format!("{ss:02}"), size * 0.32, 600) + 6.0 } else { 0.0 };
                let x = cx - (twid + sw) / 2.0;
                self.tm(dc, ink, &time, size, wgt, x, cy + size * 0.08, r0.w, 0, ink.fg)?;
                if secs {
                    self.t(dc, ink, &format!("{ss:02}"), size * 0.32, 600, x + twid + 6.0, cy - size * 0.3, r0.w, 0, ink.accent)?;
                }
                let top = [if city.is_empty() { self.fmt_day(z, "dddd") } else { city.to_string() }, ampm.to_string()].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ");
                self.t(dc, ink, &top.to_uppercase(), 11.0 * k, 700, r0.x + PAD, r0.y + PAD - 4.0, r0.w - 2.0 * PAD - 30.0, 0, ink.dim)?;
                if !date.is_empty() && r0.h > 120.0 {
                    let d = if city.is_empty() { self.fmt_day(z, tr(self.lang, "d MMMM", "MMMM d")) } else { date.clone() };
                    self.t(dc, ink, &d, 12.0 * k, 500, r0.x + PAD, r0.bottom() - PAD - 14.0 * k, r0.w - 2.0 * PAD, 0, ink.dim)?;
                }
            }
            _ => {
                let wgt = ink.big;
                let tail_n = if secs { 1.0 } else { 0.0 } + if ampm.is_empty() { 0.0 } else { 0.9 };
                let sub_h = if sub.is_empty() { 0.0 } else { 22.0 * k };
                let size = ((r0.h - sub_h) * 0.55).min(r0.w / (time.chars().count() as f32 * 0.6 + tail_n));
                let twid = self.tw(ink, &time, size, wgt);
                let tail = format!("{}{}", if secs { format!(":{ss:02}") } else { String::new() }, if ampm.is_empty() { String::new() } else { format!(" {ampm}") });
                let sw = if tail.is_empty() { 0.0 } else { self.tw(ink, &tail, size * 0.38, 400) };
                let block_h = size * 1.05 + sub_h;
                let ty = cy - block_h / 2.0 + size * 0.52;
                let x = cx - (twid + sw) / 2.0;
                self.tm(dc, ink, &time, size, wgt, x, ty, r0.w, 0, ink.fg)?;
                if !tail.is_empty() {
                    self.t(dc, ink, &tail, size * 0.38, 400, x + twid, ty - size * 0.06, r0.w, 0, ink.dim)?;
                }
                if !sub.is_empty() {
                    self.tm(dc, ink, &sub, 13.0 * k, 400, cx, ty + size * 0.55 + 12.0 * k, r0.w - 2.0 * PAD, 1, ink.dim)?;
                }
            }
        }
        Ok(())
    }

    // ------------------------------------------------------------------ the calendar

    fn paper(&self) -> (Color, bool) {
        if self.light {
            (rgba(252, 252, 250, 1.0), true)
        } else {
            (rgba(40, 40, 42, 1.0), false)
        }
    }

    pub(super) fn month_lay(&self, b: &BoxModel, w: &Widget, r0: Rect, v: CalView) -> MonthLay {
        let k = self.ink_for(b, w).k;
        let shaped = w.style == "shaped";
        let head_h = if shaped { (r0.h * 0.2).clamp(40.0, 62.0) } else { 32.0 * k };
        let ty = if shaped { r0.y } else { r0.y + PAD - 6.0 };
        let next = Rect::new(r0.right() - PAD - 26.0, ty + (head_h - 26.0) / 2.0, 26.0, 26.0);
        let prev = next.offset(-28.0, 0.0);
        let title = Rect::new(r0.x + PAD, ty, (prev.x - r0.x - PAD - 4.0).max(10.0), head_h);
        let band = shaped.then(|| Rect::new(r0.x, r0.y, r0.w, head_h));
        let wd_y = ty + head_h + 4.0;
        let grid_top = wd_y + 20.0 * k;
        let footer = (App::on(w, "upcoming") && r0.h > 300.0).then(|| Rect::new(r0.x + PAD, r0.bottom() - PAD - 22.0 * k, r0.w - 2.0 * PAD, 22.0 * k));
        let bottom = footer.map(|f| f.y - 4.0).unwrap_or(r0.bottom() - PAD + 2.0);
        let weeks = App::on(w, "weeknums").then_some(r0.x + PAD - 2.0);
        let gx = r0.x + PAD - 4.0 + if weeks.is_some() { 22.0 } else { 0.0 };
        MonthLay {
            title,
            prev,
            next,
            band,
            wd_y,
            grid: Rect::new(gx, grid_top, r0.right() - PAD + 4.0 - gx, (bottom - grid_top).max(60.0)),
            weeks,
            start: cal::grid_start(v.y, v.m, App::sunday_first(w)),
            footer,
        }
    }

    pub(super) fn day_lay(&self, b: &BoxModel, z: i64, r0: Rect) -> DayLay {
        let k = b.widget.as_ref().map(|w| self.ink_for(b, w).k).unwrap_or(1.0);
        let back = Rect::new(r0.x + PAD - 6.0, r0.y + PAD - 6.0, 28.0, 28.0);
        let title = Rect::new(back.right() + 2.0, back.y, r0.right() - back.right() - PAD - 30.0, 28.0);
        let row_h = 27.0 * k;
        let mut y = back.bottom() + 8.0;
        let last = r0.bottom() - PAD - row_h;
        let mut rows = vec![];
        for mk in self.marks(z, z).remove(&z).unwrap_or_default() {
            if y + row_h > last {
                break;
            }
            rows.push((Rect::new(r0.x + PAD, y, r0.w - 2.0 * PAD, row_h), mk));
            y += row_h;
        }
        if rows.is_empty() {
            // (A line for "Nothing on this day" above it.)
            y += row_h;
        }
        let add = Rect::new(r0.x + PAD, y.min(last), r0.w - 2.0 * PAD, row_h);
        DayLay { back, title, rows, add }
    }

    fn paint_calendar(&self, dc: &r::Dc, b: &BoxModel, w: &Widget, r0: Rect, ink: &Ink, rad: f32) -> r::R<()> {
        let v = self.cal_view(b.id, w);
        let shaped = w.style == "shaped";
        let ink = &if shaped {
            // A page: paper with a colored band.
            let (paper, dark) = self.paper();
            if App::on(w, "shadow") {
                soft_shadow(dc, r0, rad, 0.28)?;
            }
            r::fill_round(dc, rf(r0), rad, paper)?;
            ink.on(dark)
        } else {
            ink.clone()
        };
        if let Some(z) = v.day {
            return self.paint_day(dc, b, z, r0, ink);
        }
        if w.style == "bold" {
            return self.paint_cal_bold(dc, r0, ink);
        }
        let lay = self.month_lay(b, w, r0, v);
        let k = ink.k;
        let mut head = ink.clone();
        if let Some(band) = lay.band {
            let c = b.style.color.map(col).unwrap_or(rgba(214, 64, 52, 1.0));
            r::push_clip(dc, rf(band));
            r::fill_round(dc, rf(Rect::new(r0.x, r0.y, r0.w, band.h + rad * 2.0 + 2.0)), rad, c)?;
            r::pop_clip(dc);
            for i in 0..2 {
                let x = r0.x + r0.w * (0.3 + 0.4 * i as f32);
                r::fill_round(dc, rf(Rect::new(x - 3.0, r0.y + 5.0, 6.0, 12.0)), 3.0, rgba(0, 0, 0, 0.3))?;
            }
            head = ink.on(lum(c) > 0.65);
        }
        let title = self.fmt_day(cal::days(v.y, v.m, 1), "MMMM yyyy");
        self.tm(dc, &head, &title, if lay.band.is_some() { 18.0 } else { 15.0 } * k, 600, lay.title.x, lay.title.y + lay.title.h / 2.0, lay.title.w, 0, head.fg)?;
        for (bb, g) in [(lay.prev, "\u{E76B}"), (lay.next, "\u{E76C}")] {
            self.draw_icon(dc, g, 11.0, bb.x + bb.w / 2.0, bb.y + bb.h / 2.0, with_a(head.fg, 0.8))?;
        }
        let cw = lay.grid.w / 7.0;
        let ch = lay.grid.h / 6.0;
        let sun = App::sunday_first(w);
        for c in 0..7 {
            let wd = if sun { (c + 6) % 7 } else { c };
            self.t(dc, ink, self.weekday_short(wd), 11.0 * k, 600, lay.grid.x + cw * (c as f32 + 0.5), lay.wd_y, cw, 1, ink.dim)?;
        }
        let t = today();
        let marks = self.marks(lay.start, lay.start + 41);
        let size = (ch * 0.42).clamp(10.0, 16.0) * k;
        let wkend = App::wopt(w, "wkend");
        for i in 0..42i64 {
            let z = lay.start + i;
            let (y, m, d) = cal::date(z);
            if i % 7 == 0 {
                if let Some(wx) = lay.weeks {
                    // (Monday's week: the grid's row may start on Sunday.)
                    let wk = cal::iso_week(z + if sun { 1 } else { 0 });
                    self.tm(dc, ink, &wk.to_string(), 10.0 * k, 600, wx + 8.0, lay.grid.y + ch * (i / 7) as f32 + ch / 2.0, 22.0, 1, with_a(ink.fg, 0.38))?;
                }
            }
            let cell = Rect::new(lay.grid.x + cw * (i % 7) as f32, lay.grid.y + ch * (i / 7) as f32, cw, ch);
            let (mx, my) = (cell.x + cw / 2.0, cell.y + ch / 2.0);
            let ms = marks.get(&z);
            let wd = cal::weekday(y, m, d);
            let weekend_red = match wkend.as_str() {
                "both" => wd >= 5,
                "none" => false,
                _ => wd == 6,
            };
            let off = ms.map(|v| v.iter().any(|m| m.off)).unwrap_or(false) || weekend_red;
            let inside = m == v.m;
            let mut c = if off { ink.red } else { ink.fg };
            if !inside {
                c = with_a(c, 0.32);
            }
            if z == t {
                let rr = (ch.min(cw) * 0.42).max(9.0);
                r::fill_ellipse(dc, mx, my, rr, rr, ink.accent)?;
                c = if lum(ink.accent) > 0.7 { rgba(0, 0, 0, 0.9) } else { rgba(255, 255, 255, 1.0) };
            }
            self.tm(dc, ink, &d.to_string(), size, if z == t { 700 } else { 400 }, mx, my, cw, 1, c)?;
            // A dot: an event (accent), or a day people keep.
            if let Some(ms) = ms {
                let ev = ms.iter().any(|m| m.ev.is_some());
                if ev || ms.iter().any(|m| !m.off) {
                    let dc_ = if z == t { with_a(c, 0.9) } else if ev { with_a(ink.accent, if inside { 1.0 } else { 0.4 }) } else { with_a(ink.fg, if inside { 0.45 } else { 0.2 }) };
                    r::fill_ellipse(dc, mx, my + size * 0.78, 1.8, 1.8, dc_)?;
                }
            }
        }
        if let Some(f) = lay.footer {
            if let Some((z, mk)) = self.next_marks(t, 1).into_iter().next() {
                let when = if z == t { tr(self.lang, "Dziś", "Today").to_string() } else { self.fmt_day(z, "ddd d MMM") };
                let s = format!("{when} · {}{}", if mk.time.is_empty() { String::new() } else { format!("{} ", mk.time) }, mk.text);
                r::fill_ellipse(dc, f.x + 4.0, f.y + f.h / 2.0, 3.0, 3.0, if mk.off { ink.red } else { ink.accent })?;
                self.tm(dc, ink, &s, 12.0 * k, 400, f.x + 14.0, f.y + f.h / 2.0, f.w - 14.0, 0, ink.dim)?;
            }
        }
        Ok(())
    }

    fn paint_cal_bold(&self, dc: &r::Dc, r0: Rect, ink: &Ink) -> r::R<()> {
        let t = today();
        let k = ink.k;
        let left_w = if r0.w > 260.0 { r0.w * 0.46 } else { r0.w };
        let (_, _, d) = cal::date(t);
        self.t(dc, ink, &self.fmt_day(t, "dddd").to_uppercase(), 12.0 * k, 700, r0.x + PAD, r0.y + PAD - 2.0, left_w - PAD - 30.0, 0, ink.accent)?;
        let size = (r0.h * 0.5).min(left_w * 0.62);
        self.tm(dc, ink, &d.to_string(), size, ink.big, r0.x + PAD - size * 0.04, r0.y + r0.h * 0.5, left_w, 0, ink.fg)?;
        self.t(dc, ink, &self.fmt_day(t, "MMMM yyyy"), 13.0 * k, 400, r0.x + PAD, r0.bottom() - PAD - 18.0 * k, left_w - PAD, 0, ink.dim)?;
        if left_w < r0.w {
            let x = r0.x + left_w + 6.0;
            let wdt = r0.right() - PAD - x;
            r::fill_rect(dc, rf(Rect::new(x - 8.0, r0.y + PAD, 1.0, r0.h - 2.0 * PAD)), ink.faint)?;
            let mut y = r0.y + PAD + 30.0;
            let row = 38.0 * k;
            let list = self.next_marks(t, ((r0.bottom() - PAD - y) / row).floor().max(1.0) as usize);
            if list.is_empty() {
                self.t(dc, ink, tr(self.lang, "Nic w planach", "Nothing coming up"), 13.0 * k, 400, x, y, wdt, 0, ink.dim)?;
            }
            for (z, mk) in list {
                let when = if z == t { tr(self.lang, "Dziś", "Today").to_string() } else { self.fmt_day(z, "ddd d MMM") };
                self.t(dc, ink, &when.to_uppercase(), 10.5 * k, 700, x, y, wdt, 0, if mk.off { ink.red } else { ink.dim })?;
                self.t(dc, ink, &format!("{}{}", if mk.time.is_empty() { String::new() } else { format!("{} ", mk.time) }, mk.text), 13.0 * k, 500, x, y + 14.0 * k, wdt, 0, ink.fg)?;
                y += row;
            }
        }
        Ok(())
    }

    fn paint_day(&self, dc: &r::Dc, b: &BoxModel, z: i64, r0: Rect, ink: &Ink) -> r::R<()> {
        let lay = self.day_lay(b, z, r0);
        let k = ink.k;
        self.draw_icon(dc, "\u{E76B}", 11.0, lay.back.x + lay.back.w / 2.0, lay.back.y + lay.back.h / 2.0, with_a(ink.fg, 0.8))?;
        let title = if z == today() { format!("{} · {}", tr(self.lang, "Dziś", "Today"), self.long_day(z)) } else { self.long_day(z) };
        self.tm(dc, ink, &title, 14.0 * k, 600, lay.title.x, lay.title.y + lay.title.h / 2.0, lay.title.w, 0, ink.fg)?;
        if lay.rows.is_empty() {
            self.tm(dc, ink, tr(self.lang, "Nic tego dnia", "Nothing on this day"), 13.0 * k, 400, lay.add.x, lay.add.y - lay.add.h / 2.0, lay.add.w, 0, ink.dim)?;
        }
        for (rr, mk) in &lay.rows {
            let c = if mk.off { ink.red } else if mk.ev.is_some() { ink.accent } else { ink.dim };
            r::fill_round(dc, rf(Rect::new(rr.x, rr.y + 5.0, 3.0, rr.h - 10.0)), 1.5, c)?;
            let mut x = rr.x + 10.0;
            if !mk.time.is_empty() {
                x += self.tm(dc, ink, &mk.time, 12.0 * k, 600, x, rr.y + rr.h / 2.0, 60.0, 0, ink.dim)? + 8.0;
            }
            self.tm(dc, ink, &mk.text, 13.0 * k, if mk.ev.is_some() { 500 } else { 400 }, x, rr.y + rr.h / 2.0, rr.right() - x, 0, ink.fg)?;
        }
        let editing = self.box_edit.as_ref().map(|e| e.id == b.id && matches!(e.purpose, EditFor::Event(_))).unwrap_or(false);
        if !editing {
            self.tm(dc, ink, &format!("+  {}", tr(self.lang, "Dodaj wydarzenie", "Add event")), 13.0 * k, 500, lay.add.x, lay.add.y + lay.add.h / 2.0, lay.add.w, 0, ink.accent)?;
        }
        Ok(())
    }

    // ------------------------------------------------------------------ the weather

    /// A weather picture, `s` across, centred on cx, cy.
    #[allow(clippy::too_many_arguments)]
    fn paint_sky_icon(&self, dc: &r::Dc, k: Sky, day: bool, cx: f32, cy: f32, s: f32, ink: &Ink) -> r::R<()> {
        let sun_c = rgba(255, 185, 0, 1.0);
        let cloud = if !ink.dark { rgba(240, 243, 248, 1.0) } else { rgba(118, 128, 142, 1.0) };
        let rain = if !ink.dark { rgba(150, 200, 255, 1.0) } else { rgba(0, 103, 192, 1.0) };
        let sun = |x: f32, y: f32, rr: f32| -> r::R<()> {
            if day {
                for i in 0..8 {
                    let (sn, c) = (i as f32 / 8.0 * std::f32::consts::TAU).sin_cos();
                    r::line(dc, x + sn * rr * 1.45, y - c * rr * 1.45, x + sn * rr * 1.9, y - c * rr * 1.9, sun_c, (rr * 0.22).max(1.2))?;
                }
                r::fill_ellipse(dc, x, y, rr, rr, sun_c)
            } else {
                r::fill_ellipse(dc, x, y, rr * 1.15, rr * 1.15, rgba(232, 234, 246, 1.0))?;
                r::fill_ellipse(dc, x - rr * 0.35, y - rr * 0.2, rr * 0.22, rr * 0.22, rgba(190, 194, 214, 1.0))?;
                r::fill_ellipse(dc, x + rr * 0.3, y + rr * 0.35, rr * 0.15, rr * 0.15, rgba(190, 194, 214, 1.0))
            }
        };
        let cloud_at = |x: f32, y: f32, w: f32, c: Color| -> r::R<()> {
            r::fill_ellipse(dc, x - w * 0.2, y + w * 0.02, w * 0.24, w * 0.24, c)?;
            r::fill_ellipse(dc, x + w * 0.08, y - w * 0.1, w * 0.3, w * 0.3, c)?;
            r::fill_round(dc, rf(Rect::new(x - w * 0.44, y, w * 0.88, w * 0.26)), w * 0.13, c)
        };
        match k {
            Sky::Clear => sun(cx, cy, s * 0.22)?,
            Sky::Part => {
                sun(cx + s * 0.14, cy - s * 0.12, s * 0.16)?;
                cloud_at(cx - s * 0.06, cy + s * 0.04, s * 0.78, cloud)?;
            }
            Sky::Cloud => cloud_at(cx, cy - s * 0.04, s * 0.9, cloud)?,
            Sky::Fog => {
                for i in 0..3 {
                    let y = cy - s * 0.18 + i as f32 * s * 0.18;
                    let inset = if i == 1 { 0.0 } else { s * 0.08 };
                    r::line(dc, cx - s * 0.38 + inset, y, cx + s * 0.38 - inset, y, cloud, (s * 0.07).max(1.5))?;
                }
            }
            Sky::Drizzle | Sky::Rain | Sky::Snow | Sky::Storm => {
                let cc = if k == Sky::Storm { rgba(110, 118, 132, 1.0) } else { cloud };
                cloud_at(cx, cy - s * 0.16, s * 0.84, cc)?;
                let base = cy + s * 0.2;
                for i in 0..3 {
                    let x = cx - s * 0.2 + i as f32 * s * 0.2;
                    match k {
                        Sky::Rain => r::line(dc, x + s * 0.04, base, x - s * 0.04, base + s * 0.2, rain, (s * 0.05).max(1.3))?,
                        Sky::Drizzle => r::fill_ellipse(dc, x, base + s * 0.08, s * 0.035, s * 0.035, rain)?,
                        Sky::Snow => r::fill_ellipse(dc, x, base + s * 0.08 + (i % 2) as f32 * s * 0.07, s * 0.045, s * 0.045, if !ink.dark { rgba(255, 255, 255, 1.0) } else { rgba(140, 170, 200, 1.0) })?,
                        _ => {}
                    }
                }
                if k == Sky::Storm {
                    let y = base - s * 0.02;
                    let p = [(cx + s * 0.04, y), (cx - s * 0.08, y + s * 0.16), (cx + s * 0.03, y + s * 0.16), (cx - s * 0.07, y + s * 0.32)];
                    for i in 0..3 {
                        r::line(dc, p[i].0, p[i].1, p[i + 1].0, p[i + 1].1, sun_c, (s * 0.05).max(1.5))?;
                    }
                }
            }
        }
        Ok(())
    }

    fn sky_colors(k: Sky, day: bool) -> (Color, Color) {
        match (k, day) {
            (_, false) => (rgba(14, 26, 60, 1.0), rgba(44, 60, 104, 1.0)),
            (Sky::Clear | Sky::Part, true) => (rgba(46, 126, 214, 1.0), rgba(128, 190, 240, 1.0)),
            (Sky::Snow, true) => (rgba(122, 144, 168, 1.0), rgba(206, 220, 234, 1.0)),
            (Sky::Storm, true) => (rgba(44, 50, 64, 1.0), rgba(84, 94, 112, 1.0)),
            _ => (rgba(84, 100, 118, 1.0), rgba(150, 166, 182, 1.0)),
        }
    }

    fn paint_weather(&self, dc: &r::Dc, b: &BoxModel, w: &Widget, r0: Rect, ink: &Ink, rad: f32) -> r::R<()> {
        let l = self.lang;
        let id = b.id;
        let place = w.opt("place");
        let fetched = self.wid.weather.get(&id);
        let data = fetched.filter(|f| f.key == App::weather_key(w)).and_then(|f| f.data.as_ref());
        let editing = self.box_edit.as_ref().map(|e| e.id == id && !self.wid.field_in_panel).unwrap_or(false);
        let Some(d) = data else {
            let failed = fetched.map(|f| f.failed).unwrap_or(false);
            let msg = if place.is_empty() && failed {
                tr(l, "Kliknij, aby wybrać miejsce", "Click to choose a place")
            } else if failed {
                tr(l, "Brak połączenia z pogodą", "Can't reach the weather")
            } else {
                tr(l, "Ładowanie pogody…", "Loading the weather…")
            };
            if !editing {
                self.tm(dc, ink, msg, 13.0 * ink.k, 400, r0.x + r0.w / 2.0, r0.y + r0.h / 2.0, r0.w - 2.0 * PAD, 1, ink.dim)?;
            }
            return Ok(());
        };
        let kind = sky(d.code);
        let shaped = w.style == "shaped";
        let ink = &if shaped {
            let (a, bb) = App::sky_colors(kind, d.day);
            if App::on(w, "shadow") {
                soft_shadow(dc, r0, rad, 0.28)?;
            }
            r::fill_round_gradient(dc, rf(r0), rad, a, bb)?;
            ink.on(false)
        } else {
            ink.clone()
        };
        if editing {
            return Ok(());
        }
        let k = ink.k;
        let f = App::weather_unit_f(w);
        let words = weather_words(d.code, l);
        let place_shown = if place.is_empty() { "—" } else { place };
        let ndays = App::wopt(w, "days").parse::<usize>().unwrap_or(5).min(d.days.len());
        let days_h = if ndays > 0 && r0.h >= 170.0 { 60.0 * k } else { 0.0 };
        let hours_h = if App::on(w, "hourly") && !d.hours.is_empty() && r0.h >= 150.0 + days_h { 58.0 * k } else { 0.0 };
        let details = App::on(w, "details");
        let detail_s = format!(
            "{} {} · {} {} {} · {} {}%",
            tr(l, "Odczuwalna", "Feels"),
            deg(d.feels),
            tr(l, "Wiatr", "Wind"),
            d.wind.round() as i32,
            if f { "mph" } else { "km/h" },
            tr(l, "Wilgotność", "Humidity"),
            d.humidity.round() as i32
        );
        let main_bottom = r0.bottom() - PAD + 4.0 - days_h - hours_h;
        let top = r0.y + PAD - 4.0;
        match w.style.as_str() {
            "bold" => {
                self.t(dc, ink, &place_shown.to_uppercase(), 11.0 * k, 700, r0.x + PAD, top, r0.w * 0.6, 0, ink.dim)?;
                let main_h = main_bottom - top;
                let size = (main_h * 0.6).min(r0.w * 0.4).max(20.0);
                self.tm(dc, ink, &deg(d.temp), size, ink.big, r0.x + PAD - size * 0.04, top + main_h * 0.52, r0.w, 0, ink.fg)?;
                let isz = (main_h * 0.4).min(70.0);
                self.paint_sky_icon(dc, kind, d.day, r0.right() - PAD - isz * 0.55, top + 14.0 + isz * 0.5, isz, ink)?;
                let mut y = main_bottom - 18.0 * k - if details { 16.0 * k } else { 0.0 };
                self.t(dc, ink, words, 13.0 * k, 600, r0.right() - PAD, y, r0.w * 0.5, 2, ink.fg)?;
                if details {
                    y += 17.0 * k;
                    self.t(dc, ink, &detail_s, 11.0 * k, 400, r0.right() - PAD, y, r0.w - 2.0 * PAD, 2, ink.dim)?;
                }
            }
            _ => {
                self.t(dc, ink, place_shown, 13.0 * k, 600, r0.x + PAD, top, r0.w - 2.0 * PAD - 110.0, 0, ink.fg)?;
                if let Some(t0) = d.days.first() {
                    self.t(dc, ink, &format!("↑{}  ↓{}", deg(t0.2), deg(t0.3)), 12.0 * k, 400, r0.right() - PAD - 30.0, top + 1.0, 110.0, 2, ink.dim)?;
                }
                let lines_h = 18.0 * k + if details { 17.0 * k } else { 0.0 };
                let avail = main_bottom - (top + 22.0 * k) - lines_h;
                let size = (avail * 0.85).clamp(20.0, 64.0);
                let ty = top + 22.0 * k + size * 0.62;
                let twid = self.tm(dc, ink, &deg(d.temp), size, ink.big, r0.x + PAD - 2.0, ty, r0.w, 0, ink.fg)?;
                let isz = (size * 1.1).min(avail);
                self.paint_sky_icon(dc, kind, d.day, r0.x + PAD + twid + 12.0 + isz / 2.0, ty, isz, ink)?;
                let mut y = ty + size * 0.5 + 2.0;
                self.t(dc, ink, words, 13.0 * k, 400, r0.x + PAD, y, r0.w - 2.0 * PAD, 0, ink.dim)?;
                if details {
                    y += 17.0 * k;
                    self.t(dc, ink, &detail_s, 11.5 * k, 400, r0.x + PAD, y, r0.w - 2.0 * PAD, 0, ink.dim)?;
                }
            }
        }
        // The next hours, then the next days, each a row of small columns.
        let row = |y: f32, h: f32, items: Vec<(String, u32, bool, String)>| -> r::R<()> {
            let n = items.len().min(((r0.w - 2.0 * PAD) / 44.0) as usize).max(1);
            let cw = (r0.w - 2.0 * PAD) / n as f32;
            r::fill_rect(dc, rf(Rect::new(r0.x + PAD, y - 4.0, r0.w - 2.0 * PAD, 1.0)), ink.faint)?;
            for (i, (name, code, day, temp)) in items.into_iter().take(n).enumerate() {
                let cx = r0.x + PAD + cw * (i as f32 + 0.5);
                self.t(dc, ink, &name, 11.0 * k, 600, cx, y, cw, 1, ink.dim)?;
                self.paint_sky_icon(dc, sky(code), day, cx, y + h * 0.45, 22.0 * k, ink)?;
                self.t(dc, ink, &temp, 11.0 * k, 400, cx, y + h * 0.65, cw, 1, ink.fg)?;
            }
            Ok(())
        };
        if hours_h > 0.0 {
            let h24 = locale_24h();
            let items = d
                .hours
                .iter()
                .map(|(hr, t, c)| (if h24 { format!("{hr}") } else { format!("{}{}", (hr + 11) % 12 + 1, if *hr < 12 { "a" } else { "p" }) }, *c, (6..20).contains(hr), deg(*t)))
                .collect();
            row(main_bottom + 4.0, hours_h, items)?;
        }
        if days_h > 0.0 {
            let items = d
                .days
                .iter()
                .take(ndays)
                .enumerate()
                .map(|(i, (z, c, hi, lo))| {
                    let name = if i == 0 { tr(l, "Dziś", "Today").to_string() } else { self.fmt_day(*z, "ddd").trim_end_matches('.').to_string() };
                    (name, *c, true, format!("{} {}", deg(*hi), deg(*lo)))
                })
                .collect();
            row(r0.bottom() - PAD + 4.0 - days_h + 4.0, days_h, items)?;
        }
        Ok(())
    }

    // ------------------------------------------------------------------ photos

    fn paint_photos(&self, dc: &r::Dc, b: &BoxModel, w: &Widget, r0: Rect, ink: &Ink, rad: f32) -> r::R<()> {
        let p = self.wid.photos.get(&b.id);
        let fit = App::on(w, "fit");
        let caption = App::on(w, "caption");
        let shaped = w.style == "shaped";
        let (area, cap, ink, prad) = if shaped {
            // A print: a white border, wider at the bottom where its name is written.
            let (paper, dark) = self.paper();
            let paper = if self.light { rgba(255, 255, 255, 1.0) } else { paper };
            let card = r0.inflate(-4.0);
            if App::on(w, "shadow") {
                soft_shadow(dc, card, 3.0, 0.32)?;
            }
            r::fill_round(dc, rf(card), 3.0, paper)?;
            let bottom = if caption { 34.0 } else { 10.0 };
            (Rect::new(card.x + 10.0, card.y + 10.0, card.w - 20.0, card.h - 10.0 - bottom), Some(Rect::new(card.x + 12.0, card.bottom() - 32.0, card.w - 24.0, 28.0)), ink.on(dark), 1.0)
        } else {
            (r0, None, ink.clone(), rad)
        };
        let Some(p) = p.filter(|p| p.cur.is_some()) else {
            let msg = match p {
                Some(p) if p.files.is_empty() && !self.wid.busy.contains(&(b.id, 2)) => tr(self.lang, "Brak zdjęć w tym folderze", "No photos in this folder"),
                _ => tr(self.lang, "Ładowanie zdjęć…", "Loading photos…"),
            };
            self.tm(dc, &ink, msg, 13.0 * ink.k, 400, r0.x + r0.w / 2.0, r0.y + r0.h / 2.0, r0.w - 2.0 * PAD, 1, ink.dim)?;
            return Ok(());
        };
        let trans = App::wopt(w, "trans");
        let t = p.prev.as_ref().map(|(_, t0)| ease_out(t0.elapsed().as_secs_f32() / CHANGE_S)).unwrap_or(1.0);
        let (bmp, path) = p.cur.as_ref().unwrap();
        match (&p.prev, trans.as_str()) {
            (Some((old, _)), "slide") if t < 1.0 => {
                // The new photo pushes the old one out to the left.
                r::push_clip(dc, rf(area));
                let dx = area.w * t;
                r::draw_bitmap_cover(dc, old, rf(area.offset(-dx, 0.0)), prad, 1.0, fit)?;
                r::draw_bitmap_cover(dc, bmp, rf(area.offset(area.w - dx, 0.0)), prad, 1.0, fit)?;
                r::pop_clip(dc);
            }
            (Some((old, _)), "fade") if t < 1.0 => {
                r::draw_bitmap_cover(dc, old, rf(area), prad, 1.0, fit)?;
                r::draw_bitmap_cover(dc, bmp, rf(area), prad, t, fit)?;
            }
            _ => r::draw_bitmap_cover(dc, bmp, rf(area), prad, 1.0, fit)?,
        }
        if !caption {
            return Ok(());
        }
        let name = std::path::Path::new(path).file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
        let k = ink.k;
        if let Some(c) = cap {
            self.tm(dc, &ink, &name, 12.0 * k, 500, c.x, c.y + c.h / 2.0, c.w, 0, ink.dim)?;
        } else {
            // On the photo: a dark fade at the bottom under white text.
            let bold = w.style == "bold";
            let bh = if bold { 64.0 } else { 44.0 };
            let band = Rect::new(r0.x, r0.bottom() - bh, r0.w, bh);
            r::push_clip(dc, rf(band));
            r::fill_round_gradient(dc, rf(Rect::new(r0.x, band.y, r0.w, band.h)), rad, rgba(0, 0, 0, 0.0), rgba(0, 0, 0, 0.6))?;
            r::pop_clip(dc);
            let on = ink.on(false);
            let (size, wgt) = if bold { (16.0 * k, 700) } else { (12.0 * k, 500) };
            self.t(dc, &on, &name, size, wgt, r0.x + PAD, r0.bottom() - PAD - size * 1.2, r0.w - 2.0 * PAD, 0, on.fg)?;
        }
        Ok(())
    }

    // ------------------------------------------------------------------ stocks

    fn spark(&self, dc: &r::Dc, s: &[f64], r0: Rect, c: Color, width: f32) -> r::R<()> {
        if s.len() < 2 {
            return Ok(());
        }
        let (lo, hi) = s.iter().fold((f64::MAX, f64::MIN), |(a, b), v| (a.min(*v), b.max(*v)));
        let span = (hi - lo).max(1e-9);
        let pt = |i: usize| (r0.x + r0.w * i as f32 / (s.len() - 1) as f32, r0.bottom() - r0.h * ((s[i] - lo) / span) as f32);
        for i in 1..s.len() {
            let (a, b) = (pt(i - 1), pt(i));
            r::line(dc, a.0, a.1, b.0, b.1, c, width)?;
        }
        Ok(())
    }

    fn paint_stocks(&self, dc: &r::Dc, b: &BoxModel, w: &Widget, r0: Rect, ink: &Ink) -> r::R<()> {
        let l = self.lang;
        let k = ink.k;
        let f = self.wid.stocks.get(&b.id).filter(|f| f.key == w.opt("tickers"));
        if self.box_edit.as_ref().map(|e| e.id == b.id && !self.wid.field_in_panel).unwrap_or(false) {
            return Ok(());
        }
        let Some(qs) = f.and_then(|f| f.data.as_ref()) else {
            let msg = if f.map(|f| f.failed).unwrap_or(false) { tr(l, "Brak połączenia z notowaniami", "Can't reach the prices") } else { tr(l, "Ładowanie notowań…", "Loading prices…") };
            self.tm(dc, ink, msg, 13.0 * k, 400, r0.x + r0.w / 2.0, r0.y + r0.h / 2.0, r0.w - 2.0 * PAD, 1, ink.dim)?;
            return Ok(());
        };
        let pct = App::wopt(w, "chg") == "pct";
        let spark_on = App::on(w, "spark");
        let names = App::on(w, "names");
        let chg = |q: &Quote| {
            let d = q.price - q.prev;
            let s = if d >= 0.0 { "+" } else { "\u{2212}" };
            if pct {
                format!("{s}{:.2}%", if q.prev != 0.0 { d / q.prev * 100.0 } else { 0.0 }.abs())
            } else {
                format!("{s}{}", money(d.abs()))
            }
        };
        let mut rows: &[Quote] = qs;
        let mut y = r0.y + PAD - 4.0;
        if w.style != "clean" {
            if let Some(q) = qs.first() {
                // The first one large: its price (and, shaped, its day as a chart).
                let c = if q.price >= q.prev { ink.up } else { ink.down };
                self.t(dc, ink, &q.sym, 12.0 * k, 700, r0.x + PAD, y, r0.w * 0.5, 0, ink.dim)?;
                self.t(dc, ink, &chg(q), 12.0 * k, 700, r0.right() - PAD - 30.0, y, r0.w * 0.5, 2, c)?;
                let big = if w.style == "bold" { (r0.h * 0.28).min(r0.w * 0.16) } else { (r0.h * 0.15).clamp(18.0, 30.0) };
                self.t(dc, ink, &money(q.price), big, ink.big.max(600), r0.x + PAD - 1.0, y + 15.0 * k, r0.w - 2.0 * PAD, 0, ink.fg)?;
                y += 15.0 * k + big * 1.3 + 4.0;
                if w.style == "shaped" && spark_on {
                    let ch = (r0.h * 0.26).clamp(28.0, 90.0);
                    self.spark(dc, &q.series, Rect::new(r0.x + PAD, y, r0.w - 2.0 * PAD, ch), c, 2.0)?;
                    y += ch + 10.0;
                }
                rows = &qs[1..];
                if !rows.is_empty() {
                    r::fill_rect(dc, rf(Rect::new(r0.x + PAD, y - 4.0, r0.w - 2.0 * PAD, 1.0)), ink.faint)?;
                }
            }
        }
        let two_lines = w.style == "clean" && names;
        let row_h = if two_lines { 36.0 } else { 28.0 } * k;
        for q in rows {
            if y + row_h > r0.bottom() - PAD + 6.0 {
                break;
            }
            let c = if q.price >= q.prev { ink.up } else { ink.down };
            let cy = y + row_h / 2.0;
            let ch_s = chg(q);
            let pw = self.tw(ink, &ch_s, 12.0 * k, 600) + 12.0;
            let pill = Rect::new(r0.right() - PAD - pw, cy - 10.0 * k, pw, 20.0 * k);
            r::fill_round(dc, rf(pill), 4.0, with_a(c, 0.16))?;
            self.tm(dc, ink, &ch_s, 12.0 * k, 600, pill.x + pw / 2.0, cy, pw, 1, c)?;
            let price_r = pill.x - 8.0;
            let prw = self.tm(dc, ink, &money(q.price), 13.0 * k, 500, price_r, cy, 120.0, 2, ink.fg)?;
            let left_w = (price_r - prw - 8.0 - r0.x - PAD).max(20.0);
            if two_lines {
                self.t(dc, ink, &q.sym, 13.0 * k, 600, r0.x + PAD, y + 1.0, left_w, 0, ink.fg)?;
                self.t(dc, ink, &q.name, 11.0 * k, 400, r0.x + PAD, y + 18.0 * k, left_w, 0, ink.dim)?;
            } else {
                let label = if names && !q.name.is_empty() { format!("{}  {}", q.sym, q.name) } else { q.sym.clone() };
                self.tm(dc, ink, &label, 13.0 * k, 600, r0.x + PAD, cy, left_w, 0, ink.fg)?;
            }
            let sw = (left_w * 0.4).min(70.0);
            if spark_on && w.style == "clean" && sw > 30.0 && r0.w > 300.0 {
                self.spark(dc, &q.series, Rect::new(price_r - prw - 12.0 - sw, cy - 8.0, sw, 16.0), c, 1.3)?;
            }
            y += row_h;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::money;

    #[test]
    fn prices_read_in_thousands() {
        assert_eq!(money(7183.2), "7\u{202F}183");
        assert_eq!(money(355.58), "355.58");
        assert_eq!(money(-1234567.0), "\u{2212}1\u{202F}234\u{202F}567");
    }
}
