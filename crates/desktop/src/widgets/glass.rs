//! The widgets of the style Glass, where they are laid out in a way of their own and not only dressed differently:
//! weather, calendar and the round clock here. Measured from pictures of small, medium and large ones (170 points wide):
//! 16 in from the edge, nothing under 11 but the letters of the weekdays, few lines and no cards.

use super::*;
use gfx::{alpha, seg, Face};
use r::Paint;

/// The colors a desktop like this has for things: on dark, on light.
pub const RED: [(u8, u8, u8); 2] = [(0xFF, 0x45, 0x3A), (0xFF, 0x3B, 0x30)];
pub const ORANGE: [(u8, u8, u8); 2] = [(0xFF, 0x9F, 0x0A), (0xFF, 0x95, 0x00)];
pub const GREEN: [(u8, u8, u8); 2] = [(0x30, 0xD1, 0x58), (0x34, 0xC7, 0x59)];
pub const BLUE: [(u8, u8, u8); 2] = [(0x00, 0x6E, 0xFF), (0x00, 0x6D, 0xFE)];
pub const TEAL: [(u8, u8, u8); 2] = [(0x5A, 0xC8, 0xE8), (0x32, 0xB4, 0xD6)];
/// Holidays.
pub const PURPLE: [(u8, u8, u8); 2] = [(0xCB, 0x30, 0xDF), (0xBB, 0x2A, 0xD9)];
pub const YELLOW: [(u8, u8, u8); 2] = [(0xFF, 0xD6, 0x0A), (0xFF, 0xCC, 0x00)];

pub fn color(c: [(u8, u8, u8); 2], light: bool) -> Color {
    let (r, g, b) = c[usize::from(light)];
    rgba(r, g, b, 1.0)
}

/// The color of a list of tasks: the one chosen for it, else blue.
pub fn list_color(w: &Widget, look: &Look) -> Color {
    accent(w, if look.mono { look.fg } else { color(BLUE, look.light) })
}

/// Its dark ground is a little lighter at the top, down to two fifths of its height.
pub fn shade(dc: &Dc, at: Rect, rad: f32) -> r::R<()> {
    let (a, b) = (rgba(0x2C, 0x2B, 0x2D, 1.0), ground(false));
    gfx::fill_round_b(dc, at, rad, &Paint::linear(at.x, at.y, at.x, at.y + at.h * 0.66, &[(0.0, a), (1.0, b)]))
}

/// The plain ground of the look in color.
pub fn ground(light: bool) -> Color {
    if light { rgba(255, 255, 255, 1.0) } else { rgba(0x1A, 0x19, 0x1B, 1.0) }
}

/// The same color where there are colors, else that of the text.
pub fn tinted(c: [(u8, u8, u8); 2], look: &Look) -> Color {
    if look.mono { look.accent } else { color(c, look.light) }
}

/// Its accent: the one chosen for the widget, else `usual`.
fn accent(w: &Widget, usual: Color) -> Color {
    gfx::hex(w.opt("accent")).unwrap_or(usual)
}

/// `c` as it can be read on this glass: on a gray one a red goes some way toward white.
fn read(look: &Look, c: Color) -> Color {
    crate::appearance::toward_letters(c, if look.light { rgba(0, 0, 0, 1.0) } else { rgba(255, 255, 255, 1.0) }, look.tint, if look.light { 2.2 } else { 1.9 })
}

/// Whether the weather lies on the color of its sky, not on glass.
pub fn sky_colored(w: &Widget) -> bool {
    w.kind == "weather" && weather::colors(w) && is_glass(w) && bg_of(w) != Bg::None && tone_of(w) != Tone::Clear && gfx::hex(w.opt("color")).is_none()
}

/// The sky, its top and its bottom.
fn sky(code: u32, day: bool) -> (Color, Color) {
    let c = |a: u32, b: u32| (rgba((a >> 16) as u8, (a >> 8) as u8, a as u8, 1.0), rgba((b >> 16) as u8, (b >> 8) as u8, b as u8, 1.0));
    match (code, day) {
        (0 | 1, true) => c(0x2C6DBE, 0x78B4EA),
        (0 | 1, false) => c(0x0A1130, 0x2B3A6B),
        (2, true) => c(0x3A74B5, 0x8FB8DE),
        (2, false) => c(0x131C3A, 0x37466E),
        (45 | 48, true) => c(0x7C8A99, 0xAEB8C2),
        (51..=67 | 80..=82, true) => c(0x455A75, 0x7A8DA5),
        (71..=77 | 85 | 86, true) => c(0x7288A6, 0xB4C5D8),
        (95..=99, true) => c(0x343D52, 0x606C85),
        (_, true) => c(0x557594, 0x93A9BF),
        (71..=77 | 85 | 86, false) => c(0x2E3B55, 0x59698A),
        (95..=99, false) => c(0x151A29, 0x363F56),
        _ => c(0x1C2536, 0x414F67),
    }
}

/// A line of text by its middle.
struct Pen<'a> {
    app: &'a App,
    dc: &'a Dc,
}

impl Pen<'_> {
    #[allow(clippy::too_many_arguments)]
    fn say(&self, s: &str, size: f32, weight: i32, x: f32, cy: f32, align: f32, wide: f32, c: Color) -> r::R<f32> {
        let face = if size >= 20.0 { Face::Display } else { Face::Text };
        self.app.text(self.dc, s, face, size, weight, x, cy + size * 0.352, align, wide, c)
    }
}

impl App {
    fn pen<'a>(&'a self, dc: &'a Dc) -> Pen<'a> {
        Pen { app: self, dc }
    }

    /// The parts of those laid out here that can be pressed, if `w` is one of them.
    pub(super) fn glass_parts(&self, w: &Widget, _: Rect) -> Option<Vec<(Rect, Part)>> {
        match w.kind.as_str() {
            "calendar" if size_of(w) == "m" => Some(vec![]),
            _ => None,
        }
    }

    /// `w` as laid out here. None: it is only dressed in this style.
    pub(super) fn paint_glass_kind(&self, dc: &Dc, w: &Widget, rc: Rect, look: &Look) -> Option<r::R<()>> {
        match w.kind.as_str() {
            "clock" if analog(w) => Some(self.glass_clock(dc, w, rc, look)),
            "calendar" if size_of(w) == "s" => Some(self.month_small(dc, w, rc, look)),
            "calendar" if size_of(w) == "m" => Some(self.up_next(dc, w, rc, look)),
            "weather" => match self.weather_of(w).0 {
                Some(wx) if weather::key_of(w).is_some() => Some(self.glass_weather(dc, w, rc, wx, look)),
                _ => None,
            },
            _ => None,
        }
    }

    // ---- calendar --------------------------------------------------------------------------

    /// The days of the month of `today` in a small calendar at `rc`: where, which, its number.
    fn month_cells(&self, rc: Rect, today: i64) -> Vec<(Rect, i64, u32)> {
        let (y, m, _) = cal::date(today);
        let first = cal::days(y, m, 1);
        let (ny, nm) = if m == 12 { (y + 1, 1) } else { (y, m + 1) };
        let n = (cal::days(ny, nm, 1) - first) as u32;
        let lead = (cal::weekday(y, m, 1) + u32::from(self.sunday_first())) % 7;
        let rows = (lead + n).div_ceil(7).max(5) as f32;
        let (x0, cw) = month_columns(rc);
        let (top, rh) = (rc.y + 52.0, (rc.h - 52.0 - 12.0) / rows);
        (0..n).map(|i| ((lead + i) % 7, (lead + i) / 7, i)).map(|(c, l, i)| (Rect::new(x0 + c as f32 * cw, top + l as f32 * rh, cw, rh), first + i64::from(i), i + 1)).collect()
    }

    /// The month: its name, the letters of the weekdays, the days, today in a disc.
    fn month_at(&self, dc: &Dc, w: &Widget, rc: Rect, look: &Look) -> r::R<()> {
        let pen = self.pen(dc);
        let today = data::now_in("").day();
        let (_, m, _) = cal::date(today);
        let red = accent(w, tinted(RED, look));
        let gray = alpha(look.fg, 0.5);
        let cells = self.month_cells(rc, today);
        let Some(first) = cells.first() else { return Ok(()) };
        let (cw, x0) = (first.0.w, month_columns(rc).0);
        pen.say(&data::month_name(m).to_uppercase(), 11.0, 700, rc.x + EDGE_IN, rc.y + 23.0, 0.0, rc.w - 30.0, read(look, red))?;
        let sunday = self.sunday_first();
        for i in 0..7u32 {
            // (0 is Monday.)
            let wd = (i + if sunday { 6 } else { 0 }) % 7;
            let letter: String = data::day_name(wd, false).chars().take(1).collect::<String>().to_uppercase();
            pen.say(&letter, 10.0, 600, x0 + (i as f32 + 0.5) * cw, rc.y + 42.0, 0.5, cw, if wd >= 5 { gray } else { alpha(look.fg, 0.62) })?;
        }
        for (at, z, n) in cells {
            let (cx, cy) = (at.x + at.w / 2.0, at.y + at.h / 2.0);
            let (yy, mm, dd) = cal::date(z);
            let ink = if z == today {
                let rad = (at.h.min(at.w) / 2.0 - 0.2).min(9.5);
                disc(dc, cx, cy, rad, red)?;
                if look.mono { look.on_accent } else { rgba(255, 255, 255, 1.0) }
            } else if cal::weekday(yy, mm, dd) >= 5 {
                gray
            } else {
                look.fg
            };
            pen.say(&n.to_string(), 11.0, 600, cx, cy, 0.5, cw, ink)?;
        }
        Ok(())
    }

    fn month_small(&self, dc: &Dc, w: &Widget, rc: Rect, look: &Look) -> r::R<()> {
        self.month_at(dc, w, rc, look)
    }

    /// An event as a pill: its sign on a disc, its name.
    #[allow(clippy::too_many_arguments)]
    fn event_pill(&self, dc: &Dc, it: &calendar::Item, x: f32, cy: f32, wide: f32, look: &Look) -> r::R<()> {
        let c = tinted(if it.holiday { PURPLE } else { BLUE }, look);
        r::fill_round(dc, r::rect(x, cy - 9.25, wide, 18.5), 9.25, alpha(c, if look.mono { 0.18 } else if look.light { 0.10 } else { 0.12 }))?;
        disc(dc, x + 9.25, cy, 8.6, c)?;
        if !look.mono {
            // (A star for a holiday, a dot for what one wrote oneself.)
            let hole = if look.light { rgba(255, 255, 255, 1.0) } else { ground(false) };
            if it.holiday {
                let pts: Vec<(f32, f32)> = (0..10).map(|i| ((i as f32 * 36.0f32).to_radians(), if i % 2 == 0 { 5.6 } else { 2.5 })).map(|(a, r)| (x + 9.25 + r * a.sin(), cy + 0.4 - r * a.cos())).collect();
                gfx::fill_c(dc, &gfx::polyline(&self.gpu.factory, &pts, true)?, hole)?;
            } else {
                disc(dc, x + 9.25, cy, 2.6, hole)?;
            }
        }
        let ink = if look.mono { look.fg } else if look.light { gfx::mix(c, rgba(0, 0, 0, 1.0), 0.74) } else { gfx::mix(c, rgba(255, 255, 255, 1.0), 0.06) };
        self.pen(dc).say(&it.title, 14.0, 600, x + 20.5, cy, 0.0, wide - 26.0, ink).map(|_| ())
    }

    /// Medium: the weekday, the day and what is on it; beside that the next days with something on them.
    fn up_next(&self, dc: &Dc, w: &Widget, rc: Rect, look: &Look) -> r::R<()> {
        let pen = self.pen(dc);
        let today = data::now_in("").day();
        let day = |z: i64| {
            let (y, mo, d) = cal::date(z);
            data::Now { y, mo, d, ..Default::default() }
        };
        let quiet = alpha(look.fg, 0.56);
        let x = rc.x + EDGE_IN + 1.0;
        let wide = rc.w * 0.5 - 24.0;
        pen.say(&data::date_text(&day(today), "dddd").to_uppercase(), 12.5, 600, x, rc.y + 24.5, 0.0, wide, read(look, accent(w, tinted(RED, look))))?;
        self.figure(dc, &day(today).d.to_string(), 33.0, 400, x, rc.y + 48.5 + 33.0 * 0.352, 0.0, wide, look.fg)?;
        let own = self.day_items(today);
        if own.is_empty() {
            pen.say(self.widget_label("wNoEventsToday"), 15.0, 400, x, rc.y + 109.0, 0.0, wide + 14.0, quiet)?;
        }
        for (i, it) in own.iter().take(3).enumerate() {
            self.event_pill(dc, it, x, rc.y + 88.0 + i as f32 * 23.0, wide, look)?;
        }
        // (Each day once, over what is on it.)
        let (rx, right) = (rc.x + rc.w * 0.5 + 13.0, rc.right() - 6.5);
        let (mut y, mut last) = (rc.y + 24.5, 0);
        for (z, it) in self.upcoming(today + 1, 6) {
            let new = z != last;
            if y + if new { 20.5 } else { 0.0 } > rc.bottom() - 12.0 {
                break;
            }
            if new {
                pen.say(&data::date_text(&day(z), "dddd, MMM d").to_uppercase(), 12.0, 600, rx, y, 0.0, right - rx, quiet)?;
                y += 20.5;
                last = z;
            }
            self.event_pill(dc, &it, rx, y, right - rx, look)?;
            y += 24.0;
        }
        Ok(())
    }

    // ---- clock -----------------------------------------------------------------------------

    /// The round clock: numerals, fine ticks between them, white hands on a thin stem, an orange hand for the seconds.
    fn glass_clock(&self, dc: &Dc, w: &Widget, rc: Rect, look: &Look) -> r::R<()> {
        let n = data::now_in(w.opt("tz"));
        let (d, rad) = (rc.w, rc.w / 2.0);
        let (cx, cy) = (rc.x + rad, rc.y + rad);
        let round = &self.shapes()?.round;
        let fg = look.fg;
        let at = |deg: f32, r: f32| {
            let (s, c) = deg.to_radians().sin_cos();
            (cx + s * r, cy - c * r)
        };
        let marks = w.opt("marks");
        for i in (0..60).filter(|i| marks != "none" && (marks != "hours" || i % 5 == 0)) {
            let a = i as f32 * 6.0;
            let ((x0, y0), (x1, y1)) = (at(a, rad * 0.905), at(a, rad * 0.95));
            seg(dc, x0, y0, x1, y1, alpha(fg, if i % 5 == 0 { 0.75 } else { 0.32 }), d * 0.0065, round)?;
        }
        let fs = d * 0.118;
        for h in 1..=12 {
            let (x, y) = at(h as f32 * 30.0, rad * 0.755);
            self.text(dc, &h.to_string(), Face::Display, fs, 600, x, y + fs * 0.352, 0.5, fs * 2.0, fg)?;
        }
        if !w.opt("tz").is_empty() {
            self.text(dc, w.opt("place"), Face::Text, (d * 0.056).max(11.0), 600, cx, cy - rad * 0.27, 0.5, rad * 0.9, alpha(fg, 0.7))?;
        }
        let hours = ((n.h % 12) as f32 + n.mi as f32 / 60.0 + n.s as f32 / 3600.0) * 30.0;
        let mins = (n.mi as f32 + n.s as f32 / 60.0) * 6.0;
        for (deg, len) in [(hours, 0.5), (mins, 0.84)] {
            let ((x0, y0), (x1, y1), (x2, y2)) = (at(deg, 0.0), at(deg, rad * 0.16), at(deg, rad * len));
            seg(dc, x0, y0, x1, y1, fg, d * 0.018, round)?;
            seg(dc, x1, y1, x2, y2, fg, d * 0.041, round)?;
        }
        disc(dc, cx, cy, d * 0.028, fg)?;
        if on(w, "seconds", true) {
            let c = accent(w, tinted(ORANGE, look));
            // (Each second it goes on, and no further.)
            let k = if self.springs(w) { ease_out(n.ms as f32 / 1000.0 / clock::SPRING_S) } else { 1.0 };
            let a = (n.s as f32 - 1.0 + k) * 6.0;
            let ((x0, y0), (x1, y1)) = (at(a + 180.0, rad * 0.16), at(a, rad * 0.9));
            seg(dc, x0, y0, x1, y1, c, (d * 0.0095).max(1.2), round)?;
            disc(dc, cx, cy, d * 0.0185, c)?;
        }
        disc(dc, cx, cy, d * 0.0085, if look.light { rgba(255, 255, 255, 1.0) } else { rgba(20, 20, 22, 1.0) })
    }

    // ---- weather ---------------------------------------------------------------------------

    /// The sky under the weather, at `at` on the desktop.
    pub(super) fn paint_glass_sky(&self, dc: &Dc, w: &Widget, at: Rect, rad: f32) -> r::R<()> {
        let Some(wx) = self.weather_of(w).0 else { return Ok(()) };
        let (code, day) = Self::sky_of(w, wx);
        let (a, b) = sky(code, day);
        gfx::fill_round_b(dc, at, rad, &Paint::linear(at.x, at.y, at.x, at.bottom(), &[(0.0, a), (1.0, b)]))
    }

    fn glass_weather(&self, dc: &Dc, w: &Widget, rc: Rect, wx: &data::Weather, look: &Look) -> r::R<()> {
        let colored = sky_colored(w);
        let fg = if colored { rgba(255, 255, 255, 1.0) } else { look.fg };
        if colored {
            self.wid.shade.set(0.0);
        }
        let quiet = alpha(fg, 0.66);
        let pen = self.pen(dc);
        let (code, day) = Self::sky_of(w, wx);
        let cond = if wx.text.is_empty() || !w.opt("testSky").is_empty() { weather::condition(self.lang, code) } else { wx.text.as_str() };
        let deg = weather::deg;
        let x = rc.x + EDGE_IN;
        let right = rc.right() - EDGE_IN;
        let hl = wx.days.first().map(|d| format!("{}{}  {}{}", self.widget_label("wHighShort"), deg(d.max), self.widget_label("wLowShort"), deg(d.min))).unwrap_or_default();
        let t = if self.moves(w) { self.anim_t(w.id, "forecast") } else { 1.0 };
        let step = |i: usize| ease_out(((t * weather::IN_S - 0.06 * i as f32) / 0.4).clamp(0.0, 1.0));
        let small = size_of(w) == "s";
        let place = |wide: f32| -> r::R<()> {
            let name = w.opt("place");
            let (seen, masked) = self.privacy_opacity(self.settings.privacy.place);
            if masked > 0.0 && !name.is_empty() {
                crate::draw::paint_private_bar(dc, crate::draw::private_bar(x, rc.y + 22.0, name.chars().count(), wide), fg, masked)?;
            }
            if seen > 0.0 {
                pen.say(name, 15.0, 600, x, rc.y + 22.5, 0.0, wide, alpha(fg, seen))?;
            }
            Ok(())
        };
        if small {
            place(rc.w - 2.0 * EDGE_IN)?;
            self.figure(dc, &deg(wx.temp), 42.0, 300, x, rc.y + 53.0 + 42.0 * 0.352, 0.0, rc.w - 2.0 * EDGE_IN, fg)?;
            sky_symbol(dc, !colored, &self.gpu.factory, &self.shapes()?.round, code, day, x + 11.5, rc.bottom() - 62.0, 17.0, fg)?;
            let old = self.weather_old_words(w, rc.w - 2.0 * EDGE_IN);
            pen.say(old.as_deref().unwrap_or(cond), 14.0, 500, x, rc.bottom() - 41.0, 0.0, rc.w - 2.0 * EDGE_IN, fg)?;
            return pen.say(&hl, 14.0, 500, x, rc.bottom() - 23.0, 0.0, rc.w - 2.0 * EDGE_IN, fg).map(|_| ());
        }
        place(rc.w * 0.5)?;
        self.figure(dc, &deg(wx.temp), 42.0, 300, x, rc.y + 53.0 + 42.0 * 0.352, 0.0, rc.w * 0.5, fg)?;
        sky_symbol(dc, !colored, &self.gpu.factory, &self.shapes()?.round, code, day, right - 9.5, rc.y + 26.5, 18.0, fg)?;
        let old = self.weather_old_words(w, rc.w * 0.45);
        pen.say(old.as_deref().unwrap_or(cond), 14.0, 500, right, rc.y + 46.0, 1.0, rc.w * 0.5, fg)?;
        pen.say(&hl, 14.0, 500, right, rc.y + 62.5, 1.0, rc.w * 0.5, fg)?;
        // The next hours, the days or what else there is to say about now, as chosen.
        let top = rc.y + 92.0;
        let facts = if w.opt("detail") == "details" { self.weather_facts(w, &wx.more) } else { vec![] };
        for (i, (label, value)) in facts.iter().take(3).enumerate() {
            let fx = x + i as f32 * (rc.w - 2.0 * EDGE_IN) / 3.0;
            pen.say(label, 11.0, 600, fx, top + 8.0, 0.0, 96.0, quiet)?;
            pen.say(value, 17.0, 600, fx, top + 30.0, 0.0, 96.0, fg)?;
        }
        let daily = w.opt("detail") == "daily";
        let columns: Vec<(String, u32, bool, String)> = if !facts.is_empty() {
            vec![]
        } else if daily {
            wx.days.iter().take(6).map(|d| {
                let (y, mo, dd) = d.date;
                (data::day_name(data::Now { y, mo, d: dd, ..Default::default() }.weekday(), false).to_string(), d.code, true, deg(d.max))
            }).collect()
        } else {
            // (From the next one on: now is over them.)
            wx.hours.iter().skip(1).take(6).map(|h| (weather::card::column_hour(h.h), h.code, h.day, deg(h.temp))).collect()
        };
        // (The first begins and the last ends where all else does, with as much room between any two.)
        let wide: Vec<f32> = columns.iter().map(|(label, _, _, temp)| self.text_width(label, Face::Text, 12.5, 600).max(self.text_width(temp, Face::Text, 14.0, 600)).max(24.0)).collect();
        let gap = (right - x - wide.iter().sum::<f32>()) / (columns.len().max(2) - 1) as f32;
        let mut left = x;
        for (i, ((label, code, day, temp), cw)) in columns.iter().zip(wide).enumerate() {
            let c = left + cw / 2.0;
            left += cw + gap;
            self.coming_in(dc, Rect::new(c - cw / 2.0 - 2.0, top, cw + 4.0, 62.0), step(i + 1), 0.0, 8.0, || {
                pen.say(label, 12.5, 600, c, top - 2.0, 0.5, cw + 4.0, quiet)?;
                sky_symbol(dc, !colored, &self.gpu.factory, &self.shapes()?.round, *code, *day, c, top + 21.5, 20.0, fg)?;
                pen.say(temp, 14.0, 600, c + 1.5, top + 46.0, 0.5, cw + 4.0, fg).map(|_| ())
            })?;
        }
        if size_of(w) != "l" {
            return Ok(());
        }
        let days: Vec<&data::Day> = wx.days.iter().skip(usize::from(wx.days.len() > 5)).take(5).collect();
        let (lo, hi) = (days.iter().map(|d| d.min).fold(f32::MAX, f32::min), days.iter().map(|d| d.max).fold(f32::MIN, f32::max));
        let f = weather::units(w) == "f";
        let c_of = |t: f32| if f { (t - 32.0) / 1.8 } else { t };
        let y0 = rc.y + 168.0;
        let rh = (rc.bottom() - 12.0 - y0) / 5.0;
        for (i, d) in days.iter().enumerate() {
            let cy = y0 + (i as f32 + 0.5) * rh;
            r::fill_rect(dc, r::rect(x, cy - rh / 2.0, rc.w - 2.0 * EDGE_IN, 1.0 / self.scale.max(1.0)), alpha(fg, 0.22))?;
            let e = step(5 + i);
            self.coming_in(dc, Rect::new(rc.x, cy - rh / 2.0, rc.w, rh), e, 0.0, 8.0, || {
                let (y, mo, dd) = d.date;
                pen.say(&data::day_name(data::Now { y, mo, d: dd, ..Default::default() }.weekday(), false), 13.0, 600, x, cy, 0.0, 60.0, fg)?;
                sky_symbol(dc, !colored, &self.gpu.factory, &self.shapes()?.round, d.code, true, x + 78.0, cy, 17.0, fg)?;
                let (b0, b1) = (x + 146.0, right - 40.0);
                pen.say(&deg(d.min), 13.0, 600, b0 - 8.0, cy, 1.0, 40.0, quiet)?;
                pen.say(&deg(d.max), 13.0, 600, right, cy, 1.0, 40.0, fg)?;
                r::fill_round(dc, r::rect(b0, cy - 2.0, b1 - b0, 4.0), 2.0, if colored { rgba(0, 0, 0, 0.18) } else { alpha(fg, 0.16) })?;
                let span = (hi - lo).max(1.0);
                let (l, h) = (b0 + (d.min.min(d.max) - lo) / span * (b1 - b0), b0 + (d.max.max(d.min) - lo) / span * (b1 - b0));
                let h = l + (h.max(l + 4.0) - l) * e;
                gfx::fill_round_b(dc, Rect::new(l, cy - 2.0, h - l, 4.0), 2.0, &Paint::linear(l, cy, h, cy, &if colored { [(0.0, weather::temp_color(c_of(d.min))), (1.0, weather::temp_color(c_of(d.max)))] } else { [(0.0, alpha(fg, 0.6)), (1.0, fg)] }))
            })?;
        }
        Ok(())
    }
}

/// The columns of a small month: where the first begins, how wide each is. (The two figures of a day in the first and in
/// the last one end where everything else does.)
fn month_columns(rc: Rect) -> (f32, f32) {
    const TWO: f32 = 13.5;
    let cw = (rc.w - 2.0 * EDGE_IN - TWO) / 6.0;
    (rc.x + EDGE_IN + (TWO - cw) / 2.0, cw)
}

fn disc(dc: &Dc, x: f32, y: f32, rad: f32, c: Color) -> r::R<()> {
    r::fill_round(dc, r::rect(x - rad, y - rad, 2.0 * rad, 2.0 * rad), rad, c)
}

/// How far in from the edge everything is.
const EDGE_IN: f32 = 16.0;

/// The weather as a flat symbol `s` high around (`cx`, `cy`): clouds in the color of the text, the sun yellow, the rain
/// blue.
#[allow(clippy::too_many_arguments)]
fn sky_symbol(dc: &Dc, mono: bool, f: &windows::Win32::Graphics::Direct2D::ID2D1Factory1, round: &windows::Win32::Graphics::Direct2D::ID2D1StrokeStyle, code: u32, day: bool, cx: f32, cy: f32, s: f32, ink: Color) -> r::R<()> {
    let sun_ink = if mono { ink } else { rgba(0xFF, 0xD6, 0x0A, 1.0) };
    let drop = if mono { alpha(ink, 0.75) } else { rgba(0x6A, 0xC4, 0xFF, 1.0) };
    let disc = |x: f32, y: f32, rad: f32, c: Color| disc(dc, x, y, rad, c);
    let sun = |x: f32, y: f32, k: f32| -> r::R<()> {
        disc(x, y, k * 0.27, sun_ink)?;
        for i in 0..8 {
            let (sn, cs) = (i as f32 * 45.0f32).to_radians().sin_cos();
            seg(dc, x + sn * k * 0.38, y - cs * k * 0.38, x + sn * k * 0.48, y - cs * k * 0.48, sun_ink, k * 0.075, round)?;
        }
        Ok(())
    };
    let moon = |x: f32, y: f32, d: f32, behind: Option<(f32, f32, f32)>| gfx::fill_c(dc, &gfx::moon(f, x, y, d, behind)?, if day { sun_ink } else { ink });
    // A cloud `k` wide with its foot at `y`.
    let cloud = |x: f32, y: f32, k: f32, c: Color| gfx::fill_c(dc, &gfx::cloud(f, x, y, k)?, c);
    // The sun or the moon behind the right of a cloud. (Measured on the iPhone's: the cloud 0.77 of the width.)
    let peeks = |x: f32, foot: f32, k: f32| -> r::R<()> {
        if day {
            // (Its rays end at the gap around the cloud.)
            let (sx, sy, d) = (x + 0.33 * k, foot - 0.56 * k, 0.40 * k);
            gfx::masked(dc, &gfx::around_cloud(f, x, foot, k, 1.4 * k)?, Rect::new(x - k, foot - 1.6 * k, 2.4 * k, 1.7 * k), || sun(sx, sy, d / 0.54))?;
        } else {
            moon(x + 0.5 * k, foot - 0.545 * k, 0.59 * k, Some((x, foot, k)))?;
        }
        cloud(x, foot, k, ink)
    };
    let falls = |snow: bool, storm: bool| -> r::R<()> {
        cloud(cx, cy + s * 0.12, s, ink)?;
        for i in 0..3 {
            let x = cx + (i as f32 - 1.0) * s * 0.27;
            if storm && i == 1 {
                let k = s * 0.36;
                let pts = [(0.1, 0.0), (-0.32, 0.56), (-0.02, 0.56), (-0.14, 1.0), (0.34, 0.4), (0.04, 0.4)].map(|(a, b)| (x + a * k, cy + s * 0.16 + b * k));
                gfx::fill_c(dc, &gfx::polyline(f, &pts, true)?, sun_ink)?;
            } else if snow {
                disc(x + s * 0.03, cy + s * if i == 1 { 0.44 } else { 0.32 }, s * 0.055, ink)?;
            } else {
                seg(dc, x + s * 0.045, cy + s * 0.23, x - s * 0.03, cy + s * 0.44, drop, s * 0.1, round)?;
            }
        }
        Ok(())
    };
    match code {
        0 if day => sun(cx, cy, s * 1.05),
        0 => moon(cx - s * 0.02, cy + s * 0.02, s * 0.92, None),
        1 | 2 => peeks(cx - s * 0.12, cy + s * 0.40, s * 0.92),
        45 | 48 => {
            cloud(cx, cy + s * 0.12, s, ink)?;
            [0.26, 0.42].into_iter().try_for_each(|y| seg(dc, cx - s * 0.36, cy + s * y, cx + s * 0.36, cy + s * y, alpha(ink, 0.75), s * 0.075, round))
        }
        80..=82 => {
            let (x, foot, k) = (cx - s * 0.12, cy + s * 0.14, s * 0.86);
            peeks(x, foot, k)?;
            // (Four drops, each other one lower.)
            (0..4).try_for_each(|i| {
                let (px, py) = (x + (i as f32 * 0.196 - 0.27) * k, foot + if i % 2 == 0 { 0.09 } else { 0.22 } * k);
                seg(dc, px, py, px - 0.071 * k, py + 0.143 * k, drop, k * 0.057, round)
            })
        }
        51..=67 => falls(false, false),
        71..=77 | 85 | 86 => falls(true, false),
        95..=99 => falls(false, true),
        _ => cloud(cx, cy + s * 0.32, s * 1.12, ink),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// (`DBX_SKY` = a file: all of them, 8 beside each other, 160 px each, BGRA.)
    #[test]
    fn the_moon_is_behind_the_right_of_the_cloud() {
        unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED); };
        let gpu = r::Gpu::new().unwrap();
        let shapes = gfx::Shapes::new(&gpu.factory).unwrap();
        let all = [(0, true), (2, true), (3, true), (45, true), (63, true), (81, true), (73, true), (95, true), (0, false), (2, false), (3, false), (48, false), (61, false), (80, false), (85, false), (96, false)];
        let (w, h) = (1280, 320);
        let px = gpu.render_pixels(w, h, 1.0, (0.0, 0.0), |dc| {
            r::fill_rect(dc, r::rect(0.0, 0.0, w as f32, h as f32), rgba(0x22, 0x26, 0x30, 1.0)).and_then(|_| {
                all.iter().enumerate().try_for_each(|(i, (code, day))| sky_symbol(dc, false, &gpu.factory, &shapes.round, *code, *day, (i % 8) as f32 * 160.0 + 80.0, (i / 8) as f32 * 160.0 + 80.0, 100.0, rgba(255, 255, 255, 1.0)))
            })
        }).unwrap();
        if let Some(f) = std::env::var_os("DBX_SKY") {
            std::fs::write(f, &px).unwrap();
        }
        // The cloudy night: from its cloud up to the right there is a gap, then the moon, then its opening.
        let at = |x: f32, y: f32| px[((240.0 + y) as usize * w as usize + (240.0 + x) as usize) * 4 + 1];
        let along: Vec<bool> = (0..60).map(|i| at(8.0 + i as f32 * 0.75, 14.0 - i as f32 * 0.85) > 128).collect();
        let changes = along.windows(2).filter(|w| w[0] != w[1]).count();
        assert!(along[0] && !along[59] && changes == 3, "{along:?}");
    }

    #[test]
    fn the_sky_is_dark_enough_for_white_letters() {
        for code in [0, 1, 2, 3, 45, 61, 71, 95] {
            for day in [true, false] {
                let (a, b) = sky(code, day);
                // (The words are in its upper half and over its foot.)
                assert!(gfx::lum(mix(a, b, 0.25)) < 0.62, "{code} {day}");
                assert!(gfx::lum(a) <= gfx::lum(b), "{code} {day}");
            }
        }
    }
}
