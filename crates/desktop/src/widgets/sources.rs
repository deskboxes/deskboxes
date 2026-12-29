//! Where the weather and stock widgets get what they show (Settings › Widgets › Data sources):
//! the weather from MSN (the default: what Windows' own taskbar shows, with Open-Meteo asked when
//! MSN does not answer), Open-Meteo, MET Norway or the user's own Open-Meteo server;
//! prices from Twelve Data or Finnhub (each with the user's own free key) or Yahoo Finance.
//! Nothing is asked of a stock source until the user picks one. Requests carry no cookies and
//! are never redirected; a key goes in a header (not the address), to that source's host only.

use super::data::{enc, Day, Details, Hour, Quote, Weather};
use deskboxes_core::{cal, SourceSettings};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

const OPEN_METEO: &str = "https://api.open-meteo.com";
const MET: &str = "api.met.no";
/// MSN's weather is no public service: it can stop answering (then Open-Meteo is asked), and this
/// key can stop working.
const MSN: &str = "api.msn.com";
const MSN_KEY: &str = "UhJ4G66OjyLbn9mXARgajXLiLw6V75sHnfpU60aJBB";
const TWELVE: &str = "api.twelvedata.com";
const FINNHUB: &str = "finnhub.io";

/// Where the weather comes from.
#[derive(Clone, Debug, PartialEq)]
pub enum WeatherFrom {
    /// MSN, and Open-Meteo when that fails.
    Msn,
    /// Open-Meteo, or a server of the user's running it (its address: "https://host[:port][/path]").
    OpenMeteo(String),
    MetNo,
}

impl WeatherFrom {
    pub fn of(s: &SourceSettings) -> Result<WeatherFrom, String> {
        match s.weather.as_str() {
            "metno" => Ok(WeatherFrom::MetNo),
            "custom" => custom_base(&s.weather_url).map(WeatherFrom::OpenMeteo),
            "openmeteo" => Ok(WeatherFrom::OpenMeteo(OPEN_METEO.into())),
            _ => Ok(WeatherFrom::Msn),
        }
    }

    /// What tells one source's weather from another's (part of the weather's key).
    pub fn id(s: &SourceSettings) -> String {
        match s.weather.as_str() {
            "metno" => "metno".into(),
            "openmeteo" => "openmeteo".into(),
            "custom" => format!("custom {}", s.weather_url.trim()),
            _ => String::new(),
        }
    }

    /// How often it is asked (seconds): MET Norway asks for no more than its forecasts change.
    pub fn every(s: &SourceSettings) -> u64 {
        if s.weather == "metno" {
            30 * 60
        } else {
            20 * 60
        }
    }

    /// Safe description for logs (host only for custom servers, never path/credentials).
    pub fn log_name(&self) -> String {
        match self {
            WeatherFrom::Msn => "MSN".into(),
            WeatherFrom::MetNo => "MET Norway".into(),
            WeatherFrom::OpenMeteo(u) if u == OPEN_METEO => "Open-Meteo".into(),
            WeatherFrom::OpenMeteo(u) => format!("Open-Meteo ({})", host_of(u).unwrap_or("custom")),
        }
    }
}

/// An Open-Meteo server's address as the user wrote it, made its base: "https://meteo.example.com/"
/// or ".../v1/forecast" are both "https://meteo.example.com". HTTPS, or HTTP on this PC.
pub fn custom_base(url: &str) -> Result<String, String> {
    let raw = url.trim();
    if raw.chars().any(|c| c.is_whitespace() || c.is_control()) || raw.contains(['?', '#']) {
        return Err("the address must not contain spaces, query or fragment".into());
    }
    let (scheme, rest) = raw.split_once("://").ok_or("the address must start with https://")?;
    let scheme = scheme.to_ascii_lowercase();
    let mut u = format!("{scheme}://{}", rest.trim_end_matches('/'));
    for tail in ["/v1/forecast", "/v1"] {
        if u.to_ascii_lowercase().ends_with(tail) {
            u.truncate(u.len() - tail.len());
        }
    }
    let u = u.trim_end_matches('/').to_string();
    let host = host_of(&u).ok_or("no server address")?;
    let local = host == "127.0.0.1" || host == "::1" || host.eq_ignore_ascii_case("localhost");
    if !(scheme == "https" || (local && scheme == "http")) {
        return Err("the address must start with https://".into());
    }
    Ok(u)
}

/// The host in "https://host:port/path" (supports IPv4, domain names, and bracketed IPv6).
pub fn host_of(url: &str) -> Option<&str> {
    let rest = url.split_once("://")?.1;
    let hp = rest.split(['/', '?', '#']).next()?;
    if hp.is_empty() || hp.contains('@') || hp.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return None;
    }
    if let Some(after_open) = hp.strip_prefix('[') {
        let (addr, tail) = after_open.split_once(']')?;
        if addr.is_empty() {
            return None;
        }
        if !tail.is_empty() {
            let port = tail.strip_prefix(':')?;
            if port.parse::<u16>().ok().filter(|p| *p > 0).is_none() {
                return None;
            }
        }
        return Some(addr);
    }
    let h = match hp.rsplit_once(':') {
        Some((h, port)) => {
            if port.parse::<u16>().ok().filter(|p| *p > 0).is_none() {
                return None;
            }
            h
        }
        None => hp,
    };
    (!h.is_empty()).then_some(h)
}

/// Strip ASCII control characters (including CR/LF) from a user-supplied API key before sending in headers.
pub fn clean_key(k: &str) -> String {
    k.trim().chars().filter(|c| !c.is_control()).collect()
}

/// How a stock source's key is kept in settings.json: encrypted for this Windows user (DPAPI, as
/// the GitHub token), behind this mark. A key without it is from before 0.2.0 beta 5.
const SEALED: &str = "dpapi:";

/// A key as settings.json keeps it ("" stays "").
pub fn seal_key(k: &str) -> String {
    if k.is_empty() || k.starts_with(SEALED) {
        return k.to_string();
    }
    match super::github::dpapi(k.as_bytes(), true) {
        Some(b) => format!("{SEALED}{}", b.iter().map(|x| format!("{x:02x}")).collect::<String>()),
        None => {
            log::warn!("data sources: the key could not be encrypted; it is kept as typed");
            k.to_string()
        }
    }
}

/// The key itself ("" when it can't be read: another Windows user's, or damaged).
pub fn open_key(k: &str) -> String {
    let Some(hex) = k.strip_prefix(SEALED) else { return k.to_string() };
    if hex.len() % 2 != 0 || !hex.is_ascii() {
        return String::new();
    }
    let bytes: Option<Vec<u8>> = (0..hex.len()).step_by(2).map(|i| u8::from_str_radix(&hex[i..i + 2], 16).ok()).collect();
    bytes.and_then(|b| super::github::dpapi(&b, false)).and_then(|b| String::from_utf8(b).ok()).unwrap_or_default()
}

/// Where prices come from. (Not `Debug`: it holds the user's key.)
#[derive(Clone, PartialEq)]
pub enum StocksFrom {
    /// None chosen: nothing is asked.
    Nothing,
    /// Twelve Data with the user's key.
    TwelveData(String),
    /// Finnhub with the user's key (its free plan: prices, no line of the day).
    Finnhub(String),
    Yahoo,
}

impl StocksFrom {
    /// Its name for the log (never its key).
    pub fn name(&self) -> &'static str {
        match self {
            StocksFrom::Nothing => "none",
            StocksFrom::TwelveData(_) => "Twelve Data",
            StocksFrom::Finnhub(_) => "Finnhub",
            StocksFrom::Yahoo => "Yahoo",
        }
    }

    pub fn of(s: &SourceSettings) -> StocksFrom {
        match s.stocks.as_str() {
            "twelvedata" => StocksFrom::TwelveData(clean_key(&open_key(&s.twelvedata_key))),
            "finnhub" => StocksFrom::Finnhub(clean_key(&open_key(&s.finnhub_key))),
            "yahoo" => StocksFrom::Yahoo,
            _ => StocksFrom::Nothing,
        }
    }

    /// It needs a key the user has not given.
    pub fn wants_key(&self) -> bool {
        matches!(self, StocksFrom::TwelveData(k) | StocksFrom::Finnhub(k) if k.is_empty())
    }

    /// Ready to be asked.
    pub fn ready(&self) -> bool {
        *self != StocksFrom::Nothing && !self.wants_key()
    }

    /// How often prices are asked (seconds), any market open (`live`) or not. Twelve Data's free
    /// plan gives 800 a day.
    pub fn every(&self, live: bool) -> u64 {
        match self {
            StocksFrom::TwelveData(_) if live => 10 * 60,
            StocksFrom::TwelveData(_) => 30 * 60,
            _ => 5 * 60,
        }
    }
}

/// The symbols shown until the user writes their own: Yahoo's indexes, or (the others have no
/// indexes on their free plans) the funds that follow them.
pub fn default_symbols(s: &SourceSettings) -> &'static str {
    if s.stocks == "yahoo" {
        "^GSPC,^IXIC,AAPL,MSFT,NVDA"
    } else {
        "SPY,QQQ,AAPL,MSFT,NVDA"
    }
}

/// The key was turned away (HTTP 401), or not given. (A 403 is a symbol the plan does not cover.)
pub fn key_refused(err: &str) -> bool {
    err == "HTTP 401" || err == "no key"
}

// ------------------------------------------------------------------ requests

fn get(url: &str, host: &str, headers: &str) -> Result<Value, String> {
    let b = crate::update::web_get_with(url, &[host], headers)?;
    serde_json::from_slice(&b).map_err(|e| e.to_string())
}

/// Wait until source `src` may be asked again: at most `per_min` requests a minute (Twelve
/// Data's free plan turns away the 9th in a minute).
fn slot(src: &'static str, per_min: usize) {
    static CALLS: Mutex<Vec<(&'static str, Instant)>> = Mutex::new(Vec::new());
    loop {
        let wait = {
            let mut c = CALLS.lock().unwrap_or_else(|e| e.into_inner());
            let now = crate::beat::now();
            c.retain(|(_, t)| now.duration_since(*t) < Duration::from_secs(60));
            let first = c.iter().filter(|(s, _)| *s == src).map(|x| x.1).min();
            if c.iter().filter(|(s, _)| *s == src).count() < per_min {
                c.push((src, now));
                return;
            }
            Duration::from_millis(60_500).saturating_sub(first.map(|t| now.duration_since(t)).unwrap_or_default())
        };
        std::thread::sleep(wait);
    }
}

/// (source, symbol) → (name, currency).
type Names = Mutex<HashMap<(String, String), (String, String)>>;

/// Names (and currencies) of symbols, asked once each while the app runs.
fn names() -> &'static Names {
    static N: std::sync::OnceLock<Names> = std::sync::OnceLock::new();
    N.get_or_init(Default::default)
}

/// A number small enough to be drawn (1e39 is none as an `f32`).
fn small(v: f64) -> Option<f32> {
    Some(v as f32).filter(|v| v.is_finite())
}

pub(super) fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

/// "2026-12-01T15:55:00Z" or "2026-12-01 15:55:00" as milliseconds since 1970 (as if UTC).
fn parse_time(s: &str) -> Option<i64> {
    let (y, mo, d) = cal::parse_date(s.get(..10)?)?;
    let h: i64 = s.get(11..13)?.parse().ok()?;
    let mi: i64 = s.get(14..16)?.parse().ok()?;
    Some(cal::days(y, mo, d) * 86_400_000 + (h * 60 + mi) * 60_000)
}

/// How far zone `tz`'s clocks are from UTC at `utc_ms`; this PC's when it has none.
fn offset(tz: &str, utc_ms: i64) -> i64 {
    if let Some(o) = (!tz.is_empty()).then(|| super::data::zone_offset_ms(tz, utc_ms as f64)).flatten() {
        return o;
    }
    let n = super::data::now_in("");
    let local = n.day() * 86_400_000 + ((n.h * 60 + n.mi) as i64 * 60 + n.s as i64) * 1000 + n.ms as i64;
    // (To the quarter hour: the two clocks were read a moment apart.)
    ((local - now_ms()) as f64 / 900_000.0).round() as i64 * 900_000
}

// ------------------------------------------------------------------ the weather

/// The weather at (`lat`, `lon`) (in °F when `f`), the place's time zone `tz`, its words in `lang`
/// ("en", "pl"); and who gave it.
pub fn weather(from: &WeatherFrom, lat: f64, lon: f64, f: bool, tz: &str, lang: &str) -> Result<(Weather, String), String> {
    if *from != WeatherFrom::Msn {
        return ask(from, lat, lon, f, tz, lang).map(|w| (w, from.log_name()));
    }
    ask(from, lat, lon, f, tz, lang).map(|w| (w, from.log_name())).or_else(|e| {
        log::warn!("weather: MSN: {e}; asking Open-Meteo");
        let next = WeatherFrom::OpenMeteo(OPEN_METEO.into());
        ask(&next, lat, lon, f, tz, lang).map(|w| (w, next.log_name()))
    })
}

fn ask(from: &WeatherFrom, lat: f64, lon: f64, f: bool, tz: &str, lang: &str) -> Result<Weather, String> {
    match from {
        WeatherFrom::Msn => {
            let (units, locale) = (if f { "F" } else { "C" }, if lang == "pl" { "pl-pl" } else { "en-us" });
            let v = get(&format!("https://{MSN}/weather/overview?apikey={MSN_KEY}&lat={lat:.4}&lon={lon:.4}&units={units}&locale={locale}"), MSN, "")?;
            msn(&v, now_ms())
        }
        WeatherFrom::OpenMeteo(base) => open_meteo(base, lat, lon, f),
        WeatherFrom::MetNo => {
            // (MET Norway asks for no more than 4 decimals.)
            let url = format!("https://{MET}/weatherapi/locationforecast/2.0/complete?lat={lat:.4}&lon={lon:.4}");
            let v = get(&url, MET, "")?;
            metno(&v, &|t| offset(tz, t), f)
        }
    }
}

/// Open-Meteo's forecast (its own or a server of the same kind at `base`).
fn open_meteo(base: &str, lat: f64, lon: f64, f: bool) -> Result<Weather, String> {
    let host = host_of(base).ok_or("no server address")?;
    let units = if f { "&temperature_unit=fahrenheit&wind_speed_unit=mph" } else { "" };
    let url = format!(
        "{base}/v1/forecast?latitude={lat:.4}&longitude={lon:.4}&current=temperature_2m,weather_code,is_day,apparent_temperature,relative_humidity_2m,wind_speed_10m,wind_direction_10m\
         &hourly=temperature_2m,weather_code,is_day,precipitation_probability&forecast_hours=24\
         &daily=weather_code,temperature_2m_max,temperature_2m_min,precipitation_probability_max,sunrise,sunset,uv_index_max&forecast_days=7&timezone=auto{units}"
    );
    let v = get(&url, host, "")?;
    open_meteo_parse(&v)
}

fn open_meteo_parse(v: &Value) -> Result<Weather, String> {
    if v["error"].as_bool() == Some(true) {
        return Err(v["reason"].as_str().unwrap_or("error").to_string());
    }
    let c = &v["current"];
    let f32of = |x: &Value| x.as_f64().and_then(small).unwrap_or(0.0);
    let arr = |o: &Value, k: &str| o[k].as_array().cloned().unwrap_or_default();
    let h = &v["hourly"];
    let (ht, htemp, hcode, hday, hrain) = (arr(h, "time"), arr(h, "temperature_2m"), arr(h, "weather_code"), arr(h, "is_day"), arr(h, "precipitation_probability"));
    let hours = (0..ht.len().min(24))
        .map(|i| Hour {
            h: ht[i].as_str().and_then(|s| s.get(11..13)).and_then(|s| s.parse().ok()).filter(|h| *h < 24).unwrap_or(0),
            temp: htemp.get(i).map(f32of).unwrap_or(0.0),
            code: hcode.get(i).and_then(|x| x.as_u64()).unwrap_or(0) as u32,
            day: hday.get(i).and_then(|x| x.as_u64()).unwrap_or(1) == 1,
            rain: hrain.get(i).map(f32of).unwrap_or(0.0),
            symbol: String::new(),
        })
        .collect();
    let d = &v["daily"];
    let (dt, dcode, dmax, dmin, drain) = (arr(d, "time"), arr(d, "weather_code"), arr(d, "temperature_2m_max"), arr(d, "temperature_2m_min"), arr(d, "precipitation_probability_max"));
    let days = (0..dt.len().min(7))
        .filter_map(|i| {
            Some(Day {
                date: cal::parse_date(dt[i].as_str()?)?,
                code: dcode.get(i).and_then(|x| x.as_u64()).unwrap_or(0) as u32,
                max: dmax.get(i).map(f32of).unwrap_or(0.0),
                min: dmin.get(i).map(f32of).unwrap_or(0.0),
                rain: drain.get(i).map(f32of).unwrap_or(0.0),
                symbol: String::new(),
            })
        })
        .collect();
    if c.is_null() {
        return Err("no current weather".into());
    }
    let more = Details {
        feels: num(&c["apparent_temperature"]),
        humidity: num(&c["relative_humidity_2m"]),
        wind: num(&c["wind_speed_10m"]),
        wind_from: num(&c["wind_direction_10m"]),
        uv: num(&d["uv_index_max"][0]),
        sunrise: clock(&d["sunrise"][0]),
        sunset: clock(&d["sunset"][0]),
    };
    Ok(Weather { temp: f32of(&c["temperature_2m"]), code: c["weather_code"].as_u64().unwrap_or(0) as u32, day: c["is_day"].as_u64().unwrap_or(1) == 1, text: String::new(), symbol: String::new(), more, hours, days })
}

/// A finite number, if it is one.
fn num(v: &Value) -> Option<f32> {
    v.as_f64().and_then(small)
}

/// The wall clock of a time written there ("2026-12-23T07:43…", whatever zone follows), in
/// minutes after midnight.
fn clock(v: &Value) -> Option<u32> {
    let s = v.as_str()?;
    let (h, m) = (s.get(11..13)?.parse::<u32>().ok()?, s.get(14..16)?.parse::<u32>().ok()?);
    (h < 24 && m < 60).then_some(h * 60 + m)
}

/// MSN's symbol ("d4100") as a WMO weather code. After day or night: how much cloud (0…4), how
/// hard it falls (0…4), as what (0 rain, 1 both, 2 snow), windy or not. `words`: what MSN calls it
/// (English or Polish), for what the symbol does not tell apart.
fn msn_code(symbol: &str, words: &str) -> u32 {
    let w = words.to_lowercase();
    let has = |any: &[&str]| any.iter().any(|k| w.contains(k));
    if has(&["thunder", "t-storm", "burz"]) {
        return if has(&["hail", "grad"]) { 96 } else { 95 };
    }
    if has(&["freezing drizzle"]) {
        return 56;
    }
    if has(&["freezing", "ice pellets", "marzn"]) {
        return 66;
    }
    if has(&["fog", "mist", "haz", "smoke", "mgł", "mgl", "zamglen", "dym"]) {
        return 45;
    }
    let d = |i: usize| symbol.as_bytes().get(i).filter(|c| c.is_ascii_digit()).map_or(0, |c| c - b'0');
    let (cloud, rate, kind) = (d(1), d(2), d(3));
    // (Showers fall from a sky that is not closed.)
    let showers = cloud < 4;
    match (rate, kind) {
        (0, _) => match cloud {
            0 => 0,
            1 => 1,
            2 => 2,
            _ => 3,
        },
        (4.., _) => 95,
        (r, 2) if showers => if r >= 3 { 86 } else { 85 },
        (1, 2) => 71,
        (2, 2) => 73,
        (_, 2) => 75,
        (r, 1) => if r >= 3 { 67 } else { 66 },
        (1, _) if showers => 80,
        (2, _) if showers => 81,
        (_, _) if showers => 82,
        (1, _) => 61,
        (2, _) => 63,
        _ => 65,
    }
}

/// The hour it is where `valid` is the time ("2026-12-29T14:00:00-05:00"), if that is the hour after it. `now`: UTC, ms.
fn hour_before(valid: &str, now: i64) -> Option<u32> {
    let (y, m, d) = cal::parse_date(valid.get(..10)?)?;
    let first = cal::days(y, m, d) * 24 + valid.get(11..13)?.parse::<i64>().ok()?;
    let zone = valid.get(19..)?;
    let off = match zone.get(..1)? {
        "Z" => 0,
        s => (zone.get(1..3)?.parse::<i64>().ok()? * 60 + zone.get(4..6)?.parse::<i64>().ok()?) * if s == "-" { -1 } else { 1 },
    };
    let here = (now / 60_000 + off).div_euclid(60);
    (first == here + 1).then(|| here.rem_euclid(24) as u32)
}

/// MSN's overview as the widget's weather. `now`: UTC, ms.
pub fn msn(v: &Value, now: i64) -> Result<Weather, String> {
    let w = &v["value"][0]["responses"][0]["weather"][0];
    let c = &w["current"];
    let (temp, symbol) = (num(&c["temp"]).ok_or("no current weather")?, c["symbol"].as_str().unwrap_or(""));
    // ("Cloudy/Wind": how windy it is has its own place.)
    let words = |x: &Value| x["cap"].as_str().unwrap_or("").split('/').next().unwrap_or("").trim().to_string();
    let list = w["forecast"]["days"].as_array().ok_or("no forecast")?;
    let chance = |x: &Value| num(&x["precip"]).unwrap_or(0.0).clamp(0.0, 100.0);
    let mut hours: Vec<Hour> = list
        .iter()
        .flat_map(|d| d["hourly"].as_array().into_iter().flatten())
        .take(24)
        .filter_map(|h| {
            let s = h["symbol"].as_str().unwrap_or("");
            Some(Hour { h: clock(&h["valid"])? / 60, temp: num(&h["temp"])?, code: msn_code(s, &words(h)), day: !s.starts_with('n'), rain: chance(h), symbol: s.to_string() })
        })
        .collect();
    // (Its hours begin with the next one. The others' begin with this one, which the widget calls "Now".)
    if let Some(h) = list.iter().find_map(|d| d["hourly"][0]["valid"].as_str()).and_then(|first| hour_before(first, now)) {
        let rain = hours.first().map_or(0.0, |h| h.rain);
        hours.insert(0, Hour { h, temp, code: msn_code(symbol, &words(c)), day: !symbol.starts_with('n'), rain, symbol: symbol.to_string() });
    }
    let days: Vec<Day> = list
        .iter()
        .take(7)
        .filter_map(|x| {
            let d = &x["daily"];
            // (In the evening today's daytime part can be gone.)
            let part = if d["day"].is_object() { &d["day"] } else { &d["night"] };
            Some(Day {
                date: cal::parse_date(d["valid"].as_str()?.get(..10)?)?,
                code: msn_code(part["symbol"].as_str().or(d["symbol"].as_str()).unwrap_or(""), &words(part)),
                max: num(&d["tempHi"])?,
                min: num(&d["tempLo"])?,
                rain: chance(&d["day"]).max(chance(&d["night"])),
                symbol: part["symbol"].as_str().or(d["symbol"].as_str()).unwrap_or("").to_string(),
            })
        })
        .collect();
    if hours.is_empty() || days.is_empty() {
        return Err("no forecast".into());
    }
    let sun = &list[0]["almanac"];
    let more = Details {
        feels: num(&c["feels"]),
        humidity: num(&c["rh"]),
        wind: num(&c["windSpd"]),
        wind_from: num(&c["windDir"]),
        uv: num(&list[0]["daily"]["uv"]),
        sunrise: clock(&sun["sunrise"]),
        sunset: clock(&sun["sunset"]),
    };
    let text = words(c);
    Ok(Weather { temp, code: msn_code(symbol, &text), day: !symbol.starts_with('n'), text, symbol: symbol.to_string(), more, hours, days })
}

/// MET Norway's symbol ("lightrainshowers_day") as a WMO weather code (what the widget draws).
pub fn met_code(sym: &str) -> u32 {
    let s = sym.split('_').next().unwrap_or(sym);
    if s.contains("thunder") {
        return 95;
    }
    match s {
        "clearsky" => 0,
        "fair" => 1,
        "partlycloudy" => 2,
        "cloudy" => 3,
        "fog" => 45,
        "lightrain" => 61,
        "rain" => 63,
        "heavyrain" => 65,
        "lightsleet" | "sleet" | "lightsleetshowers" | "sleetshowers" => 66,
        "heavysleet" | "heavysleetshowers" => 67,
        "lightsnow" => 71,
        "snow" => 73,
        "heavysnow" => 75,
        "lightrainshowers" => 80,
        "rainshowers" => 81,
        "heavyrainshowers" => 82,
        "lightsnowshowers" | "snowshowers" => 85,
        "heavysnowshowers" => 86,
        _ => 3,
    }
}

/// Day or night by MET Norway's symbol ("_night"), else by the local hour.
fn met_day(sym: &str, local_h: i64) -> bool {
    if sym.ends_with("_night") {
        false
    } else if sym.ends_with("_day") || sym.ends_with("_polartwilight") {
        true
    } else {
        (6..18).contains(&local_h)
    }
}

/// MET Norway's forecast (`locationforecast/2.0/complete`) as the widget's weather: now, the
/// next 24 hours, 7 days. `off(utc_ms)`: the place's clocks' distance from UTC. MET Norway gives
/// temperatures in °C (made °F when `f`) and a chance of rain only for the Nordic countries.
pub fn metno(v: &Value, off: &dyn Fn(i64) -> i64, f: bool) -> Result<Weather, String> {
    let ts = v["properties"]["timeseries"].as_array().ok_or("no forecast")?;
    let deg = |c: f64| (if f { c * 9.0 / 5.0 + 32.0 } else { c }) as f32;
    // (In °F it is a bigger number.)
    let sane = |c: &f64| small(c * 2.0).is_some();
    let sym = |d: &Value| -> Option<String> {
        ["next_1_hours", "next_6_hours", "next_12_hours"].iter().find_map(|k| d[k]["summary"]["symbol_code"].as_str().map(str::to_string))
    };
    struct Step {
        local: i64,
        temp: f64,
        sym: Option<String>,
        hourly: bool,
        six: Option<(f64, f64)>,
        rain: Option<f64>,
    }
    let steps: Vec<Step> = ts
        .iter()
        .filter_map(|t| {
            let utc = parse_time(t["time"].as_str()?)?;
            let d = &t["data"];
            let six = &d["next_6_hours"]["details"];
            let rain = ["next_1_hours", "next_6_hours", "next_12_hours"].iter().filter_map(|k| d[k]["details"]["probability_of_precipitation"].as_f64().filter(sane)).reduce(f64::max);
            Some(Step {
                local: utc + off(utc),
                temp: d["instant"]["details"]["air_temperature"].as_f64().filter(sane)?,
                sym: sym(d),
                hourly: !d["next_1_hours"].is_null(),
                six: six["air_temperature_max"].as_f64().filter(sane).zip(six["air_temperature_min"].as_f64().filter(sane)),
                rain,
            })
        })
        .collect();
    let first = steps.first().ok_or("no forecast")?;
    let hour_of = |local: i64| local.rem_euclid(86_400_000) / 3_600_000;
    let first_sym = first.sym.clone().unwrap_or_default();
    let hours = steps
        .iter()
        .take_while(|s| s.hourly)
        .take(24)
        .map(|s| {
            let sy = s.sym.clone().unwrap_or_default();
            Hour { h: hour_of(s.local) as u32, temp: deg(s.temp), code: met_code(&sy), day: met_day(&sy, hour_of(s.local)), rain: s.rain.unwrap_or(0.0) as f32, symbol: String::new() }
        })
        .collect();
    // The days: their highs and lows from every step of the day (and the 6 hours after each),
    // their weather the worst of the daytime's, as Open-Meteo's daily code is.
    let mut days: Vec<Day> = vec![];
    let mut codes: Vec<(u32, bool)> = vec![];
    for s in &steps {
        let z = s.local.div_euclid(86_400_000);
        let date = cal::date(z);
        if days.last().map(|d| d.date) != Some(date) {
            if days.len() == 7 {
                break;
            }
            if let Some(d) = days.last_mut() {
                d.code = worst(&codes);
            }
            codes.clear();
            days.push(Day { date, code: 0, max: f32::MIN, min: f32::MAX, rain: 0.0, symbol: String::new() });
        }
        let d = days.last_mut().unwrap();
        for t in [Some(s.temp), s.six.map(|x| x.0), s.six.map(|x| x.1)].into_iter().flatten() {
            d.max = d.max.max(deg(t));
            d.min = d.min.min(deg(t));
        }
        d.rain = d.rain.max(s.rain.unwrap_or(0.0) as f32);
        if let Some(sy) = &s.sym {
            codes.push((met_code(sy), (6..=20).contains(&hour_of(s.local))));
        }
    }
    if let Some(d) = days.last_mut() {
        d.code = worst(&codes);
    }
    // (It gives the wind in m/s, no "feels like", and the sun's times in another service.)
    let at = &ts[0]["data"]["instant"]["details"];
    let more = Details {
        humidity: num(&at["relative_humidity"]),
        wind: num(&at["wind_speed"]).map(|w| w * if f { 2.236_94 } else { 3.6 }),
        wind_from: num(&at["wind_from_direction"]),
        uv: ts.iter().take(24).filter_map(|t| num(&t["data"]["instant"]["details"]["ultraviolet_index_clear_sky"])).reduce(f32::max),
        ..Default::default()
    };
    Ok(Weather { temp: deg(first.temp), code: met_code(&first_sym), day: met_day(&first_sym, hour_of(first.local)), text: String::new(), symbol: String::new(), more, hours, days })
}

/// The worst weather of a day's (its daytime's when it has any).
fn worst(codes: &[(u32, bool)]) -> u32 {
    let day = codes.iter().filter(|c| c.1).map(|c| c.0).max();
    day.or(codes.iter().map(|c| c.0).max()).unwrap_or(0)
}

// ------------------------------------------------------------------ prices

/// Today's prices of `symbols` from `from`. `partial` is given the prices as soon as they are
/// in, before what comes later (Twelve Data's official closes and names, asked after the prices,
/// a minute later when its requests for the minute are used up).
pub fn quotes(from: &StocksFrom, symbols: &[String], partial: &mut dyn FnMut(Vec<Quote>)) -> Result<Vec<Quote>, String> {
    match from {
        StocksFrom::Nothing => Err("no source".into()),
        StocksFrom::TwelveData(k) | StocksFrom::Finnhub(k) if k.is_empty() => Err("no key".into()),
        StocksFrom::Yahoo => each(symbols, yahoo),
        StocksFrom::TwelveData(key) => {
            let hdr = format!("Authorization: apikey {key}\r\n");
            let mut dates: HashMap<String, String> = HashMap::new();
            let got = each(symbols, |s| {
                slot("twelvedata", 8);
                let url = format!("https://{TWELVE}/time_series?symbol={}&interval=5min&outputsize=200", enc(s));
                let (q, date) = twelve_series(&get(&url, TWELVE, &hdr)?, s, now_ms(), &|tz, t| offset(tz, t))?;
                dates.insert(q.symbol.clone(), date);
                Ok(q)
            })?;
            // The day's official close before (the last 5-minute price is not it), its own once
            // its market closed, and the name: asked once a day for each symbol, and once more
            // after its market closes.
            let due: Vec<&Quote> = got.iter().filter(|q| td_due(q, &dates[&q.symbol])).collect();
            if !due.is_empty() {
                partial(td_apply(got.clone(), &dates));
                for q in due {
                    slot("twelvedata", 8);
                    let url = format!("https://{TWELVE}/quote?symbol={}", enc(&q.symbol));
                    match get(&url, TWELVE, &hdr).and_then(|v| td_day(&v, &dates[&q.symbol])) {
                        Ok(d) => {
                            if let Ok(mut m) = td_days().lock() {
                                m.insert(q.symbol.clone(), d);
                            }
                        }
                        Err(e) => {
                            log::warn!("quote of {}: {e}", q.symbol);
                            if key_refused(&e) || e.contains("HTTP 429") {
                                break;
                            }
                        }
                    }
                }
            }
            Ok(td_apply(got, &dates))
        }
        StocksFrom::Finnhub(key) => {
            let hdr = format!("X-Finnhub-Token: {key}\r\n");
            let got = each(symbols, |s| {
                slot("finnhub", 50);
                let q = finnhub_quote(&get(&format!("https://{FINNHUB}/api/v1/quote?symbol={}", enc(s)), FINNHUB, &hdr)?, s, now_ms())?;
                if !known(s, "finnhub") {
                    slot("finnhub", 50);
                    // (Funds have no profile on the free plan: empty JSON object on HTTP 200 -> cached;
                    // transient network/429 errors are retried next time.)
                    match get(&format!("https://{FINNHUB}/api/v1/stock/profile2?symbol={}", enc(s)), FINNHUB, &hdr) {
                        Ok(v) => remember(s, "finnhub", v["name"].as_str().unwrap_or(""), v["currency"].as_str().unwrap_or("")),
                        Err(e) => log::warn!("name of {s}: {e}"),
                    }
                }
                Ok(q)
            })?;
            Ok(named(got, "finnhub"))
        }
    }
}

/// Each symbol's quote: those found (an error only when none was, the key's first).
fn each(symbols: &[String], mut one: impl FnMut(&str) -> Result<Quote, String>) -> Result<Vec<Quote>, String> {
    let mut out = vec![];
    let mut err: Option<String> = None;
    for s in symbols.iter().take(8) {
        match one(s) {
            Ok(q) => out.push(q),
            Err(e) => {
                log::warn!("quote {s}: {e}");
                // (A key turned away: no use asking for the rest.)
                if key_refused(&e) {
                    return Err(e);
                }
                err.get_or_insert(e);
            }
        }
    }
    if out.is_empty() {
        Err(err.unwrap_or_else(|| "no symbols".into()))
    } else {
        Ok(out)
    }
}

fn known(sym: &str, src: &str) -> bool {
    names().lock().map(|n| n.contains_key(&(src.to_string(), sym.to_string()))).unwrap_or(false)
}

fn remember(sym: &str, src: &str, name: &str, currency: &str) {
    if let Ok(mut n) = names().lock() {
        n.insert((src.to_string(), sym.to_string()), (name.to_string(), currency.to_string()));
    }
}

fn named(mut qs: Vec<Quote>, src: &str) -> Vec<Quote> {
    if let Ok(n) = names().lock() {
        for q in qs.iter_mut() {
            if let Some((name, cur)) = n.get(&(src.to_string(), q.symbol.clone())) {
                q.name = name.clone();
                if q.currency.is_empty() {
                    q.currency = cur.clone();
                }
            }
        }
    }
    qs
}

/// Twelve Data's `time_series` (5 minutes, newest first) as today's quote: the newest price, the
/// day's prices oldest first, the close of the day before. Open while its newest price is less
/// than 20 minutes old (`off(tz, utc)`: the exchange's clocks' distance from UTC).
pub fn twelve_series(v: &Value, sym: &str, now: i64, off: &dyn Fn(&str, i64) -> i64) -> Result<(Quote, String), String> {
    if v["status"].as_str() == Some("error") {
        return Err(match v["code"].as_u64() {
            Some(401) => "HTTP 401".into(),
            _ => v["message"].as_str().unwrap_or("error").to_string(),
        });
    }
    let vals = v["values"].as_array().filter(|a| !a.is_empty()).ok_or_else(|| format!("{sym}: no prices"))?;
    let close = |x: &Value| x["close"].as_str().and_then(|s| s.parse::<f64>().ok()).filter(|x| x.is_finite());
    let date = |x: &Value| x["datetime"].as_str().and_then(|s| s.get(..10)).unwrap_or("").to_string();
    let today = date(&vals[0]);
    let price = close(&vals[0]).ok_or_else(|| format!("{sym}: no price"))?;
    let mut series: Vec<f32> = vals.iter().take_while(|x| date(x) == today).filter_map(close).filter_map(small).collect();
    series.reverse();
    let prev = vals.iter().find(|x| date(x) != today).and_then(close).or_else(|| vals.iter().take_while(|x| date(x) == today).last().and_then(|x| x["open"].as_str()?.parse::<f64>().ok().filter(|n| n.is_finite()))).unwrap_or(price);
    let m = &v["meta"];
    let tz = m["exchange_timezone"].as_str().unwrap_or("");
    let live = vals[0]["datetime"].as_str().and_then(parse_time).map(|local| now - (local - off(tz, local)) < 20 * 60_000).unwrap_or(false);
    Ok((Quote { symbol: m["symbol"].as_str().unwrap_or(sym).to_string(), name: String::new(), price, prev, currency: m["currency"].as_str().unwrap_or("").to_string(), series, live }, today))
}

/// A symbol's day by Twelve Data's `quote`: asked for the day of the newest 5-minute price.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TdDay {
    /// The newest 5-minute price's day when it was asked, and the quote's own day.
    pub date: String,
    pub quote_date: String,
    /// The official close of the day before, and the day's own once its market closed.
    pub prev: f64,
    pub close: Option<f64>,
    /// Its market was open when it was asked (it is asked again once it closes), and when.
    pub open: bool,
    pub asked: Option<Instant>,
    pub name: String,
    pub currency: String,
}

fn td_days() -> &'static Mutex<HashMap<String, TdDay>> {
    static D: std::sync::OnceLock<Mutex<HashMap<String, TdDay>>> = std::sync::OnceLock::new();
    D.get_or_init(Default::default)
}

/// Twelve Data's `quote` as the day of `date` (the newest 5-minute price's).
pub fn td_day(v: &Value, date: &str) -> Result<TdDay, String> {
    if v["status"].as_str() == Some("error") {
        return Err(match v["code"].as_u64() {
            Some(401) => "HTTP 401".into(),
            _ => v["message"].as_str().unwrap_or("error").to_string(),
        });
    }
    let num = |k: &str| v[k].as_str().and_then(|s| s.parse::<f64>().ok()).or(v[k].as_f64()).filter(|x| x.is_finite());
    let open = v["is_market_open"].as_bool().unwrap_or(false);
    Ok(TdDay {
        date: date.to_string(),
        quote_date: v["datetime"].as_str().and_then(|s| s.get(..10)).unwrap_or("").to_string(),
        prev: num("previous_close").ok_or("no close before")?,
        close: if open { None } else { num("close") },
        open,
        asked: Some(crate::beat::now()),
        name: v["name"].as_str().unwrap_or("").to_string(),
        currency: v["currency"].as_str().unwrap_or("").to_string(),
    })
}

/// Symbol `q`'s day (`date`) is to be asked: not yet, or its market has closed since (at most
/// every 30 minutes, should its prices stop while it is open).
fn td_due(q: &Quote, date: &str) -> bool {
    let m = td_days().lock().unwrap_or_else(|e| e.into_inner());
    match m.get(&q.symbol) {
        Some(d) if d.date == date => d.open && !q.live && d.asked.map(|t| t.elapsed() >= Duration::from_secs(30 * 60)).unwrap_or(true),
        _ => true,
    }
}

/// The quotes with what each one's day says: name and currency, the official close before and
/// (its market closed) the day's own.
pub fn td_apply(mut qs: Vec<Quote>, dates: &HashMap<String, String>) -> Vec<Quote> {
    let m = td_days().lock().unwrap_or_else(|e| e.into_inner());
    for q in qs.iter_mut() {
        let Some(d) = m.get(&q.symbol) else { continue };
        q.name = d.name.clone();
        if q.currency.is_empty() {
            q.currency = d.currency.clone();
        }
        if dates.get(&q.symbol) == Some(&d.date) && d.quote_date == d.date {
            if d.prev > 0.0 {
                q.prev = d.prev;
            }
            if let Some(c) = d.close.filter(|c| *c > 0.0) {
                q.price = c;
            }
        }
    }
    qs
}

/// Finnhub's `quote` (c: price, pc: the close before, t: when, seconds) as today's quote, with
/// no line of the day (not on its free plan). Open while its price is less than 15 minutes old.
pub fn finnhub_quote(v: &Value, sym: &str, now: i64) -> Result<Quote, String> {
    if let Some(e) = v["error"].as_str() {
        return Err(e.to_string());
    }
    let (c, pc) = (v["c"].as_f64().filter(|x| x.is_finite()).unwrap_or(0.0), v["pc"].as_f64().filter(|x| x.is_finite()).unwrap_or(0.0));
    // (A symbol it does not know: all zeros.)
    if c == 0.0 && pc == 0.0 {
        return Err(format!("{sym}: not found"));
    }
    let t = v["t"].as_i64().unwrap_or(0).saturating_mul(1000);
    Ok(Quote { symbol: sym.to_string(), name: String::new(), price: c, prev: if pc > 0.0 { pc } else { c }, currency: String::new(), series: vec![], live: now.saturating_sub(t) < 15 * 60_000 })
}

/// Yahoo Finance's chart data (delayed a little, no key).
fn yahoo(s: &str) -> Result<Quote, String> {
    const QUOTES: &str = "query1.finance.yahoo.com";
    let v = get(&format!("https://{QUOTES}/v8/finance/chart/{}?range=1d&interval=5m", enc(s)), QUOTES, "")?;
    yahoo_parse(&v, s)
}

fn yahoo_parse(v: &Value, s: &str) -> Result<Quote, String> {
    let r = &v["chart"]["result"][0];
    let m = &r["meta"];
    let price = m["regularMarketPrice"].as_f64().filter(|x| x.is_finite()).ok_or_else(|| format!("{s}: not found"))?;
    let series: Vec<f32> = r["indicators"]["quote"][0]["close"]
        .as_array()
        .map(|a| a.iter().filter_map(|x| x.as_f64().and_then(small)).collect())
        .unwrap_or_default();
    let name = m["shortName"].as_str().or(m["longName"].as_str()).unwrap_or(s).to_string();
    let reg = &m["currentTradingPeriod"]["regular"];
    let now = now_ms() / 1000;
    let live = matches!((reg["start"].as_i64(), reg["end"].as_i64()), (Some(a), Some(b)) if now >= a && now < b);
    Ok(Quote {
        symbol: m["symbol"].as_str().unwrap_or(s).to_string(),
        name,
        price,
        prev: m["chartPreviousClose"].as_f64().or(m["previousClose"].as_f64()).filter(|x| x.is_finite()).unwrap_or(price),
        currency: m["currency"].as_str().unwrap_or("").to_string(),
        series,
        live,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn custom_addresses() {
        assert_eq!(custom_base("https://meteo.example.com/").unwrap(), "https://meteo.example.com");
        assert_eq!(custom_base(" https://meteo.example.com/v1/forecast ").unwrap(), "https://meteo.example.com");
        assert_eq!(custom_base("https://x.org/meteo/v1").unwrap(), "https://x.org/meteo");
        assert_eq!(custom_base("http://localhost:8080").unwrap(), "http://localhost:8080");
        assert!(custom_base("http://meteo.example.com").is_err());
        assert!(custom_base("meteo.example.com").is_err());
        assert!(custom_base("").is_err());
        assert_eq!(host_of("https://a.b:8443/x?y"), Some("a.b"));
        assert_eq!(host_of("https://user@evil.com"), None);
    }

    #[test]
    fn sources_from_settings() {
        let mut s = SourceSettings::default();
        assert!(StocksFrom::of(&s) == StocksFrom::Nothing);
        assert!(!StocksFrom::of(&s).ready());
        assert_eq!(WeatherFrom::of(&s).unwrap(), WeatherFrom::Msn);
        s.weather = "openmeteo".into();
        assert_eq!(WeatherFrom::of(&s).unwrap(), WeatherFrom::OpenMeteo(OPEN_METEO.into()));
        assert_ne!(WeatherFrom::id(&s), WeatherFrom::id(&SourceSettings::default()));
        s.stocks = "twelvedata".into();
        assert!(StocksFrom::of(&s).wants_key());
        s.twelvedata_key = " k ".into();
        assert!(StocksFrom::of(&s) == StocksFrom::TwelveData("k".into()));
        assert!(StocksFrom::of(&s).ready());
        s.weather = "custom".into();
        assert!(WeatherFrom::of(&s).is_err());
        assert_ne!(WeatherFrom::id(&s), WeatherFrom::id(&SourceSettings::default()));
        assert_eq!(default_symbols(&s), "SPY,QQQ,AAPL,MSFT,NVDA");
        assert_eq!(s.without_keys().twelvedata_key, "");
    }

    #[test]
    fn msn_symbols() {
        for (symbol, words, code) in [
            ("d0000", "Sunny", 0), ("n1000", "Mostly clear", 1), ("d2000", "Partly sunny", 2), ("d3000", "Mostly cloudy", 3),
            ("n4000", "Cloudy", 3), ("d3100", "Light rain showers", 80), ("d3200", "Rain showers", 81), ("n4100", "Light rain", 61),
            ("d4200", "Rain", 63), ("d4300", "Heavy rain", 65), ("n4110", "Light rain and snow", 66), ("d3120", "Light snow showers", 85),
            ("n4120", "Light snow", 71), ("d4240", "Thunderstorms", 95), ("d4000", "Fog", 45), ("n4000", "Mgła", 45), ("", "", 0),
        ] {
            assert_eq!(msn_code(symbol, words), code, "{symbol} {words}");
        }
    }

    #[test]
    fn msn_overview() {
        let hour = |h: u32, day: u32| json!({ "valid": format!("2026-12-{day}T{h:02}:00:00+01:00"), "temp": h as f64, "symbol": if h < 8 { "n4000" } else { "d4100" }, "cap": "Light rain", "precip": 40.0 });
        let day = |d: u32, part: &str| {
            let mut x = json!({ "hourly": [hour(22, d), hour(23, d)], "daily": { "valid": format!("2026-12-{d}T00:00:00+01:00"), "tempHi": 6.0, "tempLo": 4.0, "uv": 1.0 },
                "almanac": { "sunrise": "2026-12-23T07:43:47+01:00", "sunset": "2026-12-23T15:26:04+01:00" } });
            x["daily"][part] = json!({ "symbol": "d4100", "cap": "Light rain", "precip": 46.0 });
            x
        };
        let v = json!({ "value": [{ "responses": [{ "weather": [{
            "current": { "temp": 5.0, "feels": 3.0, "rh": 87.0, "windSpd": 8.0, "windDir": 256, "symbol": "n4001", "cap": "Cloudy/Wind" },
            "forecast": { "days": [day(23, "night"), day(24, "day")] }
        }] }] }] });
        // (2026-12-23, 22:30 there: its list begins with this hour.)
        const NOW: i64 = 1_798_061_400_000;
        let w = msn(&v, NOW).unwrap();
        assert_eq!((w.temp, w.code, w.day, w.text.as_str()), (5.0, 3, false, "Cloudy"));
        assert_eq!(w.more, Details { feels: Some(3.0), humidity: Some(87.0), wind: Some(8.0), wind_from: Some(256.0), uv: Some(1.0), sunrise: Some(463), sunset: Some(926) });
        assert_eq!((w.hours.len(), w.hours[0].h, w.hours[0].rain), (4, 22, 40.0));
        // At 21:18 the list begins with the hour after: now comes before it.
        let w = msn(&v, NOW - 72 * 60_000).unwrap();
        assert_eq!((w.hours.len(), w.hours[0].h, w.hours[0].temp, w.hours[0].code, w.hours[1].h), (5, 21, 5.0, 3, 22));
        assert_eq!(hour_before("2026-12-24T00:00:00-05:00", NOW + 7 * 3_600_000), Some(23));
        assert_eq!((hour_before("2026-12-23T22:00:00", NOW), hour_before("x", NOW), hour_before("2026-12-23T21:00:00Z", NOW - 3_600_000)), (None, None, Some(20)));
        assert_eq!((w.days.len(), w.days[0].date, w.days[0].rain, w.days[1].code), (2, (2026, 12, 23), 46.0, 61));
        // (An empty answer is a failure: Open-Meteo is asked instead.)
        assert!(msn(&json!({ "value": [] }), NOW).is_err());
        assert!(msn(&json!({ "value": [{ "responses": [{ "weather": [{ "current": { "temp": 5.0 }, "forecast": { "days": [] } }] }] }] }), NOW).is_err());
    }

    #[test]
    fn met_symbols() {
        assert_eq!(met_code("clearsky_night"), 0);
        assert_eq!(met_code("partlycloudy_day"), 2);
        assert_eq!(met_code("lightsnowshowers_polartwilight"), 85);
        assert_eq!(met_code("heavyrainandthunder"), 95);
        assert_eq!(met_code("fog"), 45);
        assert!(!met_day("fair_night", 12));
        assert!(met_day("cloudy", 12));
        assert!(!met_day("cloudy", 22));
    }

    fn step(time: &str, t: f64, sym1: Option<&str>, six: Option<(&str, f64, f64)>) -> Value {
        let mut d = json!({ "instant": { "details": { "air_temperature": t } } });
        if let Some(s) = sym1 {
            d["next_1_hours"] = json!({ "summary": { "symbol_code": s }, "details": { "precipitation_amount": 0.0 } });
        }
        if let Some((s, hi, lo)) = six {
            d["next_6_hours"] = json!({ "summary": { "symbol_code": s }, "details": { "air_temperature_max": hi, "air_temperature_min": lo } });
        }
        json!({ "time": time, "data": d })
    }

    #[test]
    fn met_forecast() {
        let v = json!({ "properties": { "timeseries": [
            step("2026-12-02T22:00:00Z", -2.0, Some("clearsky_night"), Some(("fair_night", -1.0, -4.0))),
            step("2026-12-02T23:00:00Z", -3.0, Some("fog"), None),
            step("2026-12-03T00:00:00Z", -3.5, Some("cloudy"), None),
            step("2026-12-03T12:00:00Z", 1.0, None, Some(("lightsnow", 2.0, 0.5))),
            step("2026-12-04T12:00:00Z", 4.0, None, Some(("rain", 5.0, 3.0))),
        ] } });
        // (An hour ahead of UTC: 22:00Z is 23:00 on the 2nd.)
        let w = metno(&v, &|_| 3_600_000, false).unwrap();
        assert_eq!((w.temp, w.code, w.day), (-2.0, 0, false));
        assert_eq!(w.hours.len(), 3);
        assert_eq!((w.hours[0].h, w.hours[1].h, w.hours[2].h), (23, 0, 1));
        assert_eq!(w.days.len(), 3);
        assert_eq!(w.days[0].date, (2026, 12, 2));
        assert_eq!((w.days[0].max, w.days[0].min), (-1.0, -4.0));
        // (The 3rd: night fog and cloud, a day of light snow: the daytime's worst.)
        assert_eq!(w.days[1].date, (2026, 12, 3));
        assert_eq!(w.days[1].code, 71);
        assert_eq!((w.days[1].max, w.days[1].min), (2.0, -3.5));
        assert_eq!(w.days[2].code, 63);
        let f = metno(&v, &|_| 0, true).unwrap();
        assert!((f.temp - 28.4).abs() < 0.01);
        assert!(metno(&json!({}), &|_| 0, false).is_err());
    }

    #[test]
    fn twelve_data_series() {
        let v = json!({
            "meta": { "symbol": "AAPL", "currency": "USD", "exchange_timezone": "America/New_York" },
            "values": [
                { "datetime": "2026-12-01 15:55:00", "open": "351.4", "close": "351.2" },
                { "datetime": "2026-12-01 15:50:00", "open": "351.2", "close": "351.5" },
                { "datetime": "2026-11-30 15:55:00", "open": "349.0", "close": "349.9" },
            ],
            "status": "ok"
        });
        // New York 5 hours behind; "now" 16:05 there (21:05Z) is 10 minutes after the last price.
        let now = parse_time("2026-12-01 21:05:00").unwrap();
        let (q, date) = twelve_series(&v, "AAPL", now, &|_, _| -5 * 3_600_000).unwrap();
        assert_eq!(date, "2026-12-01");
        assert_eq!((q.price, q.prev, q.currency.as_str()), (351.2, 349.9, "USD"));
        assert_eq!(q.series, vec![351.5, 351.2]);
        assert!(q.live);
        let later = parse_time("2026-12-01 22:00:00").unwrap();
        assert!(!twelve_series(&v, "AAPL", later, &|_, _| -5 * 3_600_000).unwrap().0.live);
        // The official closes from its quote (the day before's; the day's, once its market closed).
        let d = td_day(&json!({ "symbol": "AAPL", "name": "Apple Inc.", "currency": "USD", "datetime": "2026-12-01", "close": "351.19", "previous_close": "354", "is_market_open": false }), "2026-12-01").unwrap();
        assert_eq!((d.prev, d.close, d.open, d.name.as_str()), (354.0, Some(351.19), false, "Apple Inc."));
        td_days().lock().unwrap().insert("AAPL".into(), d);
        let dates: HashMap<String, String> = [("AAPL".to_string(), date.clone())].into();
        assert!(!td_due(&q, &date));
        assert!(td_due(&q, "2026-12-02"));
        let a = td_apply(vec![q.clone()], &dates);
        assert_eq!((a[0].price, a[0].prev, a[0].name.as_str()), (351.19, 354.0, "Apple Inc."));
        // (Another day's quote: only the name.)
        let other: HashMap<String, String> = [("AAPL".to_string(), "2026-12-02".to_string())].into();
        let b = td_apply(vec![q.clone()], &other);
        assert_eq!((b[0].price, b[0].prev, b[0].name.as_str()), (351.2, 349.9, "Apple Inc."));
        let open = td_day(&json!({ "datetime": "2026-12-01", "close": "351.19", "previous_close": "354", "is_market_open": true }), "2026-12-01").unwrap();
        assert_eq!(open.close, None);
        assert!(td_day(&json!({ "status": "error", "message": "x" }), "2026-12-01").is_err());
        let bad = json!({ "code": 401, "message": "**apikey** parameter is incorrect", "status": "error" });
        assert_eq!(twelve_series(&bad, "AAPL", now, &|_, _| 0).unwrap_err(), "HTTP 401");
        let missing = json!({ "code": 404, "message": "symbol not found", "status": "error" });
        assert_eq!(twelve_series(&missing, "XX", now, &|_, _| 0).unwrap_err(), "symbol not found");
    }

    #[test]
    fn finnhub_quotes() {
        let now = 1_764_700_000_000;
        let q = finnhub_quote(&json!({ "c": 101.5, "d": 1.5, "dp": 1.5, "h": 102, "l": 99, "o": 100, "pc": 100.0, "t": now / 1000 - 60 }), "AAPL", now).unwrap();
        assert_eq!((q.price, q.prev, q.live), (101.5, 100.0, true));
        assert!((q.pct() - 1.5).abs() < 1e-9);
        assert!(finnhub_quote(&json!({ "c": 0, "d": null, "pc": 0, "t": 0 }), "XX", now).is_err());
        assert!(finnhub_quote(&json!({ "error": "Invalid API key." }), "AAPL", now).is_err());
    }

    #[test]
    fn each_stops_on_a_refused_key() {
        let mut asked = 0;
        let r = each(&["A".into(), "B".into()], |_| {
            asked += 1;
            Err("HTTP 401".into())
        });
        assert_eq!((r.unwrap_err().as_str(), asked), ("HTTP 401", 1));
        let r = each(&["A".into(), "B".into()], |s| if s == "A" { Err("A: not found".into()) } else { Ok(Quote { symbol: s.into(), ..Default::default() }) });
        assert_eq!(r.unwrap().len(), 1);
    }

    #[test]
    fn fuzz_weather_answers() {
        let om = r#"{"current":{"temperature_2m":3.4,"weather_code":61,"is_day":0},"hourly":{"time":["2026-12-01T15:00","2026-12-01T16:00"],"temperature_2m":[3,null],"weather_code":[61,3],"is_day":[1,0]},"daily":{"time":["2026-12-01","2026-12-02"],"weather_code":[61,3],"temperature_2m_max":[5,6],"temperature_2m_min":[-1,0],"precipitation_probability_max":[80,null]}}"#;
        let met = r#"{"properties":{"timeseries":[{"time":"2026-12-01T23:00:00Z","data":{"instant":{"details":{"air_temperature":-3.1}},"next_1_hours":{"summary":{"symbol_code":"lightrainshowers_night"},"details":{"probability_of_precipitation":30}},"next_6_hours":{"summary":{"symbol_code":"snow"},"details":{"air_temperature_max":2,"air_temperature_min":-5}}}},{"time":"2026-12-02T12:00:00Z","data":{"instant":{"details":{"air_temperature":1}},"next_12_hours":{"summary":{"symbol_code":"fair_day"}}}}]}}"#;
        let msn_ = r#"{"value":[{"responses":[{"weather":[{"current":{"temp":5,"feels":3,"rh":87,"windSpd":8,"windDir":256,"symbol":"n4001","cap":"Cloudy/Wind"},"forecast":{"days":[{"hourly":[{"valid":"2026-12-23T22:00:00+01:00","temp":4,"symbol":"n4000","cap":"Light rain","precip":40}],"daily":{"valid":"2026-12-23T00:00:00+01:00","tempHi":6,"tempLo":4,"uv":1,"night":{"symbol":"d4100","cap":"Light rain","precip":46}},"almanac":{"sunrise":"2026-12-23T07:43:47+01:00","sunset":"2026-12-23T15:26:04+01:00"}}]}}]}]}]}"#;
        deskboxes_fuzz::Fuzz::json("weather_answers").seed(om).seed(met).seed(msn_).seed(r#"{"error":true,"reason":"x"}"#).words(&["9999-12-31T23:59:59Z", "0000-01-01T00:00", "heavysleet_day", "time", "data"]).run(|b| {
            let Ok(v) = serde_json::from_slice::<Value>(b) else { return };
            for w in [msn(&v, 1_798_061_400_000), open_meteo_parse(&v), metno(&v, &|_| 3_600_000, true), metno(&v, &|_| -43_200_000, false)].into_iter().flatten() {
                assert!(w.hours.len() <= 24 && w.days.len() <= 7);
                assert!(w.hours.iter().all(|h| h.h < 24), "an hour past the day's end");
                assert!(w.temp.is_finite() && w.hours.iter().all(|h| h.temp.is_finite()) && w.days.iter().all(|d| d.max.is_finite() && d.min.is_finite() && d.rain.is_finite()), "no temperature");
                }
        });
    }

    #[test]
    fn fuzz_price_answers() {
        let td = r#"{"status":"ok","meta":{"symbol":"AAPL","currency":"USD","exchange_timezone":"America/New_York"},"values":[{"datetime":"2026-12-01 15:55:00","open":"1","close":"231.5"},{"datetime":"2026-12-01 15:50:00","open":"2","close":"230"},{"datetime":"2026-11-30 15:55:00","close":"229"}]}"#;
        let day = r#"{"datetime":"2026-12-01","previous_close":"229.1","close":"231.5","is_market_open":false,"name":"Apple","currency":"USD"}"#;
        let yh = r#"{"chart":{"result":[{"meta":{"symbol":"^GSPC","shortName":"S&P 500","currency":"USD","regularMarketPrice":6000.5,"chartPreviousClose":5990,"currentTradingPeriod":{"regular":{"start":1,"end":2}}},"indicators":{"quote":[{"close":[1,null,3]}]}}]}}"#;
        deskboxes_fuzz::Fuzz::json("price_answers").seed(td).seed(day).seed(yh).seed(r#"{"c":261.7,"pc":259.4,"t":1582641000}"#).words(&["NaN", "inf", "1e400", "Asia/Tokyo", "nowhere"]).run(|b| {
            let Ok(v) = serde_json::from_slice::<Value>(b) else { return };
            let now = 1_790_000_000_000;
            let quotes = [twelve_series(&v, "X", now, &|_, _| -18_000_000).map(|q| q.0), finnhub_quote(&v, "X", now), yahoo_parse(&v, "X")];
            for q in quotes.into_iter().flatten() {
                assert!(q.price.is_finite() && q.prev.is_finite() && q.series.iter().all(|p| p.is_finite()), "{q:?}");
                super::super::stocks::shown(&q);
            }
            let _ = td_day(&v, "2026-12-01").map(|d| assert!(d.prev.is_finite()));
        });
    }

    /// A server's address as typed: the host checked is the one Windows would connect to.
    #[test]
    fn fuzz_server_address() {
        use windows::Win32::Networking::WinHttp::{WinHttpCrackUrl, URL_COMPONENTS};
        let seeds = ["https://meteo.example.com/v1/forecast", "http://localhost:8080", "https://[::1]:8443/x", "https://user@evil.com"];
        seeds.into_iter().fold(deskboxes_fuzz::Fuzz::bytes("server_address"), |f, s| f.seed(s)).words(&["https://", "http://", "localhost", "/v1", "/v1/forecast", "@", ":443", "\\", "[", "]", "%2f", "?", "#"]).max_len(200).run(|b| {
            let s = String::from_utf8_lossy(b);
            clean_key(&open_key(&s));
            let Ok(base) = custom_base(&s) else { return };
                let host = host_of(&base).expect("a host");
            assert!(base.starts_with("https://") || ["localhost", "127.0.0.1", "::1"].iter().any(|h| host.eq_ignore_ascii_case(h)));
            let url: Vec<u16> = format!("{base}/v1/forecast?latitude=1").encode_utf16().collect();
            let mut name = [0u16; 512];
            let mut c = URL_COMPONENTS { dwStructSize: std::mem::size_of::<URL_COMPONENTS>() as u32, lpszHostName: windows::core::PWSTR(name.as_mut_ptr()), dwHostNameLength: 512, ..Default::default() };
            if unsafe { WinHttpCrackUrl(&url, 0, &mut c) }.is_ok() {
                let there = String::from_utf16_lossy(&name[..c.dwHostNameLength as usize]);
                assert_eq!(there.trim_matches(['[', ']']).to_lowercase(), host.trim_matches(['[', ']']).to_lowercase(), "Windows connects elsewhere");
            }
        });
    }
}
