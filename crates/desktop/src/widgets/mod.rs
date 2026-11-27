//! Widgets: a clock, a calendar, the weather, a photo slideshow and stock prices. Each is a box
//! (`BoxModel::widget`) so it moves, sizes, snaps, locks and goes to pages like a box, but it draws
//! its own surface (no title bar, `paint.rs`) and has its own customize panel (`panel.rs`): style,
//! background, color, corners, border, shadow, text, accent, font, and each kind's own options.
//! Weather and prices come from the internet on threads of their own, from `HOSTS` only.

mod paint;
mod panel;

pub use panel::Panel;

use crate::app::{App, Hit, T_WIDGET, T_WIDGET_GEO};
use crate::events::{self, Ev};
use deskboxes_core::cal;
use deskboxes_core::geom::{Pt, Rect};
use deskboxes_core::model::{BoxModel, CalEvent, MonitorLayout, Rgba, Widget};
use deskboxes_core::snapshot::IconImage;
use deskboxes_i18n::Lang;
use deskboxes_render::{self as r, Color, RectF};
use serde_json::{json, Value};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::SYSTEMTIME;
use windows::Win32::Graphics::DirectWrite::IDWriteTextFormat;

pub const KINDS: [&str; 5] = ["clock", "calendar", "weather", "photos", "stocks"];
/// Where widget data may come from (HTTPS only, `update::http::get_from`).
const HOSTS: [&str; 3] = ["api.open-meteo.com", "geocoding-api.open-meteo.com", "query1.finance.yahoo.com"];
/// The fonts a widget can use: (option value, family, name shown).
pub(crate) const FONTS: [(&str, &str, &str); 5] = [
    ("", "Segoe UI Variable Display", "Segoe"),
    ("bahn", "Bahnschrift", "Bahnschrift"),
    ("serif", "Georgia", "Georgia"),
    ("mono", "Consolas", "Consolas"),
    ("hand", "Segoe Print", "Print"),
];
const ICONS: &str = "Segoe Fluent Icons";
const WEATHER_EVERY: Duration = Duration::from_secs(30 * 60);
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

fn hex(c: Rgba) -> String {
    format!("#{:02X}{:02X}{:02X}", c.r, c.g, c.b)
}

fn parse_hex(s: &str) -> Option<Rgba> {
    let h = s.trim_start_matches('#');
    let x = u32::from_str_radix(h, 16).ok().filter(|_| h.len() == 6)?;
    Some(Rgba { r: (x >> 16) as u8, g: (x >> 8) as u8, b: x as u8, a: 255 })
}

/// What the text field is typed in for: a box title, or a widget's.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum EditFor {
    Title,
    /// A new event on this day (days since 1970).
    Event(i64),
    /// The weather's place.
    Place,
    /// The city a clock shows the time of.
    City,
    Tickers,
}

impl EditFor {
    fn searches_places(self) -> bool {
        matches!(self, EditFor::Place | EditFor::City)
    }
}

/// A place (a city search's result).
#[derive(Clone, Debug)]
pub struct Place {
    pub name: String,
    pub area: String,
    pub lat: f64,
    pub lon: f64,
    /// Its time zone ("Asia/Tokyo").
    pub tz: String,
}

#[derive(Clone, Debug)]
pub struct WeatherData {
    pub temp: f32,
    pub feels: f32,
    pub humidity: f32,
    pub wind: f32,
    pub code: u32,
    pub day: bool,
    /// The next hours: (hour, temperature, code).
    pub hours: Vec<(u32, f32, u32)>,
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
    PhotoList { id: u32, key: String, files: Vec<String> },
    Photo { id: u32, path: String, img: Option<IconImage> },
}

struct Fetched<T> {
    key: String,
    at: Instant,
    data: Option<T>,
    failed: bool,
}

struct Photos {
    /// The folder and whether its subfolders count ("folder|1").
    key: String,
    files: Vec<String>,
    idx: usize,
    cur: Option<(r::Bitmap, String)>,
    /// The photo before, and when the change to `cur` started (its transition).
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
    fonts: RefCell<HashMap<(usize, u32, i32), IDWriteTextFormat>>,
    icons: RefCell<HashMap<u32, IDWriteTextFormat>>,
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
    /// Enter was pressed before the results came: the first one is taken then.
    place_pick: Option<(u32, EditFor, String)>,
    /// The widget under the pointer (its customize button shows), since when.
    hover: Option<(u32, Instant)>,
    /// The customize panel.
    pub panel: Option<Panel>,
    /// The open field is in the customize panel (not in the widget).
    field_in_panel: bool,
}

/// A day's line on the calendar: a holiday (`off`: a day off), or an event (`ev`: its index).
#[derive(Clone)]
struct Mark {
    text: String,
    time: String,
    off: bool,
    ev: Option<usize>,
}

/// The time to show: a clock's city's (its time zone), else this PC's.
pub(crate) struct Now {
    pub st: SYSTEMTIME,
    /// Minutes ahead of this PC (0 here).
    pub ahead: i32,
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
fn locale_sunday_first() -> bool {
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

/// Windows' ICU (icu.dll): time zones by name.
mod icu {
    use std::sync::OnceLock;
    type Open = unsafe extern "C" fn(*const u16, i32, *const u8, i32, *mut i32) -> *mut core::ffi::c_void;
    type SetMillis = unsafe extern "C" fn(*mut core::ffi::c_void, f64, *mut i32);
    type Get = unsafe extern "C" fn(*const core::ffi::c_void, i32, *mut i32) -> i32;
    type Close = unsafe extern "C" fn(*mut core::ffi::c_void);
    type DefaultTz = unsafe extern "C" fn(*mut u16, i32, *mut i32) -> i32;
    struct Fns {
        open: Open,
        set_millis: SetMillis,
        get: Get,
        close: Close,
        default_tz: DefaultTz,
    }

    type Proc = unsafe extern "system" fn() -> isize;
    fn fns() -> Option<&'static Fns> {
        static F: OnceLock<Option<Fns>> = OnceLock::new();
        F.get_or_init(|| unsafe {
            use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
            let m = LoadLibraryW(windows::core::w!("icu.dll")).ok()?;
            Some(Fns {
                open: std::mem::transmute::<Proc, Open>(GetProcAddress(m, windows::core::s!("ucal_open"))?),
                set_millis: std::mem::transmute::<Proc, SetMillis>(GetProcAddress(m, windows::core::s!("ucal_setMillis"))?),
                get: std::mem::transmute::<Proc, Get>(GetProcAddress(m, windows::core::s!("ucal_get"))?),
                close: std::mem::transmute::<Proc, Close>(GetProcAddress(m, windows::core::s!("ucal_close"))?),
                default_tz: std::mem::transmute::<Proc, DefaultTz>(GetProcAddress(m, windows::core::s!("ucal_getDefaultTimeZone"))?),
            })
        })
        .as_ref()
    }

    /// The PC's time zone ("Europe/Warsaw").
    pub fn default_zone() -> Option<String> {
        let f = fns()?;
        let mut buf = [0u16; 64];
        let mut ec = 0i32;
        let n = unsafe { (f.default_tz)(buf.as_mut_ptr(), buf.len() as i32, &mut ec) };
        (ec <= 0 && n > 0).then(|| String::from_utf16_lossy(&buf[..n as usize]))
    }

    /// Now in zone `tz` (None: the PC's): year, month, day, hour, minute, second, ms, weekday
    /// (0 = Sunday), and its offset from UTC in minutes.
    pub fn now_in(tz: Option<&str>) -> Option<[i32; 9]> {
        let f = fns()?;
        let ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).ok()?.as_millis() as f64;
        let id: Vec<u16> = tz.unwrap_or("").encode_utf16().collect();
        unsafe {
            let mut ec = 0i32;
            let c = (f.open)(if tz.is_some() { id.as_ptr() } else { std::ptr::null() }, if tz.is_some() { id.len() as i32 } else { 0 }, std::ptr::null(), 1, &mut ec);
            if c.is_null() || ec > 0 {
                return None;
            }
            (f.set_millis)(c, ms, &mut ec);
            // UCAL_YEAR 1, MONTH 2 (from 0), DATE 5, DAY_OF_WEEK 7 (1 = Sunday), HOUR_OF_DAY 11,
            // MINUTE 12, SECOND 13, MILLISECOND 14, ZONE_OFFSET 15, DST_OFFSET 16.
            let g = |field: i32| {
                let mut e = 0i32;
                (f.get)(c, field, &mut e)
            };
            let v = [g(1), g(2) + 1, g(5), g(11), g(12), g(13), g(14), g(7) - 1, (g(15) + g(16)) / 60_000];
            (f.close)(c);
            (ec <= 0).then_some(v)
        }
    }
}

/// The city of the PC's time zone ("Europe/Warsaw" → "Warsaw"): the weather's first place,
/// without asking where the PC is.
fn tz_city() -> Option<String> {
    let id = icu::default_zone()?;
    (id.contains('/') && !id.starts_with("Etc/")).then(|| id.rsplit('/').next().unwrap_or("").replace('_', " "))
}

/// The time in `tz` ("" = this PC's).
pub(crate) fn time_in(tz: &str) -> Now {
    let here = now();
    if tz.is_empty() {
        return Now { st: here, ahead: 0 };
    }
    match (icu::now_in(Some(tz)), icu::now_in(None)) {
        (Some(v), Some(h)) => Now {
            st: SYSTEMTIME {
                wYear: v[0] as u16,
                wMonth: v[1] as u16,
                wDay: v[2] as u16,
                wHour: v[3] as u16,
                wMinute: v[4] as u16,
                wSecond: v[5] as u16,
                wMilliseconds: v[6] as u16,
                wDayOfWeek: v[7] as u16,
            },
            ahead: v[8] - h[8],
        },
        _ => Now { st: here, ahead: 0 },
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
                    Some(Place {
                        name: p["name"].as_str()?.to_string(),
                        area,
                        lat: p["latitude"].as_f64()?,
                        lon: p["longitude"].as_f64()?,
                        tz: p["timezone"].as_str().unwrap_or("").to_string(),
                    })
                })
                .collect()
        })
        .unwrap_or_default())
}

fn fetch_weather(lat: f64, lon: f64, f: bool) -> Result<WeatherData, String> {
    let v = get_json(&format!(
        "https://api.open-meteo.com/v1/forecast?latitude={lat:.4}&longitude={lon:.4}&current=temperature_2m,apparent_temperature,relative_humidity_2m,wind_speed_10m,weather_code,is_day&hourly=temperature_2m,weather_code&daily=weather_code,temperature_2m_max,temperature_2m_min&timezone=auto&forecast_days=8{}",
        if f { "&temperature_unit=fahrenheit&wind_speed_unit=mph" } else { "" }
    ))?;
    let c = &v["current"];
    if c["temperature_2m"].is_null() {
        return Err("no current weather in the answer".into());
    }
    let num = |x: &Value| x.as_f64().unwrap_or(0.0) as f32;
    // The hours after now (times are the place's, as "2026-11-27T14:00": they compare as text).
    let cur = c["time"].as_str().unwrap_or("");
    let h = &v["hourly"];
    let hours = h["time"]
        .as_array()
        .map(|a| {
            a.iter()
                .enumerate()
                .filter(|(_, t)| t.as_str().map(|t| t > cur).unwrap_or(false))
                .take(8)
                .map(|(i, t)| {
                    let hr = t.as_str().and_then(|t| t.get(11..13)).and_then(|x| x.parse().ok()).unwrap_or(0);
                    (hr, num(&h["temperature_2m"][i]), h["weather_code"][i].as_u64().unwrap_or(0) as u32)
                })
                .collect()
        })
        .unwrap_or_default();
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
    Ok(WeatherData {
        temp: num(&c["temperature_2m"]),
        feels: num(&c["apparent_temperature"]),
        humidity: num(&c["relative_humidity_2m"]),
        wind: num(&c["wind_speed_10m"]),
        code: c["weather_code"].as_u64().unwrap_or(0) as u32,
        day: c["is_day"].as_u64().unwrap_or(1) == 1,
        hours,
        days,
    })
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

/// The pictures in a folder (and three levels of subfolders with `sub`), 5000 at most, by name.
fn list_photos(folder: &str, sub: bool) -> Vec<String> {
    fn walk(d: &std::path::Path, depth: u32, out: &mut Vec<String>) {
        let Ok(rd) = std::fs::read_dir(d) else { return };
        for e in rd.flatten() {
            if out.len() >= 5000 {
                return;
            }
            let p = e.path();
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_dir() {
                if depth > 0 {
                    walk(&p, depth - 1, out);
                }
            } else if p.extension().and_then(|x| x.to_str()).map(|x| PHOTO_EXT.contains(&x.to_ascii_lowercase().as_str())).unwrap_or(false) {
                out.push(p.display().to_string());
            }
        }
    }
    let mut v = vec![];
    walk(std::path::Path::new(folder), if sub { 3 } else { 0 }, &mut v);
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

impl App {
    // ------------------------------------------------------------------ text

    pub(crate) fn wtf(&self, font: usize, size: f32, weight: i32) -> Option<IDWriteTextFormat> {
        let key = (font, (size * 4.0).round() as u32, weight);
        if let Some(f) = self.wid.fonts.borrow().get(&key) {
            return Some(f.clone());
        }
        let f = self.gpu.text_format_weight(FONTS.get(font).unwrap_or(&FONTS[0]).1, size, weight).ok()?;
        self.wid.fonts.borrow_mut().insert(key, f.clone());
        Some(f)
    }

    fn icon_tf(&self, size: f32) -> Option<IDWriteTextFormat> {
        let key = (size * 4.0).round() as u32;
        if let Some(f) = self.wid.icons.borrow().get(&key) {
            return Some(f.clone());
        }
        let f = self.gpu.text_format(ICONS, size, false).ok()?;
        self.wid.icons.borrow_mut().insert(key, f.clone());
        Some(f)
    }

    pub(crate) fn measure(&self, font: usize, s: &str, size: f32, weight: i32) -> f32 {
        self.wtf(font, size, weight).and_then(|tf| self.gpu.label(&tf, s, 10_000.0, size * 1.3, 1, false).ok()).map(|l| r::text_width(&l)).unwrap_or(0.0)
    }

    /// One line of text, its top at `y`: `x` is its left (`align` 0), middle (1) or right (2).
    /// Cut with an ellipsis past `max_w`; with `shadow`, a soft shadow under it (on the bare
    /// wallpaper). Returns its width.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn draw_str(&self, dc: &r::Dc, font: usize, s: &str, size: f32, weight: i32, x: f32, y: f32, max_w: f32, align: u8, c: Color, shadow: bool) -> r::R<f32> {
        let Some(tf) = self.wtf(font, size, weight) else { return Ok(0.0) };
        let l = self.gpu.label(&tf, s, max_w.max(1.0), size * 1.3, 1, false)?;
        let w = r::text_width(&l);
        let x0 = match align {
            1 => x - w / 2.0,
            2 => x - w,
            _ => x,
        };
        let (x0, y0) = ((x0 * self.scale).round() / self.scale, (y * self.scale).round() / self.scale);
        if shadow {
            let k = (size / 40.0).clamp(0.6, 2.5);
            r::draw_text(dc, &l, x0, y0 + k, r::rgba(0, 0, 0, 0.28 * c.a))?;
            r::draw_text(dc, &l, x0 + k * 0.5, y0 + k * 1.5, r::rgba(0, 0, 0, 0.16 * c.a))?;
        }
        r::draw_text(dc, &l, x0, y0, c)?;
        Ok(w)
    }

    /// A Segoe Fluent Icons glyph centred on cx, cy.
    pub(crate) fn draw_icon(&self, dc: &r::Dc, glyph: &str, size: f32, cx: f32, cy: f32, c: Color) -> r::R<()> {
        let Some(tf) = self.icon_tf(size) else { return Ok(()) };
        let l = self.gpu.label(&tf, glyph, size * 2.0, size * 1.2, 1, false)?;
        let (w, h) = (r::text_width(&l), r::text_height(&l));
        r::draw_text(dc, &l, (cx - w / 2.0).round(), (cy - h / 2.0).round(), c)
    }

    fn locale(&self) -> &'static str {
        if self.lang == Lang::Pl {
            "pl-PL"
        } else {
            "en-US"
        }
    }

    /// A day (days since 1970) as Windows writes it with `pat` ("dddd, d MMMM").
    pub(crate) fn fmt_day(&self, z: i64, pat: &str) -> String {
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

    pub(crate) fn long_day(&self, z: i64) -> String {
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

    /// A widget setting: an option (`opts`), or "@style", "@tint" (the box's color, "#RRGGBB" or
    /// ""), "@op" (its opacity, 0–100), "@blur". `quiet`: shown at once, no undo step (a slider
    /// being dragged: one step when it is let go).
    pub(crate) fn put(&mut self, id: u32, key: &str, val: &str, quiet: bool) {
        let (key, val) = (key.to_string(), val.to_string());
        let apply = move |l: &mut MonitorLayout| {
            let Some(b) = l.boxes.iter_mut().find(|b| b.id == id) else { return };
            match key.as_str() {
                "@op" => b.style.opacity = (val.parse::<f32>().unwrap_or(80.0) / 100.0).clamp(0.0, 1.0),
                "@blur" => b.style.blur = val.parse::<f32>().unwrap_or(30.0),
                "@tint" => b.style.color = parse_hex(&val),
                _ => {
                    let Some(w) = b.widget.as_mut() else { return };
                    if key == "@style" {
                        w.style = val;
                    } else if val.is_empty() {
                        w.opts.remove(&key);
                    } else {
                        w.opts.insert(key, val);
                    }
                }
            }
        };
        if quiet {
            apply(&mut self.layout);
            self.invalidate();
        } else {
            self.change_layout(|l, _| apply(l));
            self.widgets_tick();
        }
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
            "clock" => (250.0, 130.0),
            "calendar" => (300.0, 320.0),
            "weather" => (300.0, 210.0),
            "photos" => (340.0, 240.0),
            _ => (300.0, 220.0),
        };
        let bounds = Rect::new(0.0, 0.0, self.size_dip.0, self.size_dip.1);
        let r = Rect::new(at.x, at.y, w, h).clamp_into(&self.work.clamp_into(&bounds));
        let mut wd = Widget { kind: kind.to_string(), style: "clean".into(), ..Default::default() };
        if kind == "stocks" {
            wd.opts.insert("tickers".into(), "^GSPC,AAPL,MSFT".into());
        }
        let title = App::widget_name(self.lang, kind).to_string();
        let style = self.settings.default_style.clone();
        let mut id = 0;
        self.change_layout(|l, _| {
            id = deskboxes_core::layout::create_widget(l, r, &title, style, wd);
        });
        log::info!("widget {kind} added at {:.0},{:.0}", r.x, r.y);
        self.widgets_tick();
        // A new widget: its options at once, so it is made one's own.
        self.open_panel(id);
    }

    // ------------------------------------------------------------------ options

    /// A widget option with its default (which can follow the style).
    pub(crate) fn wopt(w: &Widget, key: &str) -> String {
        let v = w.opt(key);
        if !v.is_empty() {
            return v.to_string();
        }
        let shaped = w.style == "shaped";
        match key {
            // A shaped widget is an object of its own (a clock face, a page, a sky, a print).
            "bg" => if shaped && w.kind != "stocks" { "none" } else { "glass" }.into(),
            "border" => if App::wopt(w, "bg") == "none" { "none" } else { "faint" }.into(),
            "shadow" => if shaped { "1" } else { "0" }.into(),
            "ink" => "auto".into(),
            "weight" => match w.style.as_str() {
                "bold" => "bold",
                "shaped" => "regular",
                _ => "thin",
            }
            .into(),
            "tsize" => "m".into(),
            "date" => "long".into(),
            "face" => "ticks".into(),
            "view" => "month".into(),
            "wkend" => "sun".into(),
            "upcoming" | "shuffle" | "sub" | "spark" | "names" => "1".into(),
            "days" => "5".into(),
            "every" => "30".into(),
            "trans" => "fade".into(),
            "caption" => if w.style == "clean" { "0" } else { "1" }.into(),
            "chg" => "pct".into(),
            "refresh" => "5".into(),
            _ => String::new(),
        }
    }

    fn on(w: &Widget, key: &str) -> bool {
        App::wopt(w, key) == "1"
    }

    fn clock_24h(w: &Widget) -> bool {
        match w.opt("h24") {
            "1" => true,
            "0" => false,
            _ => locale_24h(),
        }
    }

    fn sunday_first(w: &Widget) -> bool {
        match w.opt("week") {
            "sun" => true,
            "mon" => false,
            _ => locale_sunday_first(),
        }
    }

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

    fn photos_folder(w: &Widget) -> String {
        match w.opt("folder") {
            "" => deskboxes_shell::items::known_folders().into_iter().find(|(n, _)| *n == "pictures").map(|(_, p)| p.display().to_string()).unwrap_or_default(),
            f => f.to_string(),
        }
    }

    fn photos_key(w: &Widget) -> String {
        format!("{}|{}", App::photos_folder(w), App::wopt(w, "sub"))
    }

    fn photos_every(w: &Widget) -> Duration {
        Duration::from_secs(App::wopt(w, "every").parse::<u64>().unwrap_or(30).clamp(5, 24 * 3600))
    }

    fn tickers(w: &Widget) -> Vec<String> {
        w.opt("tickers").split([',', ' ', ';']).map(|s| s.trim().to_uppercase()).filter(|s| !s.is_empty()).take(8).collect()
    }

    // ------------------------------------------------------------------ the calendar's days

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

    /// The next `n` holidays and events from day `from` (two months ahead at most).
    fn next_marks(&self, from: i64, n: usize) -> Vec<(i64, Mark)> {
        let m = self.marks(from, from + 62);
        let mut days: Vec<_> = m.into_iter().collect();
        days.sort_by_key(|(z, _)| *z);
        days.into_iter().flat_map(|(z, v)| v.into_iter().map(move |mk| (z, mk))).take(n).collect()
    }

    fn cal_view(&self, id: u32, w: &Widget) -> CalView {
        self.wid.cal.get(&id).copied().unwrap_or_else(|| {
            let t = now();
            CalView { y: t.wYear as i32, m: t.wMonth as u32, day: (App::wopt(w, "view") == "day").then(today) }
        })
    }

    // ------------------------------------------------------------------ the text field

    /// Where a widget's text field is (None: a box title's).
    pub fn widget_field(&self, b: &BoxModel, purpose: EditFor) -> Option<Rect> {
        if purpose == EditFor::Title {
            return None;
        }
        if self.wid.field_in_panel {
            if let Some(r) = self.panel_field_rect(purpose) {
                return Some(r);
            }
        }
        let r0 = self.shown_rect(b);
        match purpose {
            EditFor::Event(z) => Some(self.day_lay(b, z, r0).add.inflate(-1.0)),
            _ => Some(Rect::new(r0.x + 10.0, r0.y + 10.0, r0.w - 20.0, 32.0)),
        }
    }

    pub fn widget_field_font(&self) -> Option<IDWriteTextFormat> {
        self.wtf(0, 13.0, 400)
    }

    fn place_rows(&self, field: Rect) -> Vec<(Rect, usize)> {
        (0..self.wid.places.len().min(5)).map(|i| (Rect::new(field.x, field.bottom() + 6.0 + i as f32 * 34.0, field.w, 32.0), i)).collect()
    }

    /// A widget's open field (over everything, so the places found can drop down over what is
    /// below): its hint while empty and the places found.
    pub(crate) fn paint_widget_field(&self, dc: &r::Dc) -> r::R<()> {
        let Some(be) = self.box_edit.as_ref() else { return Ok(()) };
        let Some(b) = self.box_by_id(be.id) else { return Ok(()) };
        let Some(field) = self.widget_field(b, be.purpose) else { return Ok(()) };
        let light = self.light;
        self.paint_title_field(dc, light)?;
        let hint_c = if light { r::rgba(0, 0, 0, 0.42) } else { r::rgba(255, 255, 255, 0.45) };
        if be.ed.string().is_empty() {
            let hint = match be.purpose {
                EditFor::Event(_) => tr(self.lang, "np. 18:30 Kolacja", "e.g. 18:30 Dinner"),
                EditFor::Place | EditFor::City => tr(self.lang, "Wpisz miasto…", "Type a city…"),
                _ => tr(self.lang, "Symbole, np. AAPL, MSFT, CDR.WA", "Symbols, e.g. AAPL, MSFT, CDR.WA"),
            };
            self.draw_str(dc, 0, hint, 13.0, 400, field.x + 8.0, field.y + field.h / 2.0 - 9.0, field.w - 16.0, 0, hint_c, false)?;
        }
        if be.purpose.searches_places() {
            let (bg, fg) = if light { (r::rgba(252, 252, 252, 1.0), r::rgba(0, 0, 0, 0.9)) } else { (r::rgba(44, 44, 44, 1.0), r::rgba(255, 255, 255, 1.0)) };
            let rows = self.place_rows(field);
            if let (Some(f), Some(l)) = (rows.first(), rows.last()) {
                let card = Rect::new(f.0.x - 4.0, f.0.y - 4.0, f.0.w + 8.0, l.0.bottom() - f.0.y + 8.0);
                paint::soft_shadow(dc, card, 8.0, 0.18)?;
                r::fill_round(dc, rf(card), 8.0, bg)?;
                r::stroke_round(dc, rf(card.inflate(-0.5)), 8.0, with_a(fg, 0.1), 1.0)?;
            }
            let (ar, ag, ab) = crate::app::accent();
            for (rr, i) in rows {
                let p = &self.wid.places[i];
                if i == self.wid.place_sel {
                    r::fill_round(dc, rf(rr), 5.0, r::rgba(ar, ag, ab, 0.22))?;
                }
                let nw = self.draw_str(dc, 0, &p.name, 13.0, 600, rr.x + 10.0, rr.y + 7.0, rr.w - 20.0, 0, fg, false)?;
                self.draw_str(dc, 0, &p.area, 11.5, 400, rr.x + 18.0 + nw, rr.y + 8.5, (rr.w - nw - 28.0).max(10.0), 0, with_a(fg, 0.6), false)?;
            }
        }
        Ok(())
    }

    /// A key in a widget's field before the usual editing: Up/Down pick a place. True: taken.
    pub fn widget_edit_key(&mut self, vk: u16) -> bool {
        let purpose = self.box_edit.as_ref().map(|e| e.purpose);
        if !purpose.map(|p| p.searches_places()).unwrap_or(false) || self.wid.places.is_empty() {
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
        if self.box_edit.as_ref().map(|e| e.purpose.searches_places()).unwrap_or(false) {
            unsafe {
                let _ = windows::Win32::UI::WindowsAndMessaging::SetTimer(Some(self.msg_hwnd), T_WIDGET_GEO, 300, None);
            }
        }
    }

    pub fn widget_geo_due(&mut self) {
        let Some(be) = self.box_edit.as_ref().filter(|e| e.purpose.searches_places()) else { return };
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
        let Some(be) = self.box_edit.as_ref().filter(|e| e.purpose.searches_places()) else { return false };
        let (id, purpose) = (be.id, be.purpose);
        let Some(field) = self.box_by_id(id).and_then(|b| self.widget_field(b, purpose)) else { return false };
        if let Some((_, i)) = self.place_rows(field).into_iter().find(|(rr, _)| rr.contains(p)) {
            let place = self.wid.places[i].clone();
            self.box_edit = None;
            self.set_place(id, purpose, &place);
            self.invalidate();
            return true;
        }
        false
    }

    fn set_place(&mut self, id: u32, purpose: EditFor, p: &Place) {
        log::info!("{} place: {} ({})", if purpose == EditFor::City { "clock" } else { "weather" }, p.name, p.tz);
        let (name, lat, lon, tz) = (p.name.clone(), format!("{:.4}", p.lat), format!("{:.4}", p.lon), p.tz.clone());
        self.change_layout(|l, _| {
            if let Some(w) = l.boxes.iter_mut().find(|b| b.id == id).and_then(|b| b.widget.as_mut()) {
                if purpose == EditFor::City {
                    w.opts.insert("city".into(), name);
                    w.opts.insert("tz".into(), tz);
                } else {
                    w.opts.insert("place".into(), name);
                    w.opts.insert("lat".into(), lat);
                    w.opts.insert("lon".into(), lon);
                }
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
            EditFor::City if commit && text.is_empty() => {
                // Emptied: this PC's time again.
                self.change_layout(|l, _| {
                    if let Some(w) = l.boxes.iter_mut().find(|b| b.id == id).and_then(|b| b.widget.as_mut()) {
                        w.opts.remove("city");
                        w.opts.remove("tz");
                    }
                });
            }
            p if commit && p.searches_places() => {
                if let Some(pl) = self.wid.places.get(self.wid.place_sel).cloned().filter(|_| self.wid.places_q == text) {
                    self.set_place(id, p, &pl);
                } else if !text.is_empty() {
                    // Not looked up yet: the first place found is taken.
                    self.wid.place_pick = Some((id, p, text.clone()));
                    self.search_places(id, text);
                }
            }
            EditFor::Tickers if commit => {
                let v: Vec<String> = text.split([',', ' ', ';']).map(|s| s.trim().to_uppercase()).filter(|s| !s.is_empty()).collect();
                if !v.is_empty() {
                    self.put(id, "tickers", &v.join(","), false);
                }
            }
            _ => {}
        }
        if !purpose.searches_places() || !commit {
            self.wid.places.clear();
            self.wid.places_q.clear();
        }
        self.wid.field_in_panel = false;
        self.invalidate();
    }

    pub(crate) fn begin_widget_edit(&mut self, id: u32, purpose: EditFor, text: &str, in_panel: bool) {
        self.end_rename(true);
        self.wid.places.clear();
        self.wid.places_q.clear();
        self.wid.place_sel = 0;
        self.wid.field_in_panel = in_panel;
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

    /// The customize button of a widget (top right, shown while pointed at).
    pub(crate) fn gear_rect(r0: Rect) -> Rect {
        Rect::new(r0.right() - 36.0, r0.y + 8.0, 28.0, 28.0)
    }

    /// The pointer moved: the widget under it shows its customize button.
    pub fn widget_hover(&mut self, p: Pt) {
        let on = self.layout.boxes.iter().rev().find(|b| self.shown_rect(b).contains(p)).filter(|b| b.is_widget()).map(|b| b.id);
        if on != self.wid.hover.map(|h| h.0) {
            self.wid.hover = on.map(|id| (id, Instant::now()));
            crate::anim::set(true);
            self.invalidate();
        }
    }

    /// A click (let go without moving) on a widget.
    pub fn widget_click(&mut self, id: u32, p: Pt) {
        let Some(w) = self.widget_of(id).cloned() else { return };
        let Some(b) = self.box_by_id(id) else { return };
        let r0 = self.shown_rect(b);
        if App::gear_rect(r0).contains(p) {
            if self.wid.panel.as_ref().map(|pn| pn.id == id).unwrap_or(false) {
                self.close_panel();
            } else {
                self.open_panel(id);
            }
            return;
        }
        match w.kind.as_str() {
            "calendar" => {
                let mut v = self.cal_view(id, &w);
                if let Some(z) = v.day {
                    let lay = self.day_lay(b, z, r0);
                    if lay.back.contains(p) {
                        let (y, m, _) = cal::date(z);
                        v = CalView { y, m, day: None };
                    } else if lay.add.contains(p) {
                        self.begin_widget_edit(id, EditFor::Event(z), "", false);
                        return;
                    }
                } else if w.style == "bold" {
                    v.day = Some(today());
                } else {
                    let lay = self.month_lay(b, &w, r0, v);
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
                let on_name = Rect::new(r0.x, r0.y, r0.w * 0.6, 40.0).contains(p);
                let none = self.wid.weather.get(&id).map(|f| f.data.is_none()).unwrap_or(true);
                if on_name || (place.is_empty() && none) {
                    self.begin_widget_edit(id, EditFor::Place, &place, false);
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

    /// The wheel over a widget (a calendar: the months; the customize panel: scrolls). True: taken.
    pub fn widget_wheel(&mut self, p: Pt, delta: i16) -> bool {
        if self.panel_wheel(p, delta) {
            return true;
        }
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

    /// A widget's right-click menu (our own entries only): customize, the kind's quick actions,
    /// lock, page, remove.
    pub fn widget_menu(&self, id: u32, p: Pt) -> Option<Vec<Value>> {
        let b = self.box_by_id(id)?;
        let w = b.widget.as_ref()?;
        let l = self.lang;
        let mut v = vec![json!({ "id": "dbx.w.customize", "text": tr(l, "Dostosuj…", "Customize…"), "glyph": "\u{E771}" }), json!({ "separator": true })];
        let check = |id: &str, text: &str, on: bool| json!({ "id": id, "text": text, "checkable": true, "checked": on });
        match w.kind.as_str() {
            "clock" => {
                v.push(check("dbx.w.flip:seconds", tr(l, "Pokaż sekundy", "Show seconds"), App::on(w, "seconds")));
                v.push(check("dbx.w.h24", tr(l, "Zegar 24-godzinny", "24-hour clock"), App::clock_24h(w)));
            }
            "calendar" => {
                if let Some(z) = self.cal_view(id, w).day {
                    let r0 = self.shown_rect(b);
                    if let Some((_, mk)) = self.day_lay(b, z, r0).rows.into_iter().find(|(rr, _)| rr.contains(p)) {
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
            }
            "weather" => {
                v.push(json!({ "id": "dbx.w.place", "text": tr(l, "Zmień miejsce…", "Change place…"), "glyph": "\u{E707}" }));
                v.push(json!({ "id": "dbx.w.refresh", "text": tr(l, "Odśwież", "Refresh"), "glyph": "\u{E72C}" }));
            }
            "photos" => {
                v.push(json!({ "id": "dbx.w.next", "text": tr(l, "Następne zdjęcie", "Next photo"), "glyph": "\u{E893}" }));
                if self.wid.photos.get(&id).and_then(|p| p.cur.as_ref()).is_some() {
                    v.push(json!({ "id": "dbx.w.open", "text": tr(l, "Otwórz to zdjęcie", "Open this photo"), "glyph": "\u{E8E5}" }));
                }
                v.push(json!({ "id": "dbx.w.folder", "text": tr(l, "Wybierz folder…", "Choose folder…"), "glyph": "\u{ED25}" }));
            }
            _ => {
                v.push(json!({ "id": "dbx.w.tickers", "text": tr(l, "Zmień symbole…", "Change symbols…"), "glyph": "\u{E70F}" }));
                v.push(json!({ "id": "dbx.w.refresh", "text": tr(l, "Odśwież", "Refresh"), "glyph": "\u{E72C}" }));
            }
        }
        v.push(json!({ "separator": true }));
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

    /// A widget's command ("dbx.w." taken off): from its menu or its customize panel.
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
            "customize" => self.open_panel(id),
            "flip" => self.put(id, arg, if App::on(&w, arg) { "0" } else { "1" }, false),
            "h24" => self.put(id, "h24", if App::clock_24h(&w) { "0" } else { "1" }, false),
            "today" => {
                let t = now();
                self.wid.cal.insert(id, CalView { y: t.wYear as i32, m: t.wMonth as u32, day: None });
            }
            "addevent" => {
                let z = self.cal_view(id, &w).day.unwrap_or_else(today);
                let (y, m, _) = cal::date(z);
                self.wid.cal.insert(id, CalView { y, m, day: Some(z) });
                self.close_panel();
                self.begin_widget_edit(id, EditFor::Event(z), "", false);
            }
            "place" => self.begin_widget_edit(id, EditFor::Place, w.opt("place"), false),
            "refresh" => {
                self.wid.weather.remove(&id);
                self.wid.stocks.remove(&id);
                self.widgets_tick();
            }
            "tickers" => self.begin_widget_edit(id, EditFor::Tickers, &App::tickers(&w).join(", "), false),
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
            "tint" => self.open_color_picker(id, None),
            "here" => self.change_layout(|l, _| {
                if let Some(w) = l.boxes.iter_mut().find(|b| b.id == id).and_then(|b| b.widget.as_mut()) {
                    w.opts.remove("city");
                    w.opts.remove("tz");
                }
            }),
            "resetlook" => self.change_layout(|l, _| {
                if let Some(b) = l.boxes.iter_mut().find(|b| b.id == id) {
                    b.style.color = None;
                    b.style.opacity = 0.8;
                    b.style.blur = 60.0;
                    if let Some(w) = b.widget.as_mut() {
                        for k in ["bg", "border", "shadow", "ink", "accent", "font", "weight", "tsize", "radius"] {
                            w.opts.remove(k);
                        }
                    }
                }
            }),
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
        self.put(id, "folder", path, false);
        self.wid.photos.remove(&id);
        self.widgets_tick();
    }

    // ------------------------------------------------------------------ time and data

    pub fn widgets_animating(&self) -> bool {
        let fade = |t0: &Instant, s: f32| t0.elapsed().as_secs_f32() < s;
        self.wid.photos.values().any(|p| p.prev.as_ref().map(|(_, t0)| fade(t0, paint::CHANGE_S)).unwrap_or(false))
            || self.wid.hover.map(|(_, t0)| fade(&t0, paint::HOVER_S)).unwrap_or(false)
            || self.wid.panel.as_ref().map(|p| fade(&p.since, panel::OPEN_S)).unwrap_or(false)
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
                "clock" if App::on(&w, "seconds") => {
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
                    let every = Duration::from_secs(60 * App::wopt(&w, "refresh").parse::<u64>().unwrap_or(5).clamp(1, 60));
                    let due = match self.wid.stocks.get(&id) {
                        Some(f) if f.key == key => f.at + if f.failed { RETRY } else { every },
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
                    let key = App::photos_key(&w);
                    let listed = self.wid.photos.get(&id).map(|p| p.key == key).unwrap_or(false);
                    if !listed {
                        if !self.wid.busy.contains(&(id, 2)) {
                            self.wid.busy.insert((id, 2));
                            let (folder, sub) = (App::photos_folder(&w), App::on(&w, "sub"));
                            std::thread::spawn(move || {
                                let files = list_photos(&folder, sub);
                                events::post(Ev::Widget(WidgetEv::PhotoList { id, key, files }));
                            });
                        }
                    } else if let Some(p) = self.wid.photos.get(&id) {
                        if p.due <= now_i && !p.files.is_empty() && !self.wid.busy.contains(&(id, 3)) {
                            let idx = if p.cur.is_none() { p.idx } else { (p.idx + 1) % p.files.len() };
                            self.load_photo(id, idx, rect, App::on(&w, "fit"));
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
                    if let Some(w) = self.layout.boxes.iter_mut().find(|b| b.id == id).and_then(|b| b.widget.as_mut()) {
                        if w.opt("lat").is_empty() {
                            w.opts.insert("place".into(), p.name.clone());
                            w.opts.insert("lat".into(), format!("{:.4}", p.lat));
                            w.opts.insert("lon".into(), format!("{:.4}", p.lon));
                            self.layout_changed();
                        }
                    }
                    let key = self.widget_of(id).map(App::weather_key).unwrap_or(key);
                    self.wid.weather.insert(id, Fetched { key, at: Instant::now(), failed: r.is_err(), data: r.ok() });
                } else {
                    let old = self.wid.weather.remove(&id).filter(|f| f.key == key).and_then(|f| f.data);
                    let failed = r.is_err();
                    self.wid.weather.insert(id, Fetched { key, at: Instant::now(), failed, data: r.ok().or(old) });
                }
            }
            WidgetEv::Places { id, query, list } => {
                if let Some((pid, purpose, q)) = self.wid.place_pick.take() {
                    if pid == id && q == query {
                        if let Some(p) = list.first().cloned() {
                            self.set_place(id, purpose, &p);
                        }
                        self.invalidate();
                        return;
                    }
                    self.wid.place_pick = Some((pid, purpose, q));
                }
                if self.box_edit.as_ref().map(|e| e.id == id && e.purpose.searches_places()).unwrap_or(false) && query == self.wid.places_q {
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
            WidgetEv::PhotoList { id, key, mut files } => {
                self.wid.busy.remove(&(id, 2));
                if self.widget_of(id).map(|w| App::on(w, "shuffle")).unwrap_or(true) {
                    shuffle(&mut files);
                }
                log::info!("photos widget: {} photo(s) in {key}", files.len());
                self.wid.photos.insert(id, Photos { key, files, idx: 0, cur: None, prev: None, due: Instant::now() });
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
