//! What widgets show that comes from elsewhere: the time (here or in another city), the user's
//! date formats, the weather, stock prices and pictures. Web requests and decoding run on
//! threads of their own and come back as `Got` events.

use deskboxes_core::cal;
use deskboxes_core::snapshot::IconImage;
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Foundation::SYSTEMTIME;
use windows::Win32::Globalization::*;

/// A result from a widget's thread.
pub enum Got {
    Places { query: String, list: Vec<Place> },
    Weather { key: String, gen: u64, res: Result<Weather, String> },
    Quotes { key: String, gen: u64, partial: bool, res: Result<Vec<Quote>, String> },
    PhotoList { id: u32, gen: u64, files: Vec<PathBuf> },
    Photo { id: u32, gen: u64, path: PathBuf, px: (u32, u32), fill: bool, img: Option<IconImage> },
    /// What plays now (None: nothing), and its cover when that changed (Some(None): none).
    Media { now: Option<super::media::Playing>, art: Option<Option<IconImage>> },
    /// A song's words, or that there are none, and whether that is all (the lines can come before
    /// the times of the words).
    Lyrics(String, super::media::lyrics::Words, bool),
    /// The internet came back: what failed is asked again.
    Online,
    Ai(super::ai::Response),
    Controls(u64, super::controls::Snapshot),
    Clipboard(u64, super::clip::Snapshot),
    Screentime(u64, super::screentime::Snapshot),
    Github(u64, super::github::Snapshot),
    GithubToken(u64, Option<String>),
}

fn post(g: Got) {
    crate::events::post(crate::events::Ev::Widget(g));
}

pub fn post_widget(g: Got) {
    post(g);
}

/// Windows' hint of the internet coming back (Wi-Fi joined, a cable put in, waking up): weather
/// and prices that could not be fetched are asked again then, not minutes later. Started once,
/// for the process's life.
pub fn watch_network() {
    use std::sync::atomic::{AtomicI32, Ordering};
    use windows::Win32::NetworkManagement::IpHelper::NotifyNetworkConnectivityHintChange;
    use windows::Win32::Networking::WinSock::{NetworkConnectivityLevelHintInternetAccess, NL_NETWORK_CONNECTIVITY_HINT};
    static STARTED: OnceLock<()> = OnceLock::new();
    static LEVEL: AtomicI32 = AtomicI32::new(-1);
    unsafe extern "system" fn hint(_: *const core::ffi::c_void, h: NL_NETWORK_CONNECTIVITY_HINT) {
        let level = h.ConnectivityLevel.0;
        let before = LEVEL.swap(level, Ordering::Relaxed);
        if level == NetworkConnectivityLevelHintInternetAccess.0 && before != level && before != -1 {
            // (Names may not resolve for a moment yet: asked once soon, and once more after.)
            let _ = std::thread::Builder::new().name("dbx-online".into()).spawn(|| {
                std::thread::sleep(std::time::Duration::from_secs(2));
                post(Got::Online);
                std::thread::sleep(std::time::Duration::from_secs(15));
                post(Got::Online);
            });
        }
    }
    STARTED.get_or_init(|| unsafe {
        let mut handle = windows::Win32::Foundation::HANDLE::default();
        let e = NotifyNetworkConnectivityHintChange(Some(hint), None, true, &mut handle);
        if e.0 != 0 {
            log::warn!("network hints: {}", e.0);
        }
    });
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
    #[cfg(all(debug_assertions, feature = "settings-art"))]
    if let Some(n) = art_now(tz) {
        return n;
    }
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

/// Local wall time at a UTC Unix timestamp, in seconds since the Unix epoch.
pub(crate) fn local_epoch(unix: u64) -> Option<u64> {
    use windows::Win32::Foundation::FILETIME;
    use windows::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTimeEx};
    let ticks = unix.checked_add(11_644_473_600)?.checked_mul(10_000_000)?;
    let file = FILETIME { dwLowDateTime: ticks as u32, dwHighDateTime: (ticks >> 32) as u32 };
    let (mut utc, mut local) = (SYSTEMTIME::default(), SYSTEMTIME::default());
    unsafe {
        FileTimeToSystemTime(&file, &mut utc).ok()?;
        SystemTimeToTzSpecificLocalTimeEx(None, &utc, &mut local).ok()?;
    }
    let day = cal::days(local.wYear.into(), local.wMonth.into(), local.wDay.into());
    (day * 86_400 + i64::from(local.wHour) * 3600 + i64::from(local.wMinute) * 60 + i64::from(local.wSecond)).try_into().ok()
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

static TZ_CACHE: OnceLock<Mutex<HashMap<String, (i64, Option<i64>)>>> = OnceLock::new();
/// Whose dates and times: Windows' own region. (Pictures for Settings say theirs.)
#[cfg(not(all(debug_assertions, feature = "settings-art")))]
fn region() -> PCWSTR {
    PCWSTR::null()
}

#[cfg(all(debug_assertions, feature = "settings-art"))]
fn region() -> PCWSTR {
    static NAME: OnceLock<Vec<u16>> = OnceLock::new();
    PCWSTR(NAME.get_or_init(|| std::env::var("DBX_REGION").unwrap_or("en-US".into()).encode_utf16().chain([0]).collect()).as_ptr())
}

static LOCALE_CACHE: OnceLock<Mutex<HashMap<u32, String>>> = OnceLock::new();

pub fn reset_tz() {
    if let Some(m) = TZ_CACHE.get() {
        m.lock().unwrap_or_else(|e| e.into_inner()).clear();
    }
}

pub fn reset_locale() {
    if let Some(m) = LOCALE_CACHE.get() {
        m.lock().unwrap_or_else(|e| e.into_inner()).clear();
    }
}

/// How far zone `tz`'s clocks are from UTC at `utc_ms` (summer time included).
pub fn zone_offset_ms(tz: &str, utc_ms: f64) -> Option<i64> {
    let bucket = (utc_ms as i64).div_euclid(60_000);
    let cache = TZ_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    {
        let g = cache.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(&(b, off)) = g.get(tz) {
            if b == bucket {
                return off;
            }
        }
    }
    let (open, set, get, close) = icu()?;
    let z: Vec<u16> = tz.encode_utf16().collect();
    let res = unsafe {
        let mut st = 0i32;
        // (1: UCAL_GREGORIAN; 15, 16: the zone's and summer time's offsets.)
        let c = open(z.as_ptr(), z.len() as i32, c"en_US".as_ptr() as *const u8, 1, &mut st);
        if c.is_null() || st > 0 {
            if !c.is_null() {
                close(c);
            }
            None
        } else {
            set(c, utc_ms, &mut st);
            let off = get(c, 15, &mut st) as i64 + get(c, 16, &mut st) as i64;
            close(c);
            (st <= 0).then_some(off)
        }
    };
    let mut g = cache.lock().unwrap_or_else(|e| e.into_inner());
    if g.len() >= 64 {
        g.clear();
    }
    g.insert(tz.to_string(), (bucket, res));
    res
}

// ------------------------------------------------------------------ the user's formats

fn locale_info(t: u32) -> String {
    let cache = LOCALE_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some(s) = cache.lock().unwrap_or_else(|e| e.into_inner()).get(&t) {
        return s.clone();
    }
    let mut b = [0u16; 128];
    let n = unsafe { GetLocaleInfoEx(region(), t, Some(&mut b)) };
    let s = String::from_utf16_lossy(&b[..(n.max(1) - 1) as usize]);
    cache.lock().unwrap_or_else(|e| e.into_inner()).insert(t, s.clone());
    s
}

/// `n` written with Windows' date pattern `pat` ("dddd, d MMMM") in the user's language.
pub fn date_text(n: &Now, pat: &str) -> String {
    let st = n.st();
    let p = HSTRING::from(pat);
    let mut b = [0u16; 128];
    let len = unsafe { GetDateFormatEx(region(), ENUM_DATE_FORMATS_FLAGS(0), Some(&st), PCWSTR(p.as_ptr()), Some(&mut b), PCWSTR::null()) };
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

fn get_json(url: &str, host: &str) -> Result<Value, String> {
    let b = crate::update::web_get(url, &[host])?;
    serde_json::from_slice(&b).map_err(|e| e.to_string())
}

/// `s` for a URL's query.
pub(super) fn enc(s: &str) -> String {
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
    /// How likely rain or snow is, %.
    pub rain: f32,
}

#[derive(Clone, Debug, Default)]
pub struct Day {
    pub date: (i32, u32, u32),
    pub code: u32,
    pub max: f32,
    pub min: f32,
    pub rain: f32,
}

/// The rest of what a source says about now (None: it does not say).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Details {
    pub feels: Option<f32>,
    /// %.
    pub humidity: Option<f32>,
    /// km/h, or mph with °F.
    pub wind: Option<f32>,
    /// Where the wind comes from, in degrees (0 = north).
    pub wind_from: Option<f32>,
    /// Today's highest.
    pub uv: Option<f32>,
    /// Minutes after midnight there.
    pub sunrise: Option<u32>,
    pub sunset: Option<u32>,
}

/// The weather at a place: now, the next hours and the next days.
#[derive(Clone, Debug, Default)]
pub struct Weather {
    pub temp: f32,
    pub code: u32,
    pub day: bool,
    /// What the source calls it, in the user's language ("" = named by its code).
    pub text: String,
    pub more: Details,
    pub hours: Vec<Hour>,
    pub days: Vec<Day>,
}

/// The weather at (`lat`, `lon`) (`tz` its time zone) from `from`, in °F (`f`) or °C.
pub fn fetch_weather(key: String, gen: u64, from: super::sources::WeatherFrom, lat: f64, lon: f64, f: bool, tz: String, lang: &'static str) {
    let key_fail = key.clone();
    if std::thread::Builder::new()
        .name("weather-fetch".into())
        .spawn(move || {
            let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| super::sources::weather(&from, lat, lon, f, &tz, lang)))
                .unwrap_or_else(|_| Err("weather fetch panicked".into()));
            match &res {
                Ok((w, by)) => log::info!("weather from {by}: {} hours, {} days", w.hours.len(), w.days.len()),
                Err(e) => log::warn!("weather: {e}"),
            }
            post(Got::Weather { key, gen, res: res.map(|(w, _)| w) });
        })
        .is_err()
    {
        post(Got::Weather { key: key_fail, gen, res: Err("no thread".into()) });
    }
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

/// Today's prices of `symbols` from `from` (the prices first, and again with their names when
/// those come later).
pub fn fetch_quotes(key: String, gen: u64, from: super::sources::StocksFrom, symbols: Vec<String>) {
    let key_fail = key.clone();
    if std::thread::Builder::new()
        .name("quotes-fetch".into())
        .spawn(move || {
            let k = key.clone();
            let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                super::sources::quotes(&from, &symbols, &mut |q| post(Got::Quotes { key: k.clone(), gen, partial: true, res: Ok(q) }))
            }))
            .unwrap_or_else(|_| Err("quotes fetch panicked".into()));
            match &res {
                Ok(q) => log::info!("prices from {}: {} of {} symbols, {} with names, {} with the day's line", from.name(), q.len(), symbols.len(), q.iter().filter(|x| !x.name.is_empty()).count(), q.iter().filter(|x| x.series.len() > 1).count()),
                Err(e) => log::warn!("prices from {}: {e}", from.name()),
            }
            post(Got::Quotes { key, gen, partial: false, res });
        })
        .is_err()
    {
        post(Got::Quotes { key: key_fail, gen, partial: false, res: Err("no thread".into()) });
    }
}

// ------------------------------------------------------------------ pictures

const PICTURE_EXT: &[&str] = &["jpg", "jpeg", "png", "bmp", "gif", "tif", "tiff", "webp", "heic", "heif", "jxr", "avif"];

/// The pictures in `dir` (and its folders, `sub`), by path.
pub fn list_photos(id: u32, gen: u64, dir: PathBuf, sub: bool) {
    std::thread::spawn(move || {
        let mut files = vec![];
        let mut todo = vec![(dir, 0)];
        'directories: while let Some((d, depth)) = todo.pop() {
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
                    break 'directories;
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
    let p_fail = path.clone();
    if std::thread::Builder::new()
        .name("photo-decode".into())
        .spawn(move || {
            let init = unsafe { windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED) };
            let img = decode(&path, px, fill).map_err(|e| log::warn!("picture {}: {e}", path.display())).ok();
            if init.is_ok() {
                unsafe { windows::Win32::System::Com::CoUninitialize() };
            }
            post(Got::Photo { id, gen, path, px, fill, img });
        })
        .is_err()
    {
        post(Got::Photo { id, gen, path: p_fail, px, fill, img: None });
    }
}

/// Whether files ending in `ext` (small letters, no dot) are pictures.
pub fn is_picture(ext: &str) -> bool {
    PICTURE_EXT.contains(&ext)
}

/// Picture `path` turned upright, fitting in `px`, and its own size in pixels.
pub fn decode_fit(path: &Path, px: (u32, u32)) -> windows::core::Result<(IconImage, (u32, u32))> {
    use windows::Win32::Graphics::Imaging::*;
    use windows::Win32::System::Com::*;
    unsafe {
        let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let p = HSTRING::from(path.as_os_str());
        let dec = wic.CreateDecoderFromFilename(PCWSTR(p.as_ptr()), None, windows::Win32::Foundation::GENERIC_READ, WICDecodeMetadataCacheOnDemand)?;
        let (mut w, mut h) = (0u32, 0u32);
        dec.GetFrame(0)?.GetSize(&mut w, &mut h)?;
        let img = decode_with(&wic, &dec, px, false, 4096)?;
        // (Turned: its width is its height.)
        let turned = (img.w > img.h) != (w > h) && w != h;
        Ok((img, if turned { (h, w) } else { (w, h) }))
    }
}

/// A picture in memory, all of it.
pub fn decode_whole(bytes: &[u8]) -> windows::core::Result<IconImage> {
    use windows::Win32::Graphics::Imaging::*;
    use windows::Win32::System::Com::*;
    unsafe {
        let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let st = wic.CreateStream()?;
        st.InitializeFromMemory(bytes)?;
        let dec = wic.CreateDecoderFromStream(&st, std::ptr::null(), WICDecodeMetadataCacheOnDemand)?;
        decode_with(&wic, &dec, (4096, 4096), false, 4096)
    }
}

fn decode(path: &Path, px: (u32, u32), fill: bool) -> windows::core::Result<IconImage> {
    use windows::Win32::Graphics::Imaging::*;
    use windows::Win32::System::Com::*;
    unsafe {
        let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let p = HSTRING::from(path.as_os_str());
        let dec = wic.CreateDecoderFromFilename(PCWSTR(p.as_ptr()), None, windows::Win32::Foundation::GENERIC_READ, WICDecodeMetadataCacheOnDemand)?;
        decode_with(&wic, &dec, px, fill, 2048)
    }
}

/// An app's icon file (an .ico's largest picture, or a .png), at most `px` square.
pub fn decode_icon(path: &Path, px: u32) -> windows::core::Result<IconImage> {
    use windows::Win32::Graphics::Imaging::*;
    use windows::Win32::System::Com::*;
    unsafe {
        let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let p = HSTRING::from(path.as_os_str());
        let dec = wic.CreateDecoderFromFilename(PCWSTR(p.as_ptr()), None, windows::Win32::Foundation::GENERIC_READ, WICDecodeMetadataCacheOnDemand)?;
        let mut best = (0u32, 0u32);
        for i in 0..dec.GetFrameCount()?.min(32) {
            let (mut w, mut h) = (0u32, 0u32);
            dec.GetFrame(i)?.GetSize(&mut w, &mut h)?;
            if w > best.0 && w <= 1024 && h <= 1024 {
                best = (w, i);
            }
        }
        let frame = dec.GetFrame(best.1)?;
        let (mut w, mut h) = (0u32, 0u32);
        frame.GetSize(&mut w, &mut h)?;
        if w == 0 || h == 0 {
            return Err(windows::Win32::Foundation::E_INVALIDARG.into());
        }
        let k = (px as f32 / w.max(h) as f32).min(1.0);
        let (sw, sh) = (((w as f32 * k).round() as u32).max(1), ((h as f32 * k).round() as u32).max(1));
        let sc = wic.CreateBitmapScaler()?;
        sc.Initialize(&frame, sw, sh, WICBitmapInterpolationModeFant)?;
        let conv = wic.CreateFormatConverter()?;
        conv.Initialize(&sc, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeMedianCut)?;
        let mut bgra = vec![0u8; (sw * sh * 4) as usize];
        conv.CopyPixels(std::ptr::null(), sw * 4, &mut bgra)?;
        Ok(IconImage { w: sw, h: sh, bgra })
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
        decode_with(&wic, &dec, px, true, 2048)
    }
}

fn decode_with(wic: &windows::Win32::Graphics::Imaging::IWICImagingFactory, dec: &windows::Win32::Graphics::Imaging::IWICBitmapDecoder, px: (u32, u32), fill: bool, most: u32) -> windows::core::Result<IconImage> {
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
                let o = (v.Anonymous.Anonymous.vt == windows::Win32::System::Variant::VT_UI2)
                    .then(|| v.Anonymous.Anonymous.Anonymous.uiVal);
                let _ = StructuredStorage::PropVariantClear(&mut v);
                o
            })
            .unwrap_or(1);
        let (mut w, mut h) = (0u32, 0u32);
        frame.GetSize(&mut w, &mut h)?;
        if w == 0 || h == 0 {
            return Err(windows::Win32::Foundation::E_INVALIDARG.into());
        }
        let turned = matches!(orient, 5..=8);
        let (uw, uh) = if turned { (h, w) } else { (w, h) };
        let max_edge = most as f32 / w.max(h) as f32;
        let k = if fill { (px.0 as f32 / uw as f32).max(px.1 as f32 / uh as f32) } else { (px.0 as f32 / uw as f32).min(px.1 as f32 / uh as f32) }
            .min(1.0)
            .min(max_edge);
        let (sw, sh) = (((w as f32 * k).round() as u32).clamp(1, most), ((h as f32 * k).round() as u32).clamp(1, most));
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
        let bytes = (ow as usize)
            .checked_mul(oh as usize)
            .and_then(|n| n.checked_mul(4))
            .filter(|&n| n > 0 && n <= 64 << 20)
            .ok_or_else(|| windows::core::Error::from(windows::Win32::Foundation::E_INVALIDARG))?;
        let mut bgra = vec![0u8; bytes];
        conv.CopyPixels(std::ptr::null(), ow * 4, &mut bgra)?;
        Ok(IconImage { w: ow, h: oh, bgra })
    }
}

/// The user's Pictures folder.
pub fn pictures_dir() -> PathBuf {
    // (Asked for on each widget tick: Windows is asked again a minute later at most.)
    static KEPT: Mutex<Option<(std::time::Instant, PathBuf)>> = Mutex::new(None);
    let mut kept = KEPT.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((_, p)) = kept.as_ref().filter(|(at, _)| at.elapsed().as_secs() < 60) {
        return p.clone();
    }
    let p = deskboxes_shell::items::pictures_folder().unwrap_or_else(|| PathBuf::from(std::env::var("USERPROFILE").unwrap_or_default()).join("Pictures"));
    *kept = Some((std::time::Instant::now(), p.clone()));
    p
}

/// Open a file as a double-click in Explorer does.
pub fn open_file(p: &Path) {
    if deskboxes_shell::not_opened(&p.display().to_string()) {
        return;
    }
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    let f = HSTRING::from(p.as_os_str());
    unsafe {
        ShellExecuteW(None, windows::core::w!("open"), PCWSTR(f.as_ptr()), PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL);
    }
}

/// The time in the gallery's pictures (tools/art/gallery.py): seconds after 10:09:36 on 16 October
/// 2026.
#[cfg(all(debug_assertions, feature = "settings-art"))]
pub(super) static ART_NOW: std::sync::Mutex<Option<f64>> = std::sync::Mutex::new(None);

#[cfg(all(debug_assertions, feature = "settings-art"))]
fn art_now(tz: &str) -> Option<Now> {
    let t = (*ART_NOW.lock().ok()?)?;
    let hours = match tz { "Asia/Tokyo" => 7, "America/New_York" => -6, "Europe/London" => -1, _ => 0 };
    let ms = ((10 + hours) * 3600 + 9 * 60 + 36) as i64 * 1000 + (t * 1000.0) as i64;
    let day = 16 + (ms / 86_400_000) as u32;
    let ms = ms % 86_400_000;
    let s = (ms / 1000) as u32;
    Some(Now { y: 2026, mo: 10, d: day, h: s / 3600, mi: s / 60 % 60, s: s % 60, ms: (ms % 1000) as u32 })
}
