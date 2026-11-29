//! What widgets show that comes from elsewhere: the time (here or in another city), the user's
//! date formats, the weather, stock prices and pictures. Web requests and decoding run on
//! threads of their own and come back as `Got` events.

use deskboxes_core::cal;
use deskboxes_core::snapshot::IconImage;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Foundation::SYSTEMTIME;
use windows::Win32::Globalization::*;

/// A result from a widget's thread.
pub enum Got {
    Places { query: String, list: Vec<Place> },
    Weather { key: String, res: Result<Weather, String> },
    Quotes { key: String, res: Result<Vec<Quote>, String> },
    PhotoList { id: u32, gen: u64, files: Vec<PathBuf> },
    Photo { id: u32, gen: u64, path: PathBuf, img: Option<IconImage> },
    /// What plays now (None: nothing), and its cover when that changed (Some(None): none).
    Media { now: Option<super::media::Playing>, art: Option<Option<IconImage>> },
}

fn post(g: Got) {
    crate::events::post(crate::events::Ev::Widget(g));
}

pub fn post_widget(g: Got) {
    post(g);
}

// ------------------------------------------------------------------ time

/// A moment as a wall clock shows it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Now {
    pub y: i32,
    pub mo: u32,
    pub d: u32,
    pub h: u32,
    pub mi: u32,
    pub s: u32,
    pub ms: u32,
}

impl Now {
    pub fn day(&self) -> i64 {
        cal::days(self.y, self.mo, self.d)
    }
    /// 0 = Monday … 6 = Sunday.
    pub fn weekday(&self) -> u32 {
        cal::weekday(self.y, self.mo, self.d)
    }
    fn st(&self) -> SYSTEMTIME {
        SYSTEMTIME {
            wYear: self.y as u16,
            wMonth: self.mo as u16,
            wDayOfWeek: ((self.weekday() + 1) % 7) as u16,
            wDay: self.d as u16,
            wHour: self.h as u16,
            wMinute: self.mi as u16,
            wSecond: self.s as u16,
            wMilliseconds: self.ms as u16,
        }
    }
}

/// The time now here (`tz` ""), or in IANA time zone `tz` ("Europe/Warsaw").
pub fn now_in(tz: &str) -> Now {
    if !tz.is_empty() {
        let utc = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0);
        if let Some(off) = zone_offset_ms(tz, utc as f64) {
            let t = utc + off;
            let (day, ms) = (t.div_euclid(86_400_000), t.rem_euclid(86_400_000));
            let (y, mo, d) = cal::date(day);
            let s = (ms / 1000) as u32;
            return Now { y, mo, d, h: s / 3600, mi: s / 60 % 60, s: s % 60, ms: (ms % 1000) as u32 };
        }
    }
    let st = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    Now { y: st.wYear as i32, mo: st.wMonth as u32, d: st.wDay as u32, h: st.wHour as u32, mi: st.wMinute as u32, s: st.wSecond as u32, ms: st.wMilliseconds as u32 }
}

type UOpen = unsafe extern "C" fn(*const u16, i32, *const u8, i32, *mut i32) -> *mut core::ffi::c_void;
type USet = unsafe extern "C" fn(*mut core::ffi::c_void, f64, *mut i32);
type UGet = unsafe extern "C" fn(*const core::ffi::c_void, i32, *mut i32) -> i32;
type UClose = unsafe extern "C" fn(*mut core::ffi::c_void);

/// Windows' own ICU (icu.dll, Windows 10 1903 and later), loaded the first time a clock shows
/// another city: it knows the IANA time zones the place search gives.
fn icu() -> Option<&'static (UOpen, USet, UGet, UClose)> {
    static ICU: OnceLock<Option<(UOpen, USet, UGet, UClose)>> = OnceLock::new();
    ICU.get_or_init(|| unsafe {
        use windows::Win32::System::LibraryLoader::*;
        let m = LoadLibraryExW(windows::core::w!("icu.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32).ok()?;
        let f = |n: &[u8]| GetProcAddress(m, windows::core::PCSTR(n.as_ptr()));
        let (o, s, g, c) = (f(b"ucal_open\0")?, f(b"ucal_setMillis\0")?, f(b"ucal_get\0")?, f(b"ucal_close\0")?);
        type Proc = unsafe extern "system" fn() -> isize;
        Some((std::mem::transmute::<Proc, UOpen>(o), std::mem::transmute::<Proc, USet>(s), std::mem::transmute::<Proc, UGet>(g), std::mem::transmute::<Proc, UClose>(c)))
    })
    .as_ref()
}

/// How far zone `tz`'s clocks are from UTC at `utc_ms` (summer time included).
pub fn zone_offset_ms(tz: &str, utc_ms: f64) -> Option<i64> {
    let (open, set, get, close) = icu()?;
    let z: Vec<u16> = tz.encode_utf16().collect();
    unsafe {
        let mut st = 0i32;
        // (1: UCAL_GREGORIAN; 15, 16: the zone's and summer time's offsets.)
        let c = open(z.as_ptr(), z.len() as i32, c"en_US".as_ptr() as *const u8, 1, &mut st);
        if c.is_null() || st > 0 {
            if !c.is_null() {
                close(c);
            }
            return None;
        }
        set(c, utc_ms, &mut st);
        let off = get(c, 15, &mut st) as i64 + get(c, 16, &mut st) as i64;
        close(c);
        (st <= 0).then_some(off)
    }
}

// ------------------------------------------------------------------ the user's formats

fn locale_info(t: u32) -> String {
    let mut b = [0u16; 128];
    let n = unsafe { GetLocaleInfoEx(PCWSTR::null(), t, Some(&mut b)) };
    String::from_utf16_lossy(&b[..(n.max(1) - 1) as usize])
}

/// `n` written with Windows' date pattern `pat` ("dddd, d MMMM") in the user's language.
pub fn date_text(n: &Now, pat: &str) -> String {
    let st = n.st();
    let p = HSTRING::from(pat);
    let mut b = [0u16; 128];
    let len = unsafe { GetDateFormatEx(PCWSTR::null(), ENUM_DATE_FORMATS_FLAGS(0), Some(&st), PCWSTR(p.as_ptr()), Some(&mut b), PCWSTR::null()) };
    cap(&String::from_utf16_lossy(&b[..(len.max(1) - 1) as usize]))
}

/// The user's long date without the year ("Friday, 27 November").
pub fn long_date(n: &Now) -> String {
    // (Windows' long date with its year taken out.)
    let pat = locale_info(0x20); // LOCALE_SLONGDATE
    let mut p = pat.replace("yyyy", "").replace("yy", "").replace('y', "");
    p = p.trim().trim_end_matches([',', '.', ' ', '\'']).trim_start_matches([',', '.', ' ']).to_string();
    if !p.contains('M') || !p.contains('d') {
        p = "dddd, d MMMM".into();
    }
    date_text(n, &p)
}

/// The first letter in capitals (Polish names are written small).
pub fn cap(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}

/// The user's clock: 24-hour (or AM/PM).
pub fn h24() -> bool {
    locale_info(0x23) == "1" // LOCALE_ITIME
}

pub fn am_pm(pm: bool) -> String {
    let s = locale_info(if pm { 0x29 } else { 0x28 });
    if s.is_empty() {
        (if pm { "PM" } else { "AM" }).into()
    } else {
        s
    }
}

/// The first day of the user's week: 0 = Monday … 6 = Sunday.
pub fn first_weekday() -> u32 {
    locale_info(0x100C).parse::<u32>().unwrap_or(0).min(6) // LOCALE_IFIRSTDAYOFWEEK
}

/// Day `wd`'s name (0 = Monday): "Mon" (`short`) or "M" (shortest).
pub fn day_name(wd: u32, shortest: bool) -> String {
    cap(&locale_info(if shortest { 0x60 } else { 0x31 } + wd.min(6)))
}

pub fn month_name(m: u32) -> String {
    cap(&locale_info(0x38 + m.clamp(1, 12) - 1))
}

/// The user's digit grouping and decimal signs ("," and "." in English).
pub fn number_signs() -> (String, String) {
    let (g, d) = (locale_info(0x0F), locale_info(0x0E));
    (if g.is_empty() { ",".into() } else { g }, if d.is_empty() { ".".into() } else { d })
}

/// The user's country ("PL", "US").
pub fn country() -> String {
    locale_info(0x5A) // LOCALE_SISO3166CTRYNAME
}

pub fn fahrenheit_here() -> bool {
    matches!(country().as_str(), "US" | "LR" | "MM" | "BS" | "BZ" | "KY" | "PW")
}

// ------------------------------------------------------------------ the web

const GEO: &str = "geocoding-api.open-meteo.com";
const METEO: &str = "api.open-meteo.com";
const QUOTES: &str = "query1.finance.yahoo.com";

fn get_json(url: &str, host: &str) -> Result<Value, String> {
    let b = crate::update::web_get(url, &[host])?;
    serde_json::from_slice(&b).map_err(|e| e.to_string())
}

fn enc(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// A place the search found.
#[derive(Clone, Debug)]
pub struct Place {
    pub name: String,
    /// Where it is: "Lesser Poland, Poland".
    pub area: String,
    pub lat: f64,
    pub lon: f64,
    pub tz: String,
}

/// Places named like `q` (Open-Meteo's geocoding, GeoNames' places), in `lang`.
pub fn search_places(q: String, lang: &'static str) {
    std::thread::spawn(move || {
        let url = format!("https://{GEO}/v1/search?name={}&count=20&language={lang}&format=json", enc(q.trim()));
        let list = match get_json(&url, GEO) {
            Ok(v) => {
                // The biggest places first (its own order put "Krakow" villages before Kraków).
                let mut found: Vec<(u64, Place)> = v["results"]
                    .as_array()
                    .map(|a| {
                        a.iter()
                            .filter_map(|r| {
                                let name = r["name"].as_str()?.to_string();
                                let mut area: Vec<&str> = vec![];
                                for k in ["admin1", "country"] {
                                    if let Some(s) = r[k].as_str().filter(|s| !s.is_empty() && *s != name) {
                                        area.push(s);
                                    }
                                }
                                let p = Place { area: area.join(", "), lat: r["latitude"].as_f64()?, lon: r["longitude"].as_f64()?, tz: r["timezone"].as_str().unwrap_or("").to_string(), name };
                                Some((r["population"].as_u64().unwrap_or(0), p))
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                found.sort_by_key(|p| std::cmp::Reverse(p.0));
                found.into_iter().take(8).map(|(_, p)| p).collect()
            }
            Err(e) => {
                log::warn!("place search: {e}");
                vec![]
            }
        };
        post(Got::Places { query: q, list });
    });
}

#[derive(Clone, Debug, Default)]
pub struct Hour {
    pub h: u32,
    pub temp: f32,
    pub code: u32,
    pub day: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Day {
    pub date: (i32, u32, u32),
    pub code: u32,
    pub max: f32,
    pub min: f32,
    pub rain: f32,
}

/// The weather at a place: now, the next hours and the next days.
#[derive(Clone, Debug, Default)]
pub struct Weather {
    pub temp: f32,
    pub code: u32,
    pub day: bool,
    pub hours: Vec<Hour>,
    pub days: Vec<Day>,
}

/// The weather at (`lat`, `lon`) from Open-Meteo (no key; the national weather services'
/// models), in °F (`f`) or °C.
pub fn fetch_weather(key: String, lat: f64, lon: f64, f: bool) {
    std::thread::spawn(move || {
        let units = if f { "&temperature_unit=fahrenheit" } else { "" };
        let url = format!(
            "https://{METEO}/v1/forecast?latitude={lat:.4}&longitude={lon:.4}&current=temperature_2m,weather_code,is_day\
             &hourly=temperature_2m,weather_code,is_day&forecast_hours=24\
             &daily=weather_code,temperature_2m_max,temperature_2m_min,precipitation_probability_max&forecast_days=7&timezone=auto{units}"
        );
        let res = get_json(&url, METEO).and_then(|v| {
            if v["error"].as_bool() == Some(true) {
                return Err(v["reason"].as_str().unwrap_or("error").to_string());
            }
            let c = &v["current"];
            let f32of = |x: &Value| x.as_f64().unwrap_or(0.0) as f32;
            let arr = |o: &Value, k: &str| o[k].as_array().cloned().unwrap_or_default();
            let h = &v["hourly"];
            let (ht, htemp, hcode, hday) = (arr(h, "time"), arr(h, "temperature_2m"), arr(h, "weather_code"), arr(h, "is_day"));
            let hours = (0..ht.len())
                .map(|i| Hour {
                    h: ht[i].as_str().and_then(|s| s.get(11..13)).and_then(|s| s.parse().ok()).unwrap_or(0),
                    temp: htemp.get(i).map(f32of).unwrap_or(0.0),
                    code: hcode.get(i).and_then(|x| x.as_u64()).unwrap_or(0) as u32,
                    day: hday.get(i).and_then(|x| x.as_u64()).unwrap_or(1) == 1,
                })
                .collect();
            let d = &v["daily"];
            let (dt, dcode, dmax, dmin, drain) = (arr(d, "time"), arr(d, "weather_code"), arr(d, "temperature_2m_max"), arr(d, "temperature_2m_min"), arr(d, "precipitation_probability_max"));
            let days = (0..dt.len())
                .filter_map(|i| {
                    Some(Day {
                        date: cal::parse_date(dt[i].as_str()?)?,
                        code: dcode.get(i).and_then(|x| x.as_u64()).unwrap_or(0) as u32,
                        max: dmax.get(i).map(f32of).unwrap_or(0.0),
                        min: dmin.get(i).map(f32of).unwrap_or(0.0),
                        rain: drain.get(i).map(f32of).unwrap_or(0.0),
                    })
                })
                .collect();
            if c.is_null() {
                return Err("no current weather".into());
            }
            Ok(Weather {
                temp: f32of(&c["temperature_2m"]),
                code: c["weather_code"].as_u64().unwrap_or(0) as u32,
                day: c["is_day"].as_u64().unwrap_or(1) == 1,
                hours,
                days,
            })
        });
        if let Err(e) = &res {
            log::warn!("weather: {e}");
        }
        post(Got::Weather { key, res });
    });
}

/// A stock, fund or index today.
#[derive(Clone, Debug, Default)]
pub struct Quote {
    pub symbol: String,
    pub name: String,
    pub price: f64,
    pub prev: f64,
    pub currency: String,
    /// Today's prices, every 5 minutes.
    pub series: Vec<f32>,
    /// Its market is open now (prices still coming).
    pub live: bool,
}

impl Quote {
    pub fn change(&self) -> f64 {
        self.price - self.prev
    }
    pub fn pct(&self) -> f64 {
        if self.prev.abs() > 1e-9 {
            self.change() / self.prev * 100.0
        } else {
            0.0
        }
    }
}

/// Today's prices of `symbols` (Yahoo Finance's chart data: delayed a little, no key).
pub fn fetch_quotes(key: String, symbols: Vec<String>) {
    std::thread::spawn(move || {
        let mut out = vec![];
        let mut err = None;
        for s in symbols.iter().take(8) {
            let url = format!("https://{QUOTES}/v8/finance/chart/{}?range=1d&interval=5m", enc(s));
            match get_json(&url, QUOTES) {
                Ok(v) => {
                    let r = &v["chart"]["result"][0];
                    let m = &r["meta"];
                    let Some(price) = m["regularMarketPrice"].as_f64() else {
                        err = Some(format!("{s}: not found"));
                        continue;
                    };
                    let series: Vec<f32> = r["indicators"]["quote"][0]["close"].as_array().map(|a| a.iter().filter_map(|x| x.as_f64()).map(|x| x as f32).collect()).unwrap_or_default();
                    let name = m["shortName"].as_str().or(m["longName"].as_str()).unwrap_or(s).to_string();
                    let reg = &m["currentTradingPeriod"]["regular"];
                    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
                    let live = matches!((reg["start"].as_i64(), reg["end"].as_i64()), (Some(a), Some(b)) if now >= a && now < b);
                    out.push(Quote {
                        symbol: m["symbol"].as_str().unwrap_or(s).to_string(),
                        name,
                        price,
                        prev: m["chartPreviousClose"].as_f64().or(m["previousClose"].as_f64()).unwrap_or(price),
                        currency: m["currency"].as_str().unwrap_or("").to_string(),
                        series,
                        live,
                    });
                }
                Err(e) => {
                    log::warn!("quote {s}: {e}");
                    err = Some(e);
                }
            }
        }
        let res = if out.is_empty() { Err(err.unwrap_or_else(|| "no symbols".into())) } else { Ok(out) };
        post(Got::Quotes { key, res });
    });
}

// ------------------------------------------------------------------ pictures

const PICTURE_EXT: &[&str] = &["jpg", "jpeg", "png", "bmp", "gif", "tif", "tiff", "webp", "heic", "heif", "jxr", "avif"];

/// The pictures in `dir` (and its folders, `sub`), by path.
pub fn list_photos(id: u32, gen: u64, dir: PathBuf, sub: bool) {
    std::thread::spawn(move || {
        let mut files = vec![];
        let mut todo = vec![(dir, 0)];
        while let Some((d, depth)) = todo.pop() {
            let Ok(rd) = std::fs::read_dir(&d) else { continue };
            for e in rd.flatten() {
                let p = e.path();
                let Ok(ft) = e.file_type() else { continue };
                if ft.is_dir() {
                    let hidden = p.file_name().and_then(|n| n.to_str()).map(|n| n.starts_with('.')).unwrap_or(true);
                    if sub && depth < 6 && !hidden {
                        todo.push((p, depth + 1));
                    }
                } else if p.extension().and_then(|x| x.to_str()).map(|x| PICTURE_EXT.iter().any(|e| x.eq_ignore_ascii_case(e))).unwrap_or(false) {
                    files.push(p);
                }
                if files.len() >= 5000 {
                    break;
                }
            }
        }
        files.sort();
        post(Got::PhotoList { id, gen, files });
    });
}

/// Decode picture `path` turned upright (its camera's orientation), at about `px` (w, h)
/// pixels: covering it (`fill`) or fitting in it.
pub fn decode_photo(id: u32, gen: u64, path: PathBuf, px: (u32, u32), fill: bool) {
    std::thread::spawn(move || {
        unsafe {
            let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
        }
        let img = decode(&path, px, fill).map_err(|e| log::warn!("picture {}: {e}", path.display())).ok();
        post(Got::Photo { id, gen, path, img });
    });
}

fn decode(path: &Path, px: (u32, u32), fill: bool) -> windows::core::Result<IconImage> {
    use windows::Win32::Graphics::Imaging::*;
    use windows::Win32::System::Com::*;
    unsafe {
        let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let p = HSTRING::from(path.as_os_str());
        let dec = wic.CreateDecoderFromFilename(PCWSTR(p.as_ptr()), None, windows::Win32::Foundation::GENERIC_READ, WICDecodeMetadataCacheOnDemand)?;
        decode_with(&wic, &dec, px, fill)
    }
}

/// A picture in memory (an album cover), at about `px`, covering it.
pub fn decode_bytes(bytes: &[u8], px: (u32, u32)) -> windows::core::Result<IconImage> {
    use windows::Win32::Graphics::Imaging::*;
    use windows::Win32::System::Com::*;
    unsafe {
        let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let st = wic.CreateStream()?;
        st.InitializeFromMemory(bytes)?;
        let dec = wic.CreateDecoderFromStream(&st, std::ptr::null(), WICDecodeMetadataCacheOnDemand)?;
        decode_with(&wic, &dec, px, true)
    }
}

fn decode_with(wic: &windows::Win32::Graphics::Imaging::IWICImagingFactory, dec: &windows::Win32::Graphics::Imaging::IWICBitmapDecoder, px: (u32, u32), fill: bool) -> windows::core::Result<IconImage> {
    use windows::Win32::Graphics::Imaging::*;
    use windows::Win32::System::Com::*;
    unsafe {
        let frame = dec.GetFrame(0)?;
        let orient = frame
            .GetMetadataQueryReader()
            .ok()
            .and_then(|q| {
                let mut v = StructuredStorage::PROPVARIANT::default();
                q.GetMetadataByName(windows::core::w!("System.Photo.Orientation"), &mut v).ok()?;
                let o = v.Anonymous.Anonymous.Anonymous.uiVal;
                let _ = StructuredStorage::PropVariantClear(&mut v);
                Some(o)
            })
            .unwrap_or(1);
        let (mut w, mut h) = (0u32, 0u32);
        frame.GetSize(&mut w, &mut h)?;
        let turned = matches!(orient, 5..=8);
        let (uw, uh) = if turned { (h, w) } else { (w, h) };
        let k = if fill { (px.0 as f32 / uw as f32).max(px.1 as f32 / uh as f32) } else { (px.0 as f32 / uw as f32).min(px.1 as f32 / uh as f32) }.min(1.0);
        let (sw, sh) = (((w as f32 * k).round() as u32).max(1), ((h as f32 * k).round() as u32).max(1));
        let sc = wic.CreateBitmapScaler()?;
        sc.Initialize(&frame, sw, sh, WICBitmapInterpolationModeHighQualityCubic)?;
        let tr = match orient {
            2 => WICBitmapTransformFlipHorizontal,
            3 => WICBitmapTransformRotate180,
            4 => WICBitmapTransformFlipVertical,
            5 => WICBitmapTransformOptions(WICBitmapTransformRotate90.0 | WICBitmapTransformFlipHorizontal.0),
            6 => WICBitmapTransformRotate90,
            7 => WICBitmapTransformOptions(WICBitmapTransformRotate270.0 | WICBitmapTransformFlipHorizontal.0),
            8 => WICBitmapTransformRotate270,
            _ => WICBitmapTransformRotate0,
        };
        let rot = wic.CreateBitmapFlipRotator()?;
        rot.Initialize(&sc, tr)?;
        let conv = wic.CreateFormatConverter()?;
        conv.Initialize(&rot, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeMedianCut)?;
        let (mut ow, mut oh) = (0u32, 0u32);
        conv.GetSize(&mut ow, &mut oh)?;
        let mut bgra = vec![0u8; ow as usize * oh as usize * 4];
        conv.CopyPixels(std::ptr::null(), ow * 4, &mut bgra)?;
        Ok(IconImage { w: ow, h: oh, bgra })
    }
}

/// The user's Pictures folder.
pub fn pictures_dir() -> PathBuf {
    deskboxes_shell::items::known_folders().into_iter().find(|(n, _)| *n == "pictures").map(|(_, p)| p).unwrap_or_else(|| PathBuf::from(std::env::var("USERPROFILE").unwrap_or_default()).join("Pictures"))
}

/// Open a file as a double-click in Explorer does.
pub fn open_file(p: &Path) {
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    let f = HSTRING::from(p.as_os_str());
    unsafe {
        ShellExecuteW(None, windows::core::w!("open"), PCWSTR(f.as_ptr()), PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL);
    }
}
