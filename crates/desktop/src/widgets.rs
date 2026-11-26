//! Widgets: a clock, a calendar, the weather, a photo slideshow and stock prices. Each is a box
//! (`BoxModel::widget`) that draws one of them instead of a title and icons, so it moves, sizes,
//! snaps, locks, goes to pages and takes the box's color like any box. Three styles: clean (the
//! frame and the facts), shaped (it looks like the thing: a clock face, a calendar page, a sky, a
//! print) and bold (the number is the design). Options are in its right-click menu. Weather and
//! stock prices come from the internet on threads of their own, from `HOSTS` only.

use crate::app::{accent, radius, App, Hit, T_WIDGET, T_WIDGET_GEO};
use crate::events::{self, Ev};
use deskboxes_core::cal;
use deskboxes_core::geom::{Pt, Rect};
use deskboxes_core::model::{BoxModel, CalEvent, Widget};
use deskboxes_core::snapshot::IconImage;
use deskboxes_i18n::Lang;
use deskboxes_render::{self as r, rgba, Color, Dc, RectF};
use serde_json::{json, Value};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::SYSTEMTIME;
use windows::Win32::Graphics::DirectWrite::IDWriteTextFormat;

pub const KINDS: [&str; 5] = ["clock", "calendar", "weather", "photos", "stocks"];
/// Where widget data may come from (HTTPS only, `update::http::get_from`).
const HOSTS: [&str; 3] = ["api.open-meteo.com", "geocoding-api.open-meteo.com", "query1.finance.yahoo.com"];
const FONT: &str = "Segoe UI Variable Display";
const PAD: f32 = 12.0;
const FADE_S: f32 = 0.8;
const WEATHER_EVERY: Duration = Duration::from_secs(30 * 60);
const STOCKS_EVERY: Duration = Duration::from_secs(5 * 60);
const RETRY: Duration = Duration::from_secs(5 * 60);

fn rf(x: Rect) -> RectF {
    RectF { left: x.x, top: x.y, right: x.right(), bottom: x.bottom() }
}

fn tr(l: Lang, pl: &'static str, en: &'static str) -> &'static str {
    if l == Lang::Pl {
        pl
    } else {
        en
    }
}

fn with_a(c: Color, a: f32) -> Color {
    Color { a: c.a * a, ..c }
}

/// What the text field is typed in for: a box title, or a widget's.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum EditFor {
    Title,
    /// A new event on this day (days since 1970).
    Event(i64),
    Place,
    Tickers,
}

/// A place weather can be shown for (a city search's result).
#[derive(Clone, Debug)]
pub struct Place {
    pub name: String,
    pub area: String,
    pub lat: f64,
    pub lon: f64,
}

#[derive(Clone, Debug)]
pub struct WeatherData {
    pub temp: f32,
    pub code: u32,
    pub day: bool,
    /// The next days: (day, code, max, min).
    pub days: Vec<(i64, u32, f32, f32)>,
}

#[derive(Clone, Debug)]
pub struct Quote {
    pub sym: String,
    pub name: String,
    pub price: f64,
    pub prev: f64,
    pub series: Vec<f64>,
}

/// Something a widget's thread found out.
pub enum WidgetEv {
    Weather { id: u32, key: String, r: Result<WeatherData, String>, place: Option<Place> },
    Places { id: u32, query: String, list: Vec<Place> },
    Stocks { id: u32, key: String, r: Result<Vec<Quote>, String> },
    PhotoList { id: u32, folder: String, files: Vec<String> },
    Photo { id: u32, path: String, img: Option<IconImage> },
}

struct Fetched<T> {
    key: String,
    at: Instant,
    data: Option<T>,
    failed: bool,
}

struct Photos {
    folder: String,
    files: Vec<String>,
    idx: usize,
    cur: Option<(r::Bitmap, String)>,
    prev: Option<(r::Bitmap, Instant)>,
    due: Instant,
}

/// The calendar shown: a month, or a day (`day`, days since 1970).
#[derive(Clone, Copy)]
pub struct CalView {
    pub y: i32,
    pub m: u32,
    pub day: Option<i64>,
}

#[derive(Default)]
pub struct State {
    fonts: RefCell<HashMap<(u32, i32), IDWriteTextFormat>>,
    cal: HashMap<u32, CalView>,
    weather: HashMap<u32, Fetched<WeatherData>>,
    stocks: HashMap<u32, Fetched<Vec<Quote>>>,
    photos: HashMap<u32, Photos>,
    /// Being fetched: (widget, what: 0 weather, 1 stocks, 2 photo list, 3 a photo).
    busy: HashSet<(u32, u8)>,
    /// The place search of the open field: what was searched, what was found, which is picked.
    places_q: String,
    places: Vec<Place>,
    place_sel: usize,
    /// Enter was pressed before the results came: take the first one then.
    place_pick: Option<(u32, String)>,
}

/// A day's line on the calendar: a holiday (`off`: a day off), or an event (`ev`: its index).
#[derive(Clone)]
struct Mark {
    text: String,
    time: String,
    off: bool,
    ev: Option<usize>,
}

struct MonthLay {
    title: Rect,
    prev: Rect,
    next: Rect,
    band: Option<Rect>,
    wd_y: f32,
    grid: Rect,
    start: i64,
    footer: Option<Rect>,
}

struct DayLay {
    back: Rect,
    title: Rect,
    rows: Vec<(Rect, Mark)>,
    add: Rect,
}

fn now() -> SYSTEMTIME {
    unsafe { windows::Win32::System::SystemInformation::GetLocalTime() }
}

fn today() -> i64 {
    let t = now();
    cal::days(t.wYear as i32, t.wMonth as u32, t.wDay as u32)
}

fn locale_info(kind: u32) -> String {
    let mut buf = [0u16; 80];
    let n = unsafe { windows::Win32::Globalization::GetLocaleInfoEx(windows::core::PCWSTR::null(), kind, Some(&mut buf)) };
    String::from_utf16_lossy(&buf[..(n.max(1) as usize - 1).min(buf.len())])
}

/// The week starts on Sunday (Windows' regional format).
fn sunday_first() -> bool {
    locale_info(0x100C) == "6" // LOCALE_IFIRSTDAYOFWEEK
}

fn locale_24h() -> bool {
    locale_info(0x1003).contains('H') // LOCALE_STIMEFORMAT
}

/// Fahrenheit where Windows measures in US units.
fn locale_us_units() -> bool {
    locale_info(0x0D) == "1" // LOCALE_IMEASURE
}

/// The Windows region as two letters ("PL", "US").
fn region() -> String {
    let mut buf = [0u16; 16];
    let n = unsafe { windows::Win32::Globalization::GetUserDefaultGeoName(&mut buf) };
    String::from_utf16_lossy(&buf[..(n.max(1) as usize - 1).min(buf.len())]).to_uppercase()
}

/// The city of the PC's time zone ("Europe/Warsaw" → "Warsaw"), from Windows' ICU: the first
/// guess for the weather's place, without asking where the PC is.
fn tz_city() -> Option<String> {
    use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
    unsafe {
        let m = LoadLibraryW(windows::core::w!("icu.dll")).ok()?;
        let f = GetProcAddress(m, windows::core::s!("ucal_getDefaultTimeZone"))?;
        let f: unsafe extern "C" fn(*mut u16, i32, *mut i32) -> i32 = std::mem::transmute(f);
        let mut buf = [0u16; 64];
        let mut ec = 0i32;
        let n = f(buf.as_mut_ptr(), buf.len() as i32, &mut ec);
        if ec > 0 || n <= 0 {
            return None;
        }
        let id = String::from_utf16_lossy(&buf[..n as usize]);
        (id.contains('/') && !id.starts_with("Etc/")).then(|| id.rsplit('/').next().unwrap_or("").replace('_', " "))
    }
}

fn enc(s: &str) -> String {
    s.bytes()
        .map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") })
        .collect()
}

fn get_json(url: &str) -> Result<Value, String> {
    let body = crate::update::http::get_from(url, &HOSTS, 4 << 20)?;
    serde_json::from_slice(&body).map_err(|e| format!("bad answer: {e}"))
}

fn geocode(q: &str, l: Lang) -> Result<Vec<Place>, String> {
    let v = get_json(&format!("https://geocoding-api.open-meteo.com/v1/search?name={}&count=6&language={}&format=json", enc(q), l.code()))?;
    Ok(v["results"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|p| {
                    let area = [p["admin1"].as_str(), p["country"].as_str()].into_iter().flatten().collect::<Vec<_>>().join(", ");
                    Some(Place { name: p["name"].as_str()?.to_string(), area, lat: p["latitude"].as_f64()?, lon: p["longitude"].as_f64()? })
                })
                .collect()
        })
        .unwrap_or_default())
}

fn fetch_weather(lat: f64, lon: f64, f: bool) -> Result<WeatherData, String> {
    let v = get_json(&format!(
        "https://api.open-meteo.com/v1/forecast?latitude={lat:.4}&longitude={lon:.4}&current=temperature_2m,weather_code,is_day&daily=weather_code,temperature_2m_max,temperature_2m_min&timezone=auto&forecast_days=6{}",
        if f { "&temperature_unit=fahrenheit" } else { "" }
    ))?;
    let c = &v["current"];
    let num = |x: &Value| x.as_f64().unwrap_or(0.0) as f32;
    let d = &v["daily"];
    let days = d["time"]
        .as_array()
        .map(|a| {
            a.iter()
                .enumerate()
                .filter_map(|(i, t)| {
                    let (y, m, dd) = cal::parse_date(t.as_str()?)?;
                    Some((cal::days(y, m, dd), d["weather_code"][i].as_u64().unwrap_or(0) as u32, num(&d["temperature_2m_max"][i]), num(&d["temperature_2m_min"][i])))
                })
                .collect()
        })
        .unwrap_or_default();
    if c["temperature_2m"].is_null() {
        return Err("no current weather in the answer".into());
    }
    Ok(WeatherData { temp: num(&c["temperature_2m"]), code: c["weather_code"].as_u64().unwrap_or(0) as u32, day: c["is_day"].as_u64().unwrap_or(1) == 1, days })
}

fn fetch_quotes(syms: &[String]) -> Result<Vec<Quote>, String> {
    let mut out = vec![];
    let mut last_err = None;
    for s in syms {
        match get_json(&format!("https://query1.finance.yahoo.com/v8/finance/chart/{}?range=1d&interval=15m", enc(s))) {
            Ok(v) => {
                let res = &v["chart"]["result"][0];
                let m = &res["meta"];
                let Some(price) = m["regularMarketPrice"].as_f64() else {
                    last_err = Some(format!("{s}: no price"));
                    continue;
                };
                let prev = m["chartPreviousClose"].as_f64().or(m["previousClose"].as_f64()).unwrap_or(price);
                let series = res["indicators"]["quote"][0]["close"].as_array().map(|a| a.iter().filter_map(|x| x.as_f64()).collect()).unwrap_or_default();
                let name = m["shortName"].as_str().or(m["longName"].as_str()).unwrap_or("").to_string();
                out.push(Quote { sym: m["symbol"].as_str().unwrap_or(s).to_string(), name, price, prev, series });
            }
            Err(e) => last_err = Some(e),
        }
    }
    if out.is_empty() {
        Err(last_err.unwrap_or_else(|| "no symbols".into()))
    } else {
        Ok(out)
    }
}

const PHOTO_EXT: [&str; 11] = ["jpg", "jpeg", "png", "bmp", "gif", "webp", "tif", "tiff", "heic", "heif", "jxr"];

/// The pictures in a folder and its subfolders (three levels, 5000 at most), by name.
fn list_photos(folder: &str) -> Vec<String> {
    fn walk(d: &std::path::Path, depth: u32, out: &mut Vec<String>) {
        let Ok(rd) = std::fs::read_dir(d) else { return };
        for e in rd.flatten() {
            if out.len() >= 5000 {
                return;
            }
            let p = e.path();
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_dir() {
                if depth < 3 {
                    walk(&p, depth + 1, out);
                }
            } else if p.extension().and_then(|x| x.to_str()).map(|x| PHOTO_EXT.contains(&x.to_ascii_lowercase().as_str())).unwrap_or(false) {
                out.push(p.display().to_string());
            }
        }
    }
    let mut v = vec![];
    walk(std::path::Path::new(folder), 0, &mut v);
    v.sort();
    v
}

fn shuffle(v: &mut [String]) {
    let mut s = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(7) | 1;
    for i in (1..v.len()).rev() {
        s ^= s << 13;
        s ^= s >> 7;
        s ^= s << 17;
        v.swap(i, (s % (i as u64 + 1)) as usize);
    }
}

/// What the weather is, in words, and the picture for it.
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

impl App {
    // ------------------------------------------------------------------ text

    fn wtf(&self, size: f32, weight: i32) -> Option<IDWriteTextFormat> {
        let key = ((size * 4.0).round() as u32, weight);
        if let Some(f) = self.wid.fonts.borrow().get(&key) {
            return Some(f.clone());
        }
        let f = self.gpu.text_format_weight(FONT, size, weight).ok()?;
        self.wid.fonts.borrow_mut().insert(key, f.clone());
        Some(f)
    }

    fn wmeasure(&self, s: &str, size: f32, weight: i32) -> f32 {
        self.wtf(size, weight).and_then(|tf| self.gpu.label(&tf, s, 10_000.0, size * 1.25, 1, false).ok()).map(|l| r::text_width(&l)).unwrap_or(0.0)
    }

    /// One line of text, its top at `y`: `x` is its left (`align` 0), middle (1) or right (2).
    /// Cut with an ellipsis past `max_w`. Returns its width.
    #[allow(clippy::too_many_arguments)]
    fn wtext(&self, dc: &Dc, s: &str, size: f32, weight: i32, x: f32, y: f32, max_w: f32, align: u8, c: Color) -> r::R<f32> {
        let Some(tf) = self.wtf(size, weight) else { return Ok(0.0) };
        let l = self.gpu.label(&tf, s, max_w.max(1.0), size * 1.25, 1, false)?;
        let w = r::text_width(&l);
        let x0 = match align {
            1 => x - w / 2.0,
            2 => x - w,
            _ => x,
        };
        r::draw_text(dc, &l, x0.round(), y.round(), c)?;
        Ok(w)
    }

    /// The same, centred on `cy`.
    #[allow(clippy::too_many_arguments)]
    fn wtext_mid(&self, dc: &Dc, s: &str, size: f32, weight: i32, x: f32, cy: f32, max_w: f32, align: u8, c: Color) -> r::R<f32> {
        self.wtext(dc, s, size, weight, x, cy - size * 0.625, max_w, align, c)
    }

    fn locale(&self) -> &'static str {
        if self.lang == Lang::Pl {
            "pl-PL"
        } else {
            "en-US"
        }
    }

    /// A day (days since 1970) as Windows writes it with `pat` ("dddd, d MMMM").
    fn fmt_day(&self, z: i64, pat: &str) -> String {
        let (y, m, d) = cal::date(z);
        let st = SYSTEMTIME { wYear: y as u16, wMonth: m as u16, wDay: d as u16, wDayOfWeek: ((cal::weekday(y, m, d) + 1) % 7) as u16, ..Default::default() };
        let loc = windows::core::HSTRING::from(self.locale());
        let p = windows::core::HSTRING::from(pat);
        let mut buf = [0u16; 128];
        let n = unsafe {
            windows::Win32::Globalization::GetDateFormatEx(
                windows::core::PCWSTR(loc.as_ptr()),
                windows::Win32::Globalization::ENUM_DATE_FORMATS_FLAGS(0),
                Some(&st),
                windows::core::PCWSTR(p.as_ptr()),
                Some(&mut buf),
                windows::core::PCWSTR::null(),
            )
        };
        let s = String::from_utf16_lossy(&buf[..(n.max(1) as usize - 1).min(buf.len())]);
        let mut c = s.chars();
        match c.next() {
            Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
            None => s,
        }
    }

    fn long_day(&self, z: i64) -> String {
        self.fmt_day(z, tr(self.lang, "dddd, d MMMM", "dddd, MMMM d"))
    }

    fn weekday_short(&self, wd: u32) -> &'static str {
        const PL: [&str; 7] = ["Pn", "Wt", "Śr", "Cz", "Pt", "So", "Nd"];
        const EN: [&str; 7] = ["Mo", "Tu", "We", "Th", "Fr", "Sa", "Su"];
        if self.lang == Lang::Pl {
            PL[wd as usize % 7]
        } else {
            EN[wd as usize % 7]
        }
    }

    // ------------------------------------------------------------------ widgets in the layout

    fn widget_of(&self, id: u32) -> Option<&Widget> {
        self.box_by_id(id).and_then(|b| b.widget.as_ref())
    }

    pub fn is_widget_box(&self, id: u32) -> bool {
        self.widget_of(id).is_some()
    }

    /// Every widget of every page (those of other screens' pages too, so they keep their data).
    fn all_widgets(&self) -> Vec<(u32, Widget, Rect)> {
        self.layout
            .boxes
            .iter()
            .chain(self.layout.parked.values().flat_map(|p| p.boxes.iter()))
            .filter_map(|b| b.widget.clone().map(|w| (b.id, w, b.rect)))
            .collect()
    }

    fn set_opt(&mut self, id: u32, k: &str, v: &str) {
        let (k, v) = (k.to_string(), v.to_string());
        self.change_layout(|l, _| {
            if let Some(w) = l.boxes.iter_mut().find(|b| b.id == id).and_then(|b| b.widget.as_mut()) {
                if v.is_empty() {
                    w.opts.remove(&k);
                } else {
                    w.opts.insert(k, v);
                }
            }
        });
        self.widgets_tick();
    }

    fn widget_name(l: Lang, kind: &str) -> &'static str {
        match kind {
            "clock" => tr(l, "Zegar", "Clock"),
            "calendar" => tr(l, "Kalendarz", "Calendar"),
            "weather" => tr(l, "Pogoda", "Weather"),
            "photos" => tr(l, "Zdjęcia", "Photos"),
            _ => tr(l, "Notowania", "Stocks"),
        }
    }

    /// The desktop menu's "Add widget" submenu.
    pub fn add_widget_entry(&self) -> Value {
        let l = self.lang;
        let glyph = |k: &str| match k {
            "clock" => "\u{E121}",
            "calendar" => "\u{E787}",
            "weather" => "\u{E753}",
            "photos" => "\u{EB9F}",
            _ => "\u{E9D2}",
        };
        let kids: Vec<Value> = KINDS.iter().map(|k| json!({ "id": format!("dbx.w.add:{k}"), "text": App::widget_name(l, k), "glyph": glyph(k) })).collect();
        json!({ "id": "dbx.w.addmenu", "text": tr(l, "Dodaj widżet", "Add widget"), "glyph": "\u{F0E2}", "children": kids })
    }

    fn add_widget(&mut self, kind: &str, at: Pt) {
        let (w, h) = match kind {
            "clock" => (240.0, 124.0),
            "calendar" => (290.0, 310.0),
            "weather" => (290.0, 200.0),
            "photos" => (340.0, 240.0),
            _ => (290.0, 210.0),
        };
        let bounds = Rect::new(0.0, 0.0, self.size_dip.0, self.size_dip.1);
        let r = Rect::new(at.x, at.y, w, h).clamp_into(&self.work.clamp_into(&bounds));
        let mut wd = Widget { kind: kind.to_string(), style: "clean".into(), ..Default::default() };
        if kind == "stocks" {
            wd.opts.insert("tickers".into(), "^GSPC,AAPL,MSFT".into());
        }
        let title = App::widget_name(self.lang, kind).to_string();
        let style = self.settings.default_style.clone();
        self.change_layout(|l, _| {
            deskboxes_core::layout::create_widget(l, r, &title, style, wd);
        });
        log::info!("widget {kind} added at {:.0},{:.0}", r.x, r.y);
        self.widgets_tick();
    }

    // ------------------------------------------------------------------ the clock

    pub(crate) fn paint_widget(&self, dc: &Dc, b: &BoxModel, rect: Rect, light: bool) -> r::R<()> {
        let Some(w) = b.widget.as_ref() else { return Ok(()) };
        let fg = if light { rgba(0, 0, 0, 0.9) } else { rgba(255, 255, 255, 1.0) };
        r::push_clip(dc, rf(rect));
        let res = match w.kind.as_str() {
            "clock" => self.paint_clock(dc, w, rect, fg, light),
            "calendar" => self.paint_calendar(dc, b.id, w, rect, fg, light),
            "weather" => self.paint_weather(dc, b.id, w, rect, fg, light),
            "photos" => self.paint_photos(dc, b.id, w, rect, fg, light),
            _ => self.paint_stocks(dc, b.id, w, rect, fg, light),
        };
        r::pop_clip(dc);
        res?;
        if self.box_edit.as_ref().map(|e| e.id == b.id).unwrap_or(false) {
            self.paint_title_field(dc, light)?;
            self.paint_field_extras(dc, rect, light)?;
        }
        Ok(())
    }

    fn clock_24h(w: &Widget) -> bool {
        match w.opt("h24") {
            "1" => true,
            "0" => false,
            _ => locale_24h(),
        }
    }

    fn paint_clock(&self, dc: &Dc, w: &Widget, r0: Rect, fg: Color, light: bool) -> r::R<()> {
        let t = now();
        let (hh, mm, ss) = (t.wHour as u32, t.wMinute as u32, t.wSecond as u32);
        let secs = w.opt("seconds") == "1";
        let h24 = App::clock_24h(w);
        let time = if h24 { format!("{hh}:{mm:02}") } else { format!("{}:{mm:02}", (hh + 11) % 12 + 1) };
        let ampm = if h24 { "" } else if hh < 12 { "AM" } else { "PM" };
        let z = today();
        let dim = with_a(fg, 0.62);
        let (cx, cy) = (r0.x + r0.w / 2.0, r0.y + r0.h / 2.0);
        let (ar, ag, ab) = accent();
        match w.style.as_str() {
            "shaped" => {
                // A clock face.
                let rad = (r0.w.min(r0.h) / 2.0 - 10.0).max(10.0);
                let face = if light { rgba(255, 255, 255, 0.92) } else { rgba(28, 28, 28, 0.9) };
                let ink = if light { rgba(20, 20, 20, 1.0) } else { rgba(245, 245, 245, 1.0) };
                r::fill_ellipse(dc, cx, cy, rad, rad, face)?;
                r::stroke_ellipse(dc, cx, cy, rad - 0.5, rad - 0.5, with_a(ink, 0.12), 1.0)?;
                for i in 0..60 {
                    let a = i as f32 / 60.0 * std::f32::consts::TAU;
                    let (s, c) = a.sin_cos();
                    let big = i % 5 == 0;
                    if !big && rad < 60.0 {
                        continue;
                    }
                    let (r1, r2) = (rad * if big { 0.84 } else { 0.9 }, rad * 0.94);
                    r::line(dc, cx + s * r1, cy - c * r1, cx + s * r2, cy - c * r2, with_a(ink, if big { 0.8 } else { 0.3 }), if big { (rad * 0.035).max(1.5) } else { 1.0 })?;
                }
                // The day in the face.
                let day = self.fmt_day(z, "ddd d").to_uppercase();
                self.wtext_mid(dc, &day, (rad * 0.12).max(9.0), 600, cx, cy + rad * 0.42, rad, 1, with_a(ink, 0.55))?;
                let hand = |frac: f32, len: f32, width: f32, c: Color| -> r::R<()> {
                    let a = frac * std::f32::consts::TAU;
                    let (s, co) = a.sin_cos();
                    r::line(dc, cx - s * len * 0.12, cy + co * len * 0.12, cx + s * len, cy - co * len, c, width)
                };
                let m = mm as f32 + ss as f32 / 60.0;
                hand(((hh % 12) as f32 + m / 60.0) / 12.0, rad * 0.5, (rad * 0.065).max(3.0), ink)?;
                hand(m / 60.0, rad * 0.76, (rad * 0.045).max(2.0), ink)?;
                if secs {
                    hand(ss as f32 / 60.0, rad * 0.84, (rad * 0.015).max(1.2), rgba(ar, ag, ab, 1.0))?;
                }
                r::fill_ellipse(dc, cx, cy, (rad * 0.05).max(3.0), (rad * 0.05).max(3.0), if secs { rgba(ar, ag, ab, 1.0) } else { ink })?;
            }
            "bold" => {
                // The time as big as the widget lets it be.
                let size = (r0.h * 0.62).min(r0.w / (time.chars().count() as f32 * 0.56 + if secs { 0.9 } else { 0.0 }));
                let tw = self.wmeasure(&time, size, 700);
                let sw = if secs { self.wmeasure(&format!("{ss:02}"), size * 0.32, 600) + 6.0 } else { 0.0 };
                let x = cx - (tw + sw) / 2.0;
                self.wtext_mid(dc, &time, size, 700, x, cy + size * 0.06, r0.w, 0, fg)?;
                if secs {
                    self.wtext(dc, &format!("{ss:02}"), size * 0.32, 600, x + tw + 6.0, cy - size * 0.32, r0.w, 0, rgba(ar, ag, ab, 1.0))?;
                }
                let top = format!("{}{}", self.fmt_day(z, "dddd d").to_uppercase(), if ampm.is_empty() { String::new() } else { format!(" · {ampm}") });
                self.wtext(dc, &top, 11.0, 600, r0.x + PAD, r0.y + PAD - 4.0, r0.w - 2.0 * PAD, 0, dim)?;
            }
            _ => {
                let size = (r0.h * 0.42).min(r0.w / (time.chars().count() as f32 * 0.6 + if secs { 1.0 } else { 0.0 } + if ampm.is_empty() { 0.0 } else { 0.9 }));
                let tw = self.wmeasure(&time, size, 400);
                let tail = if secs { format!(":{ss:02}") } else { String::new() };
                let tail = format!("{tail}{}", if ampm.is_empty() { String::new() } else { format!(" {ampm}") });
                let sw = if tail.is_empty() { 0.0 } else { self.wmeasure(&tail, size * 0.4, 400) };
                let date = self.long_day(z);
                let block_h = size * 1.1 + 22.0;
                let ty = cy - block_h / 2.0 + size * 0.55;
                let x = cx - (tw + sw) / 2.0;
                self.wtext_mid(dc, &time, size, 400, x, ty, r0.w, 0, fg)?;
                if !tail.is_empty() {
                    self.wtext(dc, &tail, size * 0.4, 400, x + tw, ty - size * 0.08, r0.w, 0, dim)?;
                }
                self.wtext_mid(dc, &date, 13.0, 400, cx, ty + size * 0.55 + 14.0, r0.w - 2.0 * PAD, 1, dim)?;
            }
        }
        Ok(())
    }

    // ------------------------------------------------------------------ the calendar

    fn holiday_country(&self) -> String {
        match self.settings.calendar.holidays.as_str() {
            "" => region(),
            c => c.to_string(),
        }
    }

    /// Holidays and events from day `from` to `to` (days since 1970, inclusive).
    fn marks(&self, from: i64, to: i64) -> HashMap<i64, Vec<Mark>> {
        let mut m: HashMap<i64, Vec<Mark>> = HashMap::new();
        let (y0, y1) = (cal::date(from).0, cal::date(to).0);
        let country = self.holiday_country();
        let pl = self.lang == Lang::Pl;
        for y in y0..=y1 {
            for h in cal::holidays(&country, y, pl) {
                let z = cal::days(y, h.m, h.d);
                if (from..=to).contains(&z) {
                    m.entry(z).or_default().push(Mark { text: h.name.to_string(), time: String::new(), off: h.day_off, ev: None });
                }
            }
        }
        for (i, e) in self.settings.calendar.events.iter().enumerate() {
            let Some((ey, em, ed)) = cal::parse_date(&e.date) else { continue };
            let years: Vec<i32> = if e.yearly { (y0.max(ey)..=y1).collect() } else { vec![ey] };
            for y in years {
                if ed > cal::days_in_month(y, em) {
                    continue;
                }
                let z = cal::days(y, em, ed);
                if (from..=to).contains(&z) {
                    m.entry(z).or_default().push(Mark { text: e.title.clone(), time: e.time.clone(), off: false, ev: Some(i) });
                }
            }
        }
        for v in m.values_mut() {
            v.sort_by(|a, b| (a.ev.is_some(), a.time.as_str()).cmp(&(b.ev.is_some(), b.time.as_str())));
        }
        m
    }

    fn cal_view(&self, id: u32, w: &Widget) -> CalView {
        self.wid.cal.get(&id).copied().unwrap_or_else(|| {
            let t = now();
            CalView { y: t.wYear as i32, m: t.wMonth as u32, day: (w.opt("view") == "day").then(today) }
        })
    }

    fn paper(&self) -> (Color, Color) {
        if self.light {
            (rgba(252, 252, 250, 1.0), rgba(20, 20, 20, 0.92))
        } else {
            (rgba(40, 40, 40, 1.0), rgba(255, 255, 255, 0.95))
        }
    }

    fn red(&self, light: bool) -> Color {
        if light {
            rgba(196, 43, 28, 1.0)
        } else {
            rgba(255, 128, 116, 1.0)
        }
    }

    fn month_lay(&self, w: &Widget, r0: Rect, v: CalView) -> MonthLay {
        let shaped = w.style == "shaped";
        let head_h = if shaped { (r0.h * 0.2).clamp(38.0, 60.0) } else { 30.0 };
        let ty = if shaped { r0.y } else { r0.y + PAD - 4.0 };
        let next = Rect::new(r0.right() - PAD - 26.0, ty + (head_h - 26.0) / 2.0, 26.0, 26.0);
        let prev = next.offset(-28.0, 0.0);
        let title = Rect::new(r0.x + PAD, ty, (prev.x - r0.x - PAD - 4.0).max(10.0), head_h);
        let band = shaped.then(|| Rect::new(r0.x, r0.y, r0.w, head_h));
        let wd_y = ty + head_h + 4.0;
        let grid_top = wd_y + 20.0;
        let footer = (r0.h > 320.0).then(|| Rect::new(r0.x + PAD, r0.bottom() - PAD - 22.0, r0.w - 2.0 * PAD, 22.0));
        let bottom = footer.map(|f| f.y - 4.0).unwrap_or(r0.bottom() - PAD + 2.0);
        MonthLay { title, prev, next, band, wd_y, grid: Rect::new(r0.x + PAD - 4.0, grid_top, r0.w - 2.0 * PAD + 8.0, (bottom - grid_top).max(60.0)), start: cal::grid_start(v.y, v.m, sunday_first()), footer }
    }

    fn day_lay(&self, z: i64, r0: Rect) -> DayLay {
        let back = Rect::new(r0.x + PAD - 6.0, r0.y + PAD - 6.0, 28.0, 28.0);
        let title = Rect::new(back.right() + 2.0, back.y, r0.right() - back.right() - PAD, 28.0);
        let row_h = 26.0;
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

    fn paint_calendar(&self, dc: &Dc, id: u32, w: &Widget, r0: Rect, fg: Color, light: bool) -> r::R<()> {
        let v = self.cal_view(id, w);
        let shaped = w.style == "shaped";
        let (paper, ink) = self.paper();
        let (fg, light) = if shaped { (ink, self.light) } else { (fg, light) };
        if shaped {
            r::fill_round(dc, rf(r0), radius(), paper)?;
        }
        if let Some(z) = v.day {
            return self.paint_day(dc, id, z, r0, fg, light);
        }
        if w.style == "bold" {
            return self.paint_cal_bold(dc, r0, fg, light);
        }
        let lay = self.month_lay(w, r0, v);
        let (ar, ag, ab) = accent();
        let dim = with_a(fg, 0.6);
        let red = self.red(light);
        if let Some(band) = lay.band {
            // A calendar page: a colored band with the month, rings at the top.
            let c = self.box_by_id(id).and_then(|b| b.style.color).map(|c| rgba(c.r, c.g, c.b, 1.0)).unwrap_or(rgba(214, 64, 52, 1.0));
            r::push_clip(dc, rf(band));
            r::fill_round(dc, rf(Rect::new(r0.x, r0.y, r0.w, band.h + radius() * 2.0)), radius(), c)?;
            r::pop_clip(dc);
            for i in 0..2 {
                let x = r0.x + r0.w * (0.3 + 0.4 * i as f32);
                r::fill_round(dc, rf(Rect::new(x - 3.0, r0.y + 4.0, 6.0, 12.0)), 3.0, rgba(0, 0, 0, 0.35))?;
            }
        }
        let head_c = if lay.band.is_some() { rgba(255, 255, 255, 1.0) } else { fg };
        let title = self.fmt_day(cal::days(v.y, v.m, 1), "MMMM yyyy");
        self.wtext_mid(dc, &title, if lay.band.is_some() { 17.0 } else { 15.0 }, 600, lay.title.x, lay.title.y + lay.title.h / 2.0, lay.title.w, 0, head_c)?;
        for (b, s) in [(lay.prev, "‹"), (lay.next, "›")] {
            self.wtext_mid(dc, s, 20.0, 400, b.x + b.w / 2.0, b.y + b.h / 2.0 - 1.0, b.w, 1, with_a(head_c, 0.8))?;
        }
        let cw = lay.grid.w / 7.0;
        let ch = lay.grid.h / 6.0;
        let sun = sunday_first();
        for c in 0..7 {
            let wd = if sun { (c + 6) % 7 } else { c };
            self.wtext(dc, self.weekday_short(wd), 11.0, 600, lay.grid.x + cw * (c as f32 + 0.5), lay.wd_y, cw, 1, dim)?;
        }
        let t = today();
        let marks = self.marks(lay.start, lay.start + 41);
        let size = (ch * 0.42).clamp(10.0, 15.0);
        for i in 0..42i64 {
            let z = lay.start + i;
            let (_, m, d) = cal::date(z);
            let cell = Rect::new(lay.grid.x + cw * (i % 7) as f32, lay.grid.y + ch * (i / 7) as f32, cw, ch);
            let (mx, my) = (cell.x + cw / 2.0, cell.y + ch / 2.0);
            let ms = marks.get(&z);
            let off = ms.map(|v| v.iter().any(|m| m.off)).unwrap_or(false) || cal::weekday(cal::date(z).0, m, d) == 6;
            let inside = m == v.m;
            let mut c = if off { red } else { fg };
            if !inside {
                c = with_a(c, 0.32);
            }
            if z == t {
                let rr = (ch.min(cw) * 0.42).max(9.0);
                r::fill_ellipse(dc, mx, my, rr, rr, rgba(ar, ag, ab, 1.0))?;
                c = rgba(255, 255, 255, 1.0);
            }
            self.wtext_mid(dc, &d.to_string(), size, if z == t { 700 } else { 400 }, mx, my, cw, 1, c)?;
            // A dot: an event (accent), or a day people keep.
            if let Some(ms) = ms {
                let ev = ms.iter().any(|m| m.ev.is_some());
                if ev || ms.iter().any(|m| !m.off) {
                    let dc_ = if z == t { rgba(255, 255, 255, 0.9) } else if ev { rgba(ar, ag, ab, if inside { 1.0 } else { 0.4 }) } else { with_a(fg, if inside { 0.45 } else { 0.2 }) };
                    r::fill_ellipse(dc, mx, my + size * 0.75, 1.8, 1.8, dc_)?;
                }
            }
        }
        if let Some(f) = lay.footer {
            if let Some((z, mk)) = self.next_marks(t, 1).into_iter().next() {
                let when = if z == t { tr(self.lang, "Dziś", "Today").to_string() } else { self.fmt_day(z, "ddd d MMM") };
                let s = format!("{when} · {}{}", if mk.time.is_empty() { String::new() } else { format!("{} ", mk.time) }, mk.text);
                r::fill_ellipse(dc, f.x + 4.0, f.y + f.h / 2.0, 3.0, 3.0, if mk.off { red } else { rgba(ar, ag, ab, 1.0) })?;
                self.wtext_mid(dc, &s, 12.0, 400, f.x + 14.0, f.y + f.h / 2.0, f.w - 14.0, 0, dim)?;
            }
        }
        Ok(())
    }

    /// The next `n` holidays and events from day `from` (two months ahead at most).
    fn next_marks(&self, from: i64, n: usize) -> Vec<(i64, Mark)> {
        let m = self.marks(from, from + 62);
        let mut days: Vec<_> = m.into_iter().collect();
        days.sort_by_key(|(z, _)| *z);
        days.into_iter().flat_map(|(z, v)| v.into_iter().map(move |mk| (z, mk))).take(n).collect()
    }

    fn paint_cal_bold(&self, dc: &Dc, r0: Rect, fg: Color, light: bool) -> r::R<()> {
        let t = today();
        let (ar, ag, ab) = accent();
        let dim = with_a(fg, 0.6);
        let left_w = if r0.w > 260.0 { r0.w * 0.48 } else { r0.w };
        let (_, _, d) = cal::date(t);
        self.wtext(dc, &self.fmt_day(t, "dddd").to_uppercase(), 12.0, 700, r0.x + PAD, r0.y + PAD - 2.0, left_w - PAD, 0, rgba(ar, ag, ab, 1.0))?;
        let size = (r0.h * 0.5).min(left_w * 0.62);
        self.wtext_mid(dc, &d.to_string(), size, 700, r0.x + PAD - size * 0.04, r0.y + r0.h * 0.5, left_w, 0, fg)?;
        self.wtext(dc, &self.fmt_day(t, "MMMM yyyy"), 13.0, 400, r0.x + PAD, r0.bottom() - PAD - 18.0, left_w - PAD, 0, dim)?;
        if left_w < r0.w {
            let x = r0.x + left_w + 6.0;
            let wdt = r0.right() - PAD - x;
            r::fill_rect(dc, rf(Rect::new(x - 8.0, r0.y + PAD, 1.0, r0.h - 2.0 * PAD)), with_a(fg, 0.12))?;
            let mut y = r0.y + PAD;
            let list = self.next_marks(t, ((r0.h - 2.0 * PAD) / 38.0).floor().max(1.0) as usize);
            if list.is_empty() {
                self.wtext(dc, tr(self.lang, "Nic w planach", "Nothing coming up"), 13.0, 400, x, y, wdt, 0, dim)?;
            }
            for (z, mk) in list {
                let when = if z == t { tr(self.lang, "Dziś", "Today").to_string() } else { self.fmt_day(z, "ddd d MMM") };
                self.wtext(dc, &when.to_uppercase(), 10.5, 700, x, y, wdt, 0, if mk.off { self.red(light) } else { dim })?;
                self.wtext(dc, &format!("{}{}", if mk.time.is_empty() { String::new() } else { format!("{} ", mk.time) }, mk.text), 13.0, 500, x, y + 14.0, wdt, 0, fg)?;
                y += 38.0;
            }
        }
        Ok(())
    }

    fn paint_day(&self, dc: &Dc, id: u32, z: i64, r0: Rect, fg: Color, light: bool) -> r::R<()> {
        let lay = self.day_lay(z, r0);
        let dim = with_a(fg, 0.6);
        let (ar, ag, ab) = accent();
        self.wtext_mid(dc, "‹", 20.0, 400, lay.back.x + lay.back.w / 2.0, lay.back.y + lay.back.h / 2.0 - 1.0, lay.back.w, 1, with_a(fg, 0.8))?;
        let title = if z == today() { format!("{} · {}", tr(self.lang, "Dziś", "Today"), self.long_day(z)) } else { self.long_day(z) };
        self.wtext_mid(dc, &title, 14.0, 600, lay.title.x, lay.title.y + lay.title.h / 2.0, lay.title.w, 0, fg)?;
        if lay.rows.is_empty() {
            self.wtext_mid(dc, tr(self.lang, "Nic tego dnia", "Nothing on this day"), 13.0, 400, lay.add.x, lay.add.y - 13.0, lay.add.w, 0, dim)?;
        }
        for (rr, mk) in &lay.rows {
            let c = if mk.off { self.red(light) } else if mk.ev.is_some() { rgba(ar, ag, ab, 1.0) } else { dim };
            r::fill_round(dc, rf(Rect::new(rr.x, rr.y + 5.0, 3.0, rr.h - 10.0)), 1.5, c)?;
            let mut x = rr.x + 10.0;
            if !mk.time.is_empty() {
                x += self.wtext_mid(dc, &mk.time, 12.0, 600, x, rr.y + rr.h / 2.0, 60.0, 0, dim)? + 8.0;
            }
            self.wtext_mid(dc, &mk.text, 13.0, if mk.ev.is_some() { 500 } else { 400 }, x, rr.y + rr.h / 2.0, rr.right() - x, 0, fg)?;
        }
        let editing = self.box_edit.as_ref().map(|e| e.id == id && matches!(e.purpose, EditFor::Event(_))).unwrap_or(false);
        if !editing {
            self.wtext_mid(dc, &format!("+  {}", tr(self.lang, "Dodaj wydarzenie", "Add event")), 13.0, 500, lay.add.x, lay.add.y + lay.add.h / 2.0, lay.add.w, 0, rgba(ar, ag, ab, 1.0))?;
        }
        Ok(())
    }

    // ------------------------------------------------------------------ the weather

    fn weather_unit_f(w: &Widget) -> bool {
        match w.opt("unit") {
            "f" => true,
            "c" => false,
            _ => locale_us_units(),
        }
    }

    fn weather_key(w: &Widget) -> String {
        format!("{}|{}|{}", w.opt("lat"), w.opt("lon"), App::weather_unit_f(w))
    }

    /// A weather picture, `s` across, centred on cx, cy.
    #[allow(clippy::too_many_arguments)]
    fn paint_sky_icon(&self, dc: &Dc, k: Sky, day: bool, cx: f32, cy: f32, s: f32, light: bool, white: bool) -> r::R<()> {
        let sun_c = rgba(255, 185, 0, 1.0);
        let cloud = if white || !light { rgba(240, 243, 248, 1.0) } else { rgba(118, 128, 142, 1.0) };
        let rain = if white || !light { rgba(150, 200, 255, 1.0) } else { rgba(0, 103, 192, 1.0) };
        let sun = |x: f32, y: f32, rr: f32| -> r::R<()> {
            if day {
                for i in 0..8 {
                    let a = i as f32 / 8.0 * std::f32::consts::TAU;
                    let (sn, c) = a.sin_cos();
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
                        Sky::Snow => r::fill_ellipse(dc, x, base + s * 0.08 + (i % 2) as f32 * s * 0.07, s * 0.045, s * 0.045, if white || !light { rgba(255, 255, 255, 1.0) } else { rgba(140, 170, 200, 1.0) })?,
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

    fn deg(t: f32) -> String {
        format!("{}°", t.round() as i32).replace('-', "\u{2212}")
    }

    fn paint_weather(&self, dc: &Dc, id: u32, w: &Widget, r0: Rect, fg: Color, light: bool) -> r::R<()> {
        let l = self.lang;
        let place = w.opt("place");
        let data = self.wid.weather.get(&id).filter(|f| f.key == App::weather_key(w)).and_then(|f| f.data.as_ref());
        let failed = self.wid.weather.get(&id).map(|f| f.failed).unwrap_or(false);
        let editing = self.box_edit.as_ref().map(|e| e.id == id).unwrap_or(false);
        let Some(d) = data else {
            let msg = if place.is_empty() && failed {
                tr(l, "Kliknij, aby wybrać miejsce", "Click to choose a place")
            } else if failed {
                tr(l, "Brak połączenia z pogodą", "Can't reach the weather")
            } else {
                tr(l, "Ładowanie pogody…", "Loading the weather…")
            };
            if !editing {
                self.wtext_mid(dc, msg, 13.0, 400, r0.x + r0.w / 2.0, r0.y + r0.h / 2.0, r0.w - 2.0 * PAD, 1, with_a(fg, 0.65))?;
            }
            return Ok(());
        };
        let k = sky(d.code);
        let words = weather_words(d.code, l);
        let shaped = w.style == "shaped";
        let (fg, light) = if shaped { (rgba(255, 255, 255, 1.0), false) } else { (fg, light) };
        let dim = with_a(fg, 0.7);
        if shaped {
            let (a, b) = App::sky_colors(k, d.day);
            r::fill_round_gradient(dc, rf(r0), radius(), a, b)?;
        }
        if editing {
            return Ok(());
        }
        let place_shown = if place.is_empty() { "—" } else { place };
        let has_days = r0.h >= 190.0 && !d.days.is_empty();
        let main_h = if has_days { r0.h - 64.0 } else { r0.h };
        match w.style.as_str() {
            "bold" => {
                let size = (main_h * 0.62).min(r0.w * 0.42);
                self.wtext_mid(dc, &App::deg(d.temp), size, 700, r0.x + PAD - size * 0.04, r0.y + main_h * 0.5, r0.w, 0, fg)?;
                self.paint_sky_icon(dc, k, d.day, r0.right() - PAD - main_h * 0.22, r0.y + PAD + main_h * 0.2, main_h * 0.36, light, false)?;
                self.wtext(dc, &place_shown.to_uppercase(), 11.0, 700, r0.x + PAD, r0.y + PAD - 4.0, r0.w * 0.6, 0, dim)?;
                self.wtext(dc, words, 13.0, 500, r0.right() - PAD, r0.y + main_h - 24.0, r0.w * 0.5, 2, dim)?;
            }
            _ => {
                self.wtext(dc, place_shown, 13.0, 600, r0.x + PAD, r0.y + PAD - 4.0, r0.w - 2.0 * PAD, 0, fg)?;
                let size = (main_h * 0.36).clamp(20.0, 56.0);
                let ty = r0.y + PAD + 16.0 + size * 0.62;
                let tw = self.wtext_mid(dc, &App::deg(d.temp), size, 300, r0.x + PAD - 2.0, ty, r0.w, 0, fg)?;
                let isz = (size * 1.1).min(main_h * 0.5);
                self.paint_sky_icon(dc, k, d.day, r0.x + PAD + tw + 10.0 + isz / 2.0, ty, isz, light, shaped)?;
                self.wtext(dc, words, 13.0, 400, r0.x + PAD, ty + size * 0.5 + 2.0, r0.w - 2.0 * PAD, 0, dim)?;
                if let Some(today_) = d.days.first() {
                    self.wtext(dc, &format!("↑{}  ↓{}", App::deg(today_.2), App::deg(today_.3)), 12.0, 400, r0.right() - PAD, r0.y + PAD - 3.0, 120.0, 2, dim)?;
                }
            }
        }
        if has_days {
            let n = d.days.len().min(((r0.w - 2.0 * PAD) / 48.0) as usize).max(1);
            let cw = (r0.w - 2.0 * PAD) / n as f32;
            let y = r0.bottom() - 60.0;
            r::fill_rect(dc, rf(Rect::new(r0.x + PAD, y - 4.0, r0.w - 2.0 * PAD, 1.0)), with_a(fg, 0.12))?;
            for (i, (z, code, hi, lo)) in d.days.iter().take(n).enumerate() {
                let cx = r0.x + PAD + cw * (i as f32 + 0.5);
                let name = if i == 0 { tr(l, "Dziś", "Today").to_string() } else { self.fmt_day(*z, "ddd").trim_end_matches('.').to_string() };
                self.wtext(dc, &name, 11.0, 600, cx, y, cw, 1, dim)?;
                self.paint_sky_icon(dc, sky(*code), true, cx, y + 26.0, 22.0, light, shaped)?;
                self.wtext(dc, &format!("{} {}", App::deg(*hi), App::deg(*lo)), 11.0, 400, cx, y + 38.0, cw, 1, fg)?;
            }
        }
        Ok(())
    }

    // ------------------------------------------------------------------ photos

    fn photos_folder(w: &Widget) -> String {
        match w.opt("folder") {
            "" => deskboxes_shell::items::known_folders().into_iter().find(|(n, _)| *n == "pictures").map(|(_, p)| p.display().to_string()).unwrap_or_default(),
            f => f.to_string(),
        }
    }

    fn photos_every(w: &Widget) -> Duration {
        Duration::from_secs(w.opt("every").parse::<u64>().unwrap_or(30).clamp(5, 24 * 3600))
    }

    fn paint_photos(&self, dc: &Dc, id: u32, w: &Widget, r0: Rect, fg: Color, _light: bool) -> r::R<()> {
        let p = self.wid.photos.get(&id);
        let fit = w.opt("fit") == "1";
        let (paper, ink) = self.paper();
        let (area, cap) = match w.style.as_str() {
            "shaped" => {
                // A print: a white border, wider at the bottom, a caption on it.
                let card = r0.inflate(-6.0);
                for i in 1..=4 {
                    r::fill_round(dc, rf(card.offset(0.0, i as f32 * 0.8).inflate(i as f32 * 0.6)), 4.0, rgba(0, 0, 0, 0.05))?;
                }
                r::fill_round(dc, rf(card), 3.0, if self.light { rgba(255, 255, 255, 1.0) } else { paper })?;
                (Rect::new(card.x + 9.0, card.y + 9.0, card.w - 18.0, card.h - 40.0), Some(Rect::new(card.x + 12.0, card.bottom() - 30.0, card.w - 24.0, 28.0)))
            }
            _ => (r0, None),
        };
        let rad = if cap.is_some() { 1.0 } else { radius() };
        let Some(p) = p.filter(|p| p.cur.is_some()) else {
            let msg = match p {
                Some(p) if p.files.is_empty() && !self.wid.busy.contains(&(id, 2)) => tr(self.lang, "Brak zdjęć w tym folderze", "No photos in this folder"),
                _ => tr(self.lang, "Ładowanie zdjęć…", "Loading photos…"),
            };
            self.wtext_mid(dc, msg, 13.0, 400, r0.x + r0.w / 2.0, r0.y + r0.h / 2.0, r0.w - 2.0 * PAD, 1, if cap.is_some() { ink } else { with_a(fg, 0.65) })?;
            return Ok(());
        };
        let t = p.prev.as_ref().map(|(_, t0)| crate::app::ease_out(t0.elapsed().as_secs_f32() / FADE_S)).unwrap_or(1.0);
        if let (Some((b, _)), true) = (&p.prev, t < 1.0) {
            r::draw_bitmap_cover(dc, b, rf(area), rad, 1.0, fit)?;
        }
        let (bmp, path) = p.cur.as_ref().unwrap();
        r::draw_bitmap_cover(dc, bmp, rf(area), rad, t, fit)?;
        let name = std::path::Path::new(path).file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
        if let Some(c) = cap {
            self.wtext_mid(dc, &name, 12.0, 500, c.x, c.y + c.h / 2.0, c.w, 0, with_a(ink, if self.light { 0.75 } else { 0.85 }))?;
        } else if w.style == "bold" {
            let band = Rect::new(r0.x, r0.bottom() - 56.0, r0.w, 56.0);
            r::push_clip(dc, rf(band));
            r::fill_round_gradient(dc, rf(Rect::new(r0.x, band.y, r0.w, band.h + radius())), radius(), rgba(0, 0, 0, 0.0), rgba(0, 0, 0, 0.6))?;
            r::pop_clip(dc);
            self.wtext(dc, &name, 15.0, 700, r0.x + PAD, r0.bottom() - PAD - 18.0, r0.w - 2.0 * PAD, 0, rgba(255, 255, 255, 1.0))?;
        }
        Ok(())
    }

    // ------------------------------------------------------------------ stocks

    fn tickers(w: &Widget) -> Vec<String> {
        w.opt("tickers").split([',', ' ', ';']).map(|s| s.trim().to_uppercase()).filter(|s| !s.is_empty()).take(8).collect()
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

    fn spark(&self, dc: &Dc, s: &[f64], r0: Rect, c: Color, width: f32) -> r::R<()> {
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

    fn paint_stocks(&self, dc: &Dc, id: u32, w: &Widget, r0: Rect, fg: Color, light: bool) -> r::R<()> {
        let l = self.lang;
        let f = self.wid.stocks.get(&id).filter(|f| f.key == w.opt("tickers"));
        let editing = self.box_edit.as_ref().map(|e| e.id == id).unwrap_or(false);
        if editing {
            return Ok(());
        }
        let Some(qs) = f.and_then(|f| f.data.as_ref()) else {
            let msg = if f.map(|f| f.failed).unwrap_or(false) { tr(l, "Brak połączenia z notowaniami", "Can't reach the prices") } else { tr(l, "Ładowanie notowań…", "Loading prices…") };
            self.wtext_mid(dc, msg, 13.0, 400, r0.x + r0.w / 2.0, r0.y + r0.h / 2.0, r0.w - 2.0 * PAD, 1, with_a(fg, 0.65))?;
            return Ok(());
        };
        let up = if light { rgba(16, 124, 16, 1.0) } else { rgba(108, 203, 95, 1.0) };
        let down = if light { rgba(196, 43, 28, 1.0) } else { rgba(255, 153, 164, 1.0) };
        let dim = with_a(fg, 0.6);
        let chg = |q: &Quote| if q.prev != 0.0 { (q.price - q.prev) / q.prev * 100.0 } else { 0.0 };
        let mut rows: &[Quote] = qs;
        let mut y = r0.y + PAD - 4.0;
        if w.style != "clean" {
            if let Some(q) = qs.first() {
                // The first one large: its price (and, shaped, its day as a chart).
                let c = chg(q);
                let col = if c >= 0.0 { up } else { down };
                self.wtext(dc, &q.sym, 12.0, 700, r0.x + PAD, y, r0.w * 0.5, 0, dim)?;
                self.wtext(dc, &format!("{}{:.2}%", if c >= 0.0 { "+" } else { "\u{2212}" }, c.abs()), 12.0, 700, r0.right() - PAD, y, r0.w * 0.5, 2, col)?;
                let big = if w.style == "bold" { (r0.h * 0.3).min(r0.w * 0.16) } else { (r0.h * 0.16).clamp(18.0, 30.0) };
                self.wtext(dc, &App::money(q.price), big, 700, r0.x + PAD - 1.0, y + 14.0, r0.w - 2.0 * PAD, 0, fg)?;
                y += 14.0 + big * 1.25 + 4.0;
                if w.style == "shaped" {
                    let ch = (r0.h * 0.28).clamp(30.0, 90.0);
                    self.spark(dc, &q.series, Rect::new(r0.x + PAD, y, r0.w - 2.0 * PAD, ch), col, 2.0)?;
                    y += ch + 10.0;
                }
                rows = &qs[1..];
                r::fill_rect(dc, rf(Rect::new(r0.x + PAD, y - 4.0, r0.w - 2.0 * PAD, 1.0)), with_a(fg, 0.12))?;
            }
        }
        let row_h = if w.style == "clean" { 34.0 } else { 26.0 };
        for q in rows {
            if y + row_h > r0.bottom() - PAD + 6.0 {
                break;
            }
            let c = chg(q);
            let col = if c >= 0.0 { up } else { down };
            let cy = y + row_h / 2.0;
            let pct = format!("{}{:.2}%", if c >= 0.0 { "+" } else { "\u{2212}" }, c.abs());
            let pw = self.wmeasure(&pct, 12.0, 600) + 12.0;
            let pill = Rect::new(r0.right() - PAD - pw, cy - 10.0, pw, 20.0);
            r::fill_round(dc, rf(pill), 4.0, with_a(col, 0.16))?;
            self.wtext_mid(dc, &pct, 12.0, 600, pill.x + pw / 2.0, cy, pw, 1, col)?;
            let price_r = pill.x - 8.0;
            let prw = self.wtext_mid(dc, &App::money(q.price), 13.0, 500, price_r, cy, 110.0, 2, fg)?;
            let left_w = (price_r - prw - 8.0 - r0.x - PAD).max(20.0);
            if w.style == "clean" {
                self.wtext(dc, &q.sym, 13.0, 600, r0.x + PAD, y + 1.0, left_w, 0, fg)?;
                self.wtext(dc, &q.name, 11.0, 400, r0.x + PAD, y + 18.0, left_w, 0, dim)?;
                let sw = (left_w * 0.4).min(70.0);
                if sw > 30.0 && r0.w > 300.0 {
                    self.spark(dc, &q.series, Rect::new(price_r - prw - 12.0 - sw, cy - 8.0, sw, 16.0), col, 1.3)?;
                }
            } else {
                self.wtext_mid(dc, &q.sym, 13.0, 600, r0.x + PAD, cy, left_w, 0, fg)?;
            }
            y += row_h;
        }
        Ok(())
    }

    // ------------------------------------------------------------------ the text field

    /// Where a widget's text field is.
    pub fn widget_field(&self, b: &BoxModel, purpose: EditFor) -> Option<Rect> {
        let r0 = self.shown_rect(b);
        match purpose {
            EditFor::Event(z) => Some(self.day_lay(z, r0).add.inflate(-1.0)),
            EditFor::Place | EditFor::Tickers => Some(Rect::new(r0.x + 10.0, r0.y + 10.0, r0.w - 20.0, 30.0)),
            EditFor::Title => None,
        }
    }

    pub fn widget_field_font(&self) -> Option<IDWriteTextFormat> {
        self.wtf(13.0, 400)
    }

    fn place_rows(&self, rect: Rect) -> Vec<(Rect, usize)> {
        (0..self.wid.places.len().min(5)).map(|i| (Rect::new(rect.x + 10.0, rect.y + 46.0 + i as f32 * 30.0, rect.w - 20.0, 28.0), i)).filter(|(rr, _)| rr.bottom() <= rect.bottom() - 2.0).collect()
    }

    /// The hint in an empty field, and the places found under it.
    fn paint_field_extras(&self, dc: &Dc, rect: Rect, light: bool) -> r::R<()> {
        let Some(be) = self.box_edit.as_ref() else { return Ok(()) };
        let Some(b) = self.box_by_id(be.id) else { return Ok(()) };
        let Some(field) = self.widget_field(b, be.purpose) else { return Ok(()) };
        let hint_c = if light { rgba(0, 0, 0, 0.4) } else { rgba(255, 255, 255, 0.45) };
        if be.ed.string().is_empty() {
            let hint = match be.purpose {
                EditFor::Event(_) => tr(self.lang, "np. 18:30 Kolacja", "e.g. 18:30 Dinner"),
                EditFor::Place => tr(self.lang, "Wpisz miasto…", "Type a city…"),
                _ => tr(self.lang, "Symbole, np. AAPL, MSFT, CDR.WA", "Symbols, e.g. AAPL, MSFT, CDR.WA"),
            };
            self.wtext_mid(dc, hint, 13.0, 400, field.x + 8.0, field.y + field.h / 2.0 - 1.0, field.w - 16.0, 0, hint_c)?;
        }
        if be.purpose == EditFor::Place {
            let (bg, fg) = if light { (rgba(255, 255, 255, 0.97), rgba(0, 0, 0, 0.9)) } else { (rgba(36, 36, 36, 0.97), rgba(255, 255, 255, 1.0)) };
            let rows = self.place_rows(rect);
            if let (Some(f), Some(l)) = (rows.first(), rows.last()) {
                r::fill_round(dc, rf(Rect::new(f.0.x - 4.0, f.0.y - 4.0, f.0.w + 8.0, l.0.bottom() - f.0.y + 8.0)), 6.0, bg)?;
            }
            let (ar, ag, ab) = accent();
            for (rr, i) in rows {
                let p = &self.wid.places[i];
                if i == self.wid.place_sel {
                    r::fill_round(dc, rf(rr), 4.0, rgba(ar, ag, ab, 0.22))?;
                }
                let nw = self.wtext_mid(dc, &p.name, 13.0, 600, rr.x + 8.0, rr.y + rr.h / 2.0, rr.w - 16.0, 0, fg)?;
                self.wtext_mid(dc, &p.area, 11.0, 400, rr.x + 16.0 + nw, rr.y + rr.h / 2.0, (rr.w - nw - 24.0).max(10.0), 0, with_a(fg, 0.6))?;
            }
        }
        Ok(())
    }

    /// A key in a widget's field before the usual editing: Up/Down pick a place. True: taken.
    pub fn widget_edit_key(&mut self, vk: u16) -> bool {
        let purpose = self.box_edit.as_ref().map(|e| e.purpose);
        if purpose != Some(EditFor::Place) || self.wid.places.is_empty() {
            return false;
        }
        let n = self.wid.places.len().min(5);
        match vk {
            0x26 => self.wid.place_sel = (self.wid.place_sel + n - 1) % n,
            0x28 => self.wid.place_sel = (self.wid.place_sel + 1) % n,
            _ => return false,
        }
        self.invalidate();
        true
    }

    /// The field's text changed: a city typed is looked up a moment later.
    pub fn widget_edit_changed(&mut self) {
        if self.box_edit.as_ref().map(|e| e.purpose) == Some(EditFor::Place) {
            unsafe {
                let _ = windows::Win32::UI::WindowsAndMessaging::SetTimer(Some(self.msg_hwnd), T_WIDGET_GEO, 300, None);
            }
        }
    }

    pub fn widget_geo_due(&mut self) {
        let Some(be) = self.box_edit.as_ref().filter(|e| e.purpose == EditFor::Place) else { return };
        let q = be.ed.string().trim().to_string();
        if q.chars().count() < 2 || q == self.wid.places_q {
            return;
        }
        self.search_places(be.id, q);
    }

    fn search_places(&mut self, id: u32, q: String) {
        self.wid.places_q = q.clone();
        let l = self.lang;
        std::thread::spawn(move || {
            let list = geocode(&q, l).unwrap_or_else(|e| {
                log::warn!("place search: {e}");
                vec![]
            });
            events::post(Ev::Widget(WidgetEv::Places { id, query: q, list }));
        });
    }

    /// A click on the places found under the field. True: taken.
    pub fn widget_edit_click(&mut self, p: Pt) -> bool {
        let Some(be) = self.box_edit.as_ref().filter(|e| e.purpose == EditFor::Place) else { return false };
        let id = be.id;
        let Some(rect) = self.box_by_id(id).map(|b| self.shown_rect(b)) else { return false };
        if let Some((_, i)) = self.place_rows(rect).into_iter().find(|(rr, _)| rr.contains(p)) {
            let place = self.wid.places[i].clone();
            self.box_edit = None;
            self.set_place(id, &place);
            self.invalidate();
            return true;
        }
        false
    }

    fn set_place(&mut self, id: u32, p: &Place) {
        log::info!("weather place: {}", p.name);
        let id_ = id;
        let (name, lat, lon) = (p.name.clone(), format!("{:.4}", p.lat), format!("{:.4}", p.lon));
        self.change_layout(|l, _| {
            if let Some(w) = l.boxes.iter_mut().find(|b| b.id == id_).and_then(|b| b.widget.as_mut()) {
                w.opts.insert("place".into(), name);
                w.opts.insert("lat".into(), lat);
                w.opts.insert("lon".into(), lon);
            }
        });
        self.wid.places.clear();
        self.wid.places_q.clear();
        self.widgets_tick();
    }

    /// The field closed: what was typed goes where it was for.
    pub fn widget_edit_done(&mut self, id: u32, purpose: EditFor, text: String, commit: bool) {
        let text = text.trim().to_string();
        match purpose {
            EditFor::Event(z) if commit && !text.is_empty() => {
                let (time, title) = cal::parse_event(&text);
                let (y, m, d) = cal::date(z);
                self.settings.calendar.events.push(CalEvent { date: cal::fmt_date(y, m, d), time, title, yearly: false });
                self.save_settings_soon();
            }
            EditFor::Place if commit => {
                if let Some(p) = self.wid.places.get(self.wid.place_sel).cloned().filter(|_| self.wid.places_q == text) {
                    self.set_place(id, &p);
                } else if !text.is_empty() {
                    // Not looked up yet: the first place found is taken.
                    self.wid.place_pick = Some((id, text.clone()));
                    self.search_places(id, text);
                }
            }
            EditFor::Tickers if commit => {
                let v: Vec<String> = text.split([',', ' ', ';']).map(|s| s.trim().to_uppercase()).filter(|s| !s.is_empty()).collect();
                if !v.is_empty() {
                    self.set_opt(id, "tickers", &v.join(","));
                }
            }
            _ => {}
        }
        if purpose != EditFor::Place || !commit {
            self.wid.places.clear();
            self.wid.places_q.clear();
        }
        self.invalidate();
    }

    fn begin_widget_edit(&mut self, id: u32, purpose: EditFor, text: &str) {
        self.end_rename(true);
        self.wid.places.clear();
        self.wid.places_q.clear();
        self.wid.place_sel = 0;
        self.box_edit = Some(crate::app::BoxEdit {
            id,
            tab: 0,
            since: Instant::now(),
            ed: crate::textedit::TextEdit::new(text),
            caret_on: true,
            selecting: false,
            hi: None,
            purpose,
        });
        if let Some(be) = self.box_edit.as_mut() {
            be.ed.select_all();
        }
        self.focus_for_edit();
    }

    // ------------------------------------------------------------------ input

    /// A click (let go without moving) on a widget.
    pub fn widget_click(&mut self, id: u32, p: Pt) {
        let Some(w) = self.widget_of(id).cloned() else { return };
        let Some(r0) = self.box_by_id(id).map(|b| self.shown_rect(b)) else { return };
        match w.kind.as_str() {
            "calendar" => {
                let mut v = self.cal_view(id, &w);
                if let Some(z) = v.day {
                    let lay = self.day_lay(z, r0);
                    if lay.back.contains(p) {
                        let (y, m, _) = cal::date(z);
                        v = CalView { y, m, day: None };
                    } else if lay.add.contains(p) {
                        self.begin_widget_edit(id, EditFor::Event(z), "");
                        return;
                    }
                } else if w.style == "bold" {
                    v.day = Some(today());
                } else {
                    let lay = self.month_lay(&w, r0, v);
                    if lay.prev.contains(p) || lay.next.contains(p) {
                        (v.y, v.m) = cal::add_months(v.y, v.m, if lay.prev.contains(p) { -1 } else { 1 });
                    } else if lay.title.contains(p) {
                        let t = now();
                        (v.y, v.m) = (t.wYear as i32, t.wMonth as u32);
                    } else if lay.grid.contains(p) {
                        let col = ((p.x - lay.grid.x) / (lay.grid.w / 7.0)).floor().clamp(0.0, 6.0) as i64;
                        let row = ((p.y - lay.grid.y) / (lay.grid.h / 6.0)).floor().clamp(0.0, 5.0) as i64;
                        v.day = Some(lay.start + row * 7 + col);
                    } else if lay.footer.map(|f| f.contains(p)).unwrap_or(false) {
                        v.day = self.next_marks(today(), 1).first().map(|(z, _)| *z);
                    }
                }
                self.wid.cal.insert(id, v);
            }
            "weather" => {
                let place = w.opt("place").to_string();
                let on_name = Rect::new(r0.x, r0.y, r0.w * 0.7, PAD + 22.0).contains(p);
                let none = self.wid.weather.get(&id).map(|f| f.data.is_none()).unwrap_or(true);
                if on_name || (place.is_empty() && none) {
                    self.begin_widget_edit(id, EditFor::Place, &place);
                    return;
                }
            }
            _ => {}
        }
        self.invalidate();
    }

    /// A double-click on a widget: a photo opens in its app. True: taken.
    pub fn widget_dblclick(&mut self, id: u32) -> bool {
        let Some(path) = self.wid.photos.get(&id).and_then(|p| p.cur.as_ref()).map(|(_, p)| p.clone()) else { return false };
        deskboxes_shell::open_default(vec![path], self.hwnd.0 as isize);
        true
    }

    /// The wheel over a calendar: the months. True: taken.
    pub fn widget_wheel(&mut self, p: Pt, delta: i16) -> bool {
        let Hit::Header { id, .. } = self.hit_test(p) else { return false };
        let Some(w) = self.widget_of(id).cloned() else { return false };
        if w.kind == "calendar" {
            let mut v = self.cal_view(id, &w);
            if v.day.is_none() && w.style != "bold" {
                (v.y, v.m) = cal::add_months(v.y, v.m, if delta > 0 { -1 } else { 1 });
                self.wid.cal.insert(id, v);
                self.invalidate();
            }
        }
        true
    }

    // ------------------------------------------------------------------ the menu

    /// A widget's right-click menu (our own entries only).
    pub fn widget_menu(&self, id: u32, p: Pt) -> Option<Vec<Value>> {
        let b = self.box_by_id(id)?;
        let w = b.widget.as_ref()?;
        let l = self.lang;
        let mut v = vec![];
        let check = |id: &str, text: &str, on: bool| json!({ "id": id, "text": text, "checkable": true, "checked": on });
        let radio = |id: String, text: &str, on: bool| json!({ "id": id, "text": text, "radio": true, "checked": on });
        match w.kind.as_str() {
            "clock" => {
                v.push(check("dbx.w.seconds", tr(l, "Pokaż sekundy", "Show seconds"), w.opt("seconds") == "1"));
                v.push(check("dbx.w.h24", tr(l, "Zegar 24-godzinny", "24-hour clock"), App::clock_24h(w)));
            }
            "calendar" => {
                let cv = self.cal_view(id, w);
                if let Some(z) = cv.day {
                    let r0 = self.shown_rect(b);
                    if let Some((_, mk)) = self.day_lay(z, r0).rows.into_iter().find(|(rr, _)| rr.contains(p)) {
                        if let Some(i) = mk.ev {
                            let yearly = self.settings.calendar.events.get(i).map(|e| e.yearly).unwrap_or(false);
                            v.push(check(&format!("dbx.w.evyear:{i}"), tr(l, "Co roku", "Every year"), yearly));
                            v.push(json!({ "id": format!("dbx.w.evdel:{i}"), "text": tr(l, "Usuń wydarzenie", "Delete event"), "glyph": "\u{E74D}" }));
                            v.push(json!({ "separator": true }));
                        }
                    }
                }
                v.push(json!({ "id": "dbx.w.addevent", "text": tr(l, "Dodaj wydarzenie…", "Add event…"), "glyph": "\u{E710}" }));
                v.push(json!({ "id": "dbx.w.today", "text": tr(l, "Dziś", "Today"), "glyph": "\u{E8D1}" }));
                v.push(json!({ "id": "dbx.w.viewmenu", "text": tr(l, "Na start pokazuj", "Show at first"), "glyph": "\u{E787}", "children": [
                    radio("dbx.w.view:month".into(), tr(l, "Miesiąc", "Month"), w.opt("view") != "day"),
                    radio("dbx.w.view:day".into(), tr(l, "Dzień", "Day"), w.opt("view") == "day"),
                ] }));
                let cur = self.settings.calendar.holidays.as_str();
                v.push(json!({ "id": "dbx.w.holmenu", "text": tr(l, "Święta", "Holidays"), "glyph": "\u{E7C1}", "children": [
                    radio("dbx.w.hol:".into(), tr(l, "Jak region w Windows", "As Windows' region"), cur.is_empty()),
                    radio("dbx.w.hol:PL".into(), tr(l, "Polska", "Poland"), cur == "PL"),
                    radio("dbx.w.hol:US".into(), tr(l, "Stany Zjednoczone", "United States"), cur == "US"),
                    radio("dbx.w.hol:none".into(), tr(l, "Bez świąt", "None"), cur == "none"),
                ] }));
            }
            "weather" => {
                v.push(json!({ "id": "dbx.w.place", "text": tr(l, "Zmień miejsce…", "Change place…"), "glyph": "\u{E707}" }));
                let f = App::weather_unit_f(w);
                v.push(json!({ "id": "dbx.w.unitmenu", "text": tr(l, "Jednostki", "Units"), "glyph": "\u{E9CA}", "children": [
                    radio("dbx.w.unit:c".into(), "°C", !f),
                    radio("dbx.w.unit:f".into(), "°F", f),
                ] }));
                v.push(json!({ "id": "dbx.w.refresh", "text": tr(l, "Odśwież", "Refresh"), "glyph": "\u{E72C}" }));
            }
            "photos" => {
                v.push(json!({ "id": "dbx.w.next", "text": tr(l, "Następne zdjęcie", "Next photo"), "glyph": "\u{E893}" }));
                if self.wid.photos.get(&id).and_then(|p| p.cur.as_ref()).is_some() {
                    v.push(json!({ "id": "dbx.w.open", "text": tr(l, "Otwórz to zdjęcie", "Open this photo"), "glyph": "\u{E8E5}" }));
                }
                v.push(json!({ "id": "dbx.w.folder", "text": tr(l, "Wybierz folder…", "Choose folder…"), "glyph": "\u{ED25}" }));
                let every = App::photos_every(w).as_secs();
                let opts: [(u64, &str); 5] = [(10, "10 s"), (30, "30 s"), (60, "1 min"), (300, "5 min"), (1800, "30 min")];
                v.push(json!({ "id": "dbx.w.everymenu", "text": tr(l, "Zmieniaj co", "Change every"), "glyph": "\u{E916}", "children": opts.iter().map(|(s, t)| radio(format!("dbx.w.every:{s}"), t, every == *s)).collect::<Vec<_>>() }));
                v.push(check("dbx.w.shuffle", tr(l, "W losowej kolejności", "Shuffle"), w.opt("shuffle") != "0"));
                v.push(check("dbx.w.fit", tr(l, "Pokazuj całe zdjęcie", "Show the whole photo"), w.opt("fit") == "1"));
            }
            _ => {
                v.push(json!({ "id": "dbx.w.tickers", "text": tr(l, "Zmień symbole…", "Change symbols…"), "glyph": "\u{E70F}" }));
                v.push(json!({ "id": "dbx.w.refresh", "text": tr(l, "Odśwież", "Refresh"), "glyph": "\u{E72C}" }));
                v.push(json!({ "id": "dbx.w.source", "text": tr(l, "Dane: Yahoo Finance (z opóźnieniem)", "Data: Yahoo Finance (delayed)"), "enabled": false }));
            }
        }
        v.push(json!({ "separator": true }));
        let style = w.style.as_str();
        v.push(json!({ "id": "dbx.w.stylemenu", "text": tr(l, "Styl", "Style"), "glyph": "\u{E790}", "children": [
            radio("dbx.w.style:clean".into(), tr(l, "Czysty", "Clean"), style != "shaped" && style != "bold"),
            radio("dbx.w.style:shaped".into(), tr(l, "Kształt", "Shaped"), style == "shaped"),
            radio("dbx.w.style:bold".into(), tr(l, "Wyrazisty", "Bold"), style == "bold"),
        ] }));
        let (colors, transp, blurs) = self.style_entries(b);
        v.push(json!({ "id": "dbx.colormenu", "text": deskboxes_i18n::t(l, deskboxes_i18n::S::ColorMenu), "glyph": "\u{E790}", "children": colors }));
        v.push(json!({ "id": "dbx.opacitymenu", "text": deskboxes_i18n::t(l, deskboxes_i18n::S::Transparency), "glyph": "\u{E81E}", "children": transp }));
        v.push(json!({ "id": "dbx.blurmenu", "text": deskboxes_i18n::t(l, deskboxes_i18n::S::Blur), "glyph": "\u{E8B9}", "children": blurs }));
        let lk = b.locks;
        v.push(json!({ "id": "dbx.lockmenu", "text": deskboxes_i18n::t(l, deskboxes_i18n::S::LockMenu), "glyph": "\u{E72E}", "children": [
            { "id": "dbx.lock:position", "text": deskboxes_i18n::t(l, deskboxes_i18n::S::LockPosition), "checkable": true, "checked": lk.position },
            { "id": "dbx.lock:size", "text": deskboxes_i18n::t(l, deskboxes_i18n::S::LockSize), "checkable": true, "checked": lk.size },
        ] }));
        if self.pages_on() && !self.locks(b).position {
            v.push(self.move_to_page_entry("dbx.pagebox:", None));
        }
        v.push(json!({ "separator": true }));
        v.push(json!({ "id": "dbx.removebox", "text": tr(l, "Usuń widżet", "Remove widget"), "glyph": "\u{E74D}" }));
        Some(v)
    }

    /// A widget's menu entry was picked ("dbx.w." taken off).
    pub fn widget_command(&mut self, cmd: &str, box_id: Option<u32>, at: Pt) {
        let (c, arg) = cmd.split_once(':').unwrap_or((cmd, ""));
        if c == "add" {
            return self.add_widget(arg, at);
        }
        if c == "hol" {
            self.settings.calendar.holidays = arg.to_string();
            self.save_settings_soon();
            self.invalidate();
            return;
        }
        if let Some(i) = arg.parse::<usize>().ok().filter(|_| c == "evdel" || c == "evyear") {
            if i < self.settings.calendar.events.len() {
                if c == "evdel" {
                    self.settings.calendar.events.remove(i);
                } else {
                    let e = &mut self.settings.calendar.events[i];
                    e.yearly = !e.yearly;
                }
                self.save_settings_soon();
                self.invalidate();
            }
            return;
        }
        let Some(id) = box_id else { return };
        let Some(w) = self.widget_of(id).cloned() else { return };
        match c {
            "style" => self.change_layout(|l, _| {
                if let Some(w) = l.boxes.iter_mut().find(|b| b.id == id).and_then(|b| b.widget.as_mut()) {
                    w.style = arg.to_string();
                }
            }),
            "seconds" => self.set_opt(id, "seconds", if w.opt("seconds") == "1" { "" } else { "1" }),
            "h24" => self.set_opt(id, "h24", if App::clock_24h(&w) { "0" } else { "1" }),
            "view" => {
                self.set_opt(id, "view", if arg == "day" { "day" } else { "" });
                self.wid.cal.remove(&id);
            }
            "today" => {
                self.wid.cal.remove(&id);
                let t = now();
                self.wid.cal.insert(id, CalView { y: t.wYear as i32, m: t.wMonth as u32, day: None });
            }
            "addevent" => {
                let z = self.cal_view(id, &w).day.unwrap_or_else(today);
                let t = now();
                self.wid.cal.insert(id, CalView { y: t.wYear as i32, m: t.wMonth as u32, day: Some(z) });
                self.begin_widget_edit(id, EditFor::Event(z), "");
            }
            "place" => self.begin_widget_edit(id, EditFor::Place, w.opt("place")),
            "unit" => self.set_opt(id, "unit", arg),
            "refresh" => {
                self.wid.weather.remove(&id);
                self.wid.stocks.remove(&id);
                self.widgets_tick();
            }
            "tickers" => self.begin_widget_edit(id, EditFor::Tickers, &App::tickers(&w).join(", ")),
            "next" => {
                if let Some(p) = self.wid.photos.get_mut(&id) {
                    p.due = Instant::now();
                }
                self.widgets_tick();
            }
            "open" => {
                self.widget_dblclick(id);
            }
            "folder" => self.ask_folder(Some(id), at),
            "every" => self.set_opt(id, "every", arg),
            "shuffle" => {
                self.set_opt(id, "shuffle", if w.opt("shuffle") == "0" { "" } else { "0" });
                self.wid.photos.remove(&id);
                self.widgets_tick();
            }
            "fit" => self.set_opt(id, "fit", if w.opt("fit") == "1" { "" } else { "1" }),
            _ => log::warn!("unknown widget command {cmd}"),
        }
        self.invalidate();
    }

    /// Where the folder picker starts for a photos widget.
    pub fn widget_photos_folder(&self, id: u32) -> Option<String> {
        self.widget_of(id).filter(|w| w.kind == "photos").map(App::photos_folder)
    }

    /// The photos widget's folder was picked.
    pub fn set_widget_folder(&mut self, id: u32, path: &str) {
        self.set_opt(id, "folder", path);
        self.wid.photos.remove(&id);
        self.widgets_tick();
    }

    // ------------------------------------------------------------------ time and data

    pub fn widgets_animating(&self) -> bool {
        self.wid.photos.values().any(|p| p.prev.as_ref().map(|(_, t0)| t0.elapsed().as_secs_f32() < FADE_S).unwrap_or(false))
    }

    /// Fetch what is due, turn to the next photo, redraw what shows the time, and come back when
    /// something is next due (a second for a clock with seconds, else the next minute).
    pub fn widgets_tick(&mut self) {
        let all = self.all_widgets();
        if all.is_empty() {
            return;
        }
        let now_i = Instant::now();
        let st = now();
        let to_minute = Duration::from_millis(((60 - st.wSecond as u64) * 1000).saturating_sub(st.wMilliseconds as u64).max(200));
        let mut next = now_i + to_minute;
        for (id, w, rect) in all {
            match w.kind.as_str() {
                "clock" if w.opt("seconds") == "1" => {
                    next = next.min(now_i + Duration::from_millis(1000u64.saturating_sub(st.wMilliseconds as u64).max(50)));
                }
                "weather" => {
                    let key = App::weather_key(&w);
                    let due = match self.wid.weather.get(&id) {
                        Some(f) if f.key == key => f.at + if f.failed { RETRY } else { WEATHER_EVERY },
                        _ => now_i,
                    };
                    if due <= now_i && !self.wid.busy.contains(&(id, 0)) {
                        self.fetch_weather_for(id, &w, key);
                    } else {
                        next = next.min(due);
                    }
                }
                "stocks" => {
                    let key = w.opt("tickers").to_string();
                    let due = match self.wid.stocks.get(&id) {
                        Some(f) if f.key == key => f.at + if f.failed { RETRY } else { STOCKS_EVERY },
                        _ => now_i,
                    };
                    if due <= now_i && !self.wid.busy.contains(&(id, 1)) {
                        self.wid.busy.insert((id, 1));
                        let syms = App::tickers(&w);
                        std::thread::spawn(move || {
                            let r = fetch_quotes(&syms);
                            events::post(Ev::Widget(WidgetEv::Stocks { id, key, r }));
                        });
                    } else {
                        next = next.min(due);
                    }
                }
                "photos" => {
                    let folder = App::photos_folder(&w);
                    let listed = self.wid.photos.get(&id).map(|p| p.folder == folder).unwrap_or(false);
                    if !listed {
                        if !self.wid.busy.contains(&(id, 2)) {
                            self.wid.busy.insert((id, 2));
                            std::thread::spawn(move || {
                                let files = list_photos(&folder);
                                events::post(Ev::Widget(WidgetEv::PhotoList { id, folder, files }));
                            });
                        }
                    } else if let Some(p) = self.wid.photos.get(&id) {
                        if p.due <= now_i && !p.files.is_empty() && !self.wid.busy.contains(&(id, 3)) {
                            let idx = if p.cur.is_none() { p.idx } else { (p.idx + 1) % p.files.len() };
                            self.load_photo(id, idx, rect, w.opt("fit") == "1");
                        } else if !p.files.is_empty() {
                            next = next.min(p.due);
                        }
                    }
                }
                _ => {}
            }
        }
        self.invalidate();
        let ms = next.saturating_duration_since(Instant::now()).as_millis().clamp(50, 60_000) as u32;
        unsafe {
            let _ = windows::Win32::UI::WindowsAndMessaging::SetTimer(Some(self.msg_hwnd), T_WIDGET, ms, None);
        }
    }

    fn fetch_weather_for(&mut self, id: u32, w: &Widget, key: String) {
        self.wid.busy.insert((id, 0));
        let (lat, lon) = (w.opt("lat").parse::<f64>().ok(), w.opt("lon").parse::<f64>().ok());
        let f = App::weather_unit_f(w);
        let l = self.lang;
        // No place yet: the city of the PC's time zone, looked up first.
        let guess = if lat.is_none() || lon.is_none() { tz_city() } else { None };
        std::thread::spawn(move || {
            let mut place = None;
            let coords = match (lat, lon) {
                (Some(a), Some(b)) => Some((a, b)),
                _ => guess.and_then(|c| geocode(&c, l).ok()).and_then(|v| v.into_iter().next()).map(|p| {
                    let c = (p.lat, p.lon);
                    place = Some(p);
                    c
                }),
            };
            let r = match coords {
                Some((a, b)) => fetch_weather(a, b, f),
                None => Err("no place".into()),
            };
            events::post(Ev::Widget(WidgetEv::Weather { id, key, r, place }));
        });
    }

    fn load_photo(&mut self, id: u32, idx: usize, rect: Rect, fit: bool) {
        let Some(p) = self.wid.photos.get_mut(&id) else { return };
        let Some(path) = p.files.get(idx).cloned() else { return };
        p.idx = idx;
        self.wid.busy.insert((id, 3));
        let (tw, th) = (rect.w * self.scale, rect.h * self.scale);
        std::thread::spawn(move || {
            unsafe {
                let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
            }
            let img = r::decode_photo_cpu(&path, |iw, ih| {
                let (iw, ih) = (iw as f32, ih as f32);
                // Enough pixels to fill the widget whichever way the photo turns out to stand.
                let need = tw.max(th);
                if fit {
                    (need / iw.max(ih)).max(0.05)
                } else {
                    (need / iw.min(ih)).max(0.05)
                }
            })
            .map_err(|e| log::warn!("photo {path}: {e}"))
            .ok();
            events::post(Ev::Widget(WidgetEv::Photo { id, path, img }));
        });
    }

    pub fn on_widget_ev(&mut self, ev: WidgetEv) {
        match ev {
            WidgetEv::Weather { id, key, r, place } => {
                self.wid.busy.remove(&(id, 0));
                if let Err(e) = &r {
                    log::warn!("weather: {e}");
                }
                if let Some(p) = place {
                    // The guessed place is kept (not an undo step: nobody did it).
                    let key2 = format!("{:.4}|{:.4}", p.lat, p.lon);
                    if let Some(w) = self.layout.boxes.iter_mut().find(|b| b.id == id).and_then(|b| b.widget.as_mut()) {
                        if w.opt("lat").is_empty() {
                            w.opts.insert("place".into(), p.name.clone());
                            w.opts.insert("lat".into(), format!("{:.4}", p.lat));
                            w.opts.insert("lon".into(), format!("{:.4}", p.lon));
                            self.layout_changed();
                        }
                    }
                    let unit = self.widget_of(id).map(App::weather_unit_f).unwrap_or(false);
                    let key = format!("{key2}|{unit}");
                    self.wid.weather.insert(id, Fetched { key, at: Instant::now(), failed: r.is_err(), data: r.ok() });
                } else {
                    let old = self.wid.weather.remove(&id).filter(|f| f.key == key).and_then(|f| f.data);
                    let failed = r.is_err();
                    self.wid.weather.insert(id, Fetched { key, at: Instant::now(), failed, data: r.ok().or(old) });
                }
            }
            WidgetEv::Places { id, query, list } => {
                if let Some((pid, q)) = self.wid.place_pick.take() {
                    if pid == id && q == query {
                        if let Some(p) = list.first().cloned() {
                            self.set_place(id, &p);
                        }
                        self.invalidate();
                        return;
                    }
                }
                if self.box_edit.as_ref().map(|e| e.id == id && e.purpose == EditFor::Place).unwrap_or(false) && query == self.wid.places_q {
                    self.wid.places = list;
                    self.wid.place_sel = 0;
                }
            }
            WidgetEv::Stocks { id, key, r } => {
                self.wid.busy.remove(&(id, 1));
                if let Err(e) = &r {
                    log::warn!("stocks: {e}");
                }
                let old = self.wid.stocks.remove(&id).filter(|f| f.key == key).and_then(|f| f.data);
                let failed = r.is_err();
                self.wid.stocks.insert(id, Fetched { key, at: Instant::now(), failed, data: r.ok().or(old) });
            }
            WidgetEv::PhotoList { id, folder, mut files } => {
                self.wid.busy.remove(&(id, 2));
                let shuffled = self.widget_of(id).map(|w| w.opt("shuffle") != "0").unwrap_or(true);
                if shuffled {
                    shuffle(&mut files);
                }
                log::info!("photos widget: {} photo(s) in {folder}", files.len());
                self.wid.photos.insert(id, Photos { folder, files, idx: 0, cur: None, prev: None, due: Instant::now() });
            }
            WidgetEv::Photo { id, path, img } => {
                self.wid.busy.remove(&(id, 3));
                let every = self.widget_of(id).map(App::photos_every).unwrap_or(Duration::from_secs(30));
                let bmp = img.and_then(|i| self.gpu.bitmap(&i).ok());
                if let Some(p) = self.wid.photos.get_mut(&id) {
                    match bmp {
                        Some(b) => {
                            p.prev = p.cur.take().map(|(b, _)| (b, Instant::now()));
                            p.cur = Some((b, path));
                            p.due = Instant::now() + every;
                        }
                        // Not a picture after all: the next one at once.
                        None => {
                            if !p.files.is_empty() {
                                p.idx = (p.idx + 1) % p.files.len();
                            }
                            p.due = Instant::now();
                        }
                    }
                }
                crate::anim::set(true);
            }
        }
        self.widgets_tick();
    }
}
