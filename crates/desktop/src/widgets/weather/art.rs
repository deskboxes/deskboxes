//! Backgrounds and icons for the weather: a still picture with drops, flakes or lightning over it,
//! each a small picture moving along straight lines. Deskboxes' own come with it (`set.rs`, made by
//! tools/art/weather_set.py); a folder on this PC (%APPDATA%\Deskboxes\weather-art, made by
//! tools/art/weather_art.py) goes before them.

use super::super::data;
use super::{set, sky, Sky};
use crate::app::App;
use deskboxes_core::{Rect, Widget};
use deskboxes_render::{self as r, rgba, Color, Dc};
use serde_json::Value;
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Instant;

/// The backgrounds were made for a picture this large, shown at half of it.
const HALF: f32 = 0.5;
/// How wide that is, and where its left edge is from the card's right one.
const WIDE: f32 = 503.0;
const LEFT: f32 = 419.5;

/// A drop, a flake: which picture, from when to when, where it is and how much of it shows.
struct Drop {
    sprite: usize,
    from: f32,
    to: f32,
    way: Vec<[f32; 3]>,
    shown: Vec<[f32; 2]>,
}

struct Scene {
    fill: Color,
    back: (f32, f32),
    from: f32,
    to: f32,
    drops: Vec<Drop>,
}

pub(in crate::widgets) struct Art {
    /// The folder it is from; none: our own.
    dir: Option<PathBuf>,
    /// On the sheet: x, y, width, height, and where that is from the middle.
    sprites: Vec<[f32; 6]>,
    scenes: HashMap<String, Scene>,
    /// Pictures as large as they are shown (`name`, its width in pixels).
    kept: RefCell<HashMap<(String, u32), Option<r::Bitmap>>>,
}

/// How far a widget's background has played (seconds), and when it was last drawn playing.
#[derive(Default)]
pub(in crate::widgets) struct Played(f32, Option<Instant>);

fn numbers<const N: usize>(v: &Value) -> Option<[f32; N]> {
    let a = v.as_array()?;
    let mut out = [0.0; N];
    for (o, x) in out.iter_mut().zip(a) {
        *o = x.as_f64()? as f32;
    }
    (a.len() >= N && out.iter().all(|x| x.is_finite())).then_some(out)
}

/// `falls`: what falls in more than one scene, by the name a scene gives instead of a list.
fn read_scene(v: &Value, falls: &Value, sprites: usize) -> Option<Scene> {
    let [x, y] = numbers(&v["back"])?;
    let (from, to) = (v["from"].as_f64()? as f32, v["to"].as_f64()? as f32);
    let drops = v["drops"].as_str().map_or(&v["drops"], |name| &falls[name]).as_array()?.iter().filter_map(|d| {
        let drop = Drop {
            sprite: d[0].as_u64()? as usize,
            from: d[1].as_f64()? as f32,
            to: d[2].as_f64()? as f32,
            way: d[3].as_array()?.iter().map(numbers).collect::<Option<_>>()?,
            shown: d[4].as_array()?.iter().map(numbers).collect::<Option<_>>()?,
        };
        (drop.sprite < sprites && !drop.way.is_empty() && !drop.shown.is_empty()).then_some(drop)
    });
    (to > from).then(|| Scene { fill: super::super::gfx::hex(v["fill"].as_str().unwrap_or("")).unwrap_or(rgba(0x2C, 0x3A, 0x63, 1.0)), back: (x, y), from, to, drops: drops.collect() })
}

/// `keys` (time first) at `t`: straight between two, the first before them, the last after.
fn at<const N: usize>(keys: &[[f32; N]], t: f32) -> [f32; N] {
    let i = keys.partition_point(|k| k[0] <= t);
    if i == 0 || i == keys.len() {
        return keys[i.saturating_sub(1)];
    }
    let (a, b) = (&keys[i - 1], &keys[i]);
    let k = (t - a[0]) / (b[0] - a[0]).max(1e-3);
    std::array::from_fn(|n| a[n] + (b[n] - a[n]) * k)
}

impl Art {
    /// (Pictures made for Deskboxes itself show its own: DBX_WEATHER_ART names a folder to try.)
    pub fn load() -> Option<Art> {
        let dir = match std::env::var_os("DBX_WEATHER_ART") {
            Some(d) => Some(PathBuf::from(d)),
            None if cfg!(feature = "settings-art") => None,
            None => std::env::var_os("APPDATA").map(|d| PathBuf::from(d).join("Deskboxes/weather-art")),
        };
        dir.and_then(|d| Self::read(&std::fs::read(d.join("scenes.json")).ok()?, Some(d))).or_else(|| Self::read(set::SCENES, None))
    }

    fn read(scenes: &[u8], dir: Option<PathBuf>) -> Option<Art> {
        let v: Value = serde_json::from_slice(scenes).ok()?;
        let sprites: Vec<[f32; 6]> = v["sprites"].as_array()?.iter().map(numbers).collect::<Option<_>>()?;
        let scenes: HashMap<_, _> = v["scenes"].as_object()?.iter().filter_map(|(k, s)| Some((k.clone(), read_scene(s, &v["falls"], sprites.len())?))).collect();
        log::info!("weather art: {} backgrounds, {}", scenes.len(), dir.as_ref().map_or("our own".into(), |d| d.display().to_string()));
        (!scenes.is_empty()).then(|| Art { dir, sprites, scenes, kept: RefCell::default() })
    }

    /// The file of a picture, by its name in a folder.
    fn bytes(&self, name: &str) -> Option<std::borrow::Cow<'static, [u8]>> {
        match &self.dir {
            Some(d) => std::fs::read(d.join(name)).ok().map(Into::into),
            None => set::PICTURES.iter().find(|(n, _)| *n == name).map(|(_, b)| (*b).into()),
        }
    }

    fn picture(&self, app: &App, name: &str, px: (u32, u32)) -> Option<r::Bitmap> {
        let mut kept = self.kept.borrow_mut();
        // (Two themes' backgrounds and a day's icons; more is from weather that is over.)
        if kept.len() > 60 {
            kept.clear();
        }
        kept.entry((name.to_string(), px.0))
            .or_insert_with(|| {
                let bytes = self.bytes(name)?;
                app.gpu.bitmap(&data::decode_bytes(&bytes, px).ok()?).ok()
            })
            .clone()
    }

    pub fn forget_pictures(&self) {
        self.kept.borrow_mut().clear();
    }
}

/// What the card is filled with: MSN's color for this weather.
pub(super) fn fill(code: u32, day: bool, dark: bool) -> Color {
    let c: u32 = match (sky(code), day, dark) {
        (Sky::Fog, true, true) => 0x3F4A64,
        (Sky::Fog, true, false) => 0xBCCADC,
        (Sky::Fog, false, true) => 0x36354C,
        (Sky::Fog, false, false) => 0xBEC2DD,
        (Sky::Drizzle | Sky::Rain, true, true) => 0x505B7B,
        (Sky::Drizzle | Sky::Rain, true, false) => 0xB8BFDD,
        (Sky::Drizzle | Sky::Rain | Sky::Snow, false, true) => 0x2C385F,
        (Sky::Drizzle | Sky::Rain | Sky::Snow, false, false) => 0xB7C4DA,
        (Sky::Storm, true, true) => 0x383C62,
        (Sky::Storm, true, false) => 0xB4B7D5,
        (Sky::Storm, false, true) => 0x292642,
        (Sky::Storm, false, false) => 0xACAFCD,
        (_, true, true) => 0x2C3A63,
        (_, true, false) => 0xACD1F2,
        (Sky::Clear, false, true) => 0x18275F,
        (Sky::Clear, false, false) => 0xB7C9F0,
        (_, false, true) => 0x242E50,
        (_, false, false) => 0xAFBFDF,
    };
    rgba((c >> 16) as u8, (c >> 8) as u8, c as u8, 1.0)
}

/// MSN's symbol for a weather code of another source.
pub(super) fn symbol_of(code: u32, day: bool) -> String {
    let s = match code {
        0 => "000", 1 => "100", 2 => "200", 3 => "400", 45 | 48 => "600",
        51 | 53 | 55 | 61 => "410", 56 | 57 | 66 | 67 => "603", 63 => "430", 65 | 82 => "430", 77 => "605",
        71 => "412", 73 => "422", 75 => "432", 80 => "310", 81 => "320", 85 => "312", 86 => "322",
        95.. => "440",
        _ => "400",
    };
    format!("{}{s}0", if day { 'd' } else { 'n' })
}

/// The icon of an MSN symbol: by all of it, else by its first four characters.
fn icon_file(symbol: &str) -> Option<&'static str> {
    let s = symbol.trim().to_ascii_lowercase();
    if !s.is_ascii() || s.len() < 4 {
        return None;
    }
    Some(match s.as_str() {
        "d4000" | "n4000" => "feed-AAehyQC",
        "d3000" => "feed-MostlyCloudyDay",
        "n3000" => "feed-MostlyCloudyNight",
        "d4100" | "n4100" => "feed-LightRainV3",
        "n3100" => "feed-N310LightRainShowersV2",
        "n3110" => "feed-N311LightRainSnowShowersV2",
        _ if s.len() == 5 && s.ends_with('1') && s.as_bytes()[2] == b'0' => "WindyV2",
        _ => match &s[..4] {
            "d000" => "SunnyDayV3",
            "d100" => "MostlySunnyDay",
            "d200" => "D200PartlySunnyV2",
            "d210" => "D210LightRainShowersV2",
            "d211" => "D211LightRainSowShowersV2",
            "d212" => "D212LightSnowShowersV2",
            "d220" => "LightRainShowerDay",
            "d221" => "D221RainSnowShowersV2",
            "d222" | "d322" => "SnowShowersDayV2",
            "d240" => "D240TstormsV2",
            "d300" | "d500" => "MostlyCloudyDayV2",
            "d310" => "D310LightRainShowersV2",
            "d311" => "D311LightRainSnowShowersV2",
            "d312" => "LightSnowShowersDay",
            "d320" => "RainShowersDayV2",
            "d321" => "D321RainSnowShowersV2",
            "d340" => "D340TstormsV2",
            "d400" | "n400" => "CloudyV3",
            "d410" | "n410" => "LightRainV3",
            "d411" | "d421" | "d431" | "n411" | "n431" => "RainSnowV2",
            "d412" | "n412" => "LightSnowV2",
            "d420" | "n420" => "HeavyDrizzle",
            "d422" => "Snow",
            "d430" | "n430" => "ModerateRainV2",
            "d432" | "n432" => "HeavySnowV2",
            "d440" | "n440" => "Thunderstorm",
            "d600" | "n600" => "FogV2",
            "d603" | "n603" => "FreezingRainV2",
            "d605" => "IcePelletsV2",
            "d705" | "d905" | "n605" | "n705" | "n905" => "BlowingHailV2",
            "d900" | "d907" => "Haze",
            "n000" => "ClearNightV3",
            "n100" => "MostlyClearNight",
            "n200" | "n500" => "PartlyCloudyNightV2",
            "n210" => "N210LightRainShowersV2",
            "n211" => "N211LightRainSnowShowersV2",
            "n212" => "N212LightSnowShowersV2",
            "n220" => "LightRainShowerNight",
            "n221" => "N221RainSnowShowersV2",
            "n222" => "N222SnowShowersV2",
            "n240" => "N240TstormsV2",
            "n300" => "MostlyCloudyNightV2",
            "n310" => "N310LightRainShowersV2",
            "n311" => "N311LightRainSnowShowersV2",
            "n312" => "LightSnowShowersNight",
            "n320" => "RainShowersNightV2",
            "n321" => "N321RainSnowShowersV2",
            "n322" => "N322SnowShowersV2",
            "n340" => "N340TstormsV2",
            "n421" => "RainSnowShowersNightV2",
            "n422" => "N422SnowV2",
            "n900" | "n907" => "Hazy-Night",
            _ => return None,
        },
    })
}

/// The background's name for a symbol and a weather code.
fn scene_name(symbol: &str, code: u32, day: bool, dark: bool) -> String {
    let stem = symbol.get(1..4).unwrap_or("");
    let name = match (stem, code) {
        ("900" | "907", _) => "haze",
        ("300" | "500", ..=3) => "mostly_cloudy",
        ("400", ..=3) => "cloudy",
        ("200", ..=3) if day => "partly_sunny",
        (_, 0) => if day { "sunny" } else { "clear" },
        (_, 1) => if day { "mostly_sunny" } else { "mostly_clear" },
        (_, 2) => "partly_cloudy",
        (_, 45 | 48) => "fog",
        (_, 51 | 53 | 55 | 61) => "light_rain",
        (_, 56 | 57 | 66 | 67) => "freezing_rain",
        (_, 63) => "rain",
        (_, 65) => "heavy_rain",
        (_, 71 | 77) => "light_snow",
        (_, 73) => "snow",
        (_, 75) => "heavy_snow",
        (_, 80..=82) => "rain_showers",
        (_, 85 | 86) => "snow_showers",
        (_, 95..) => "thunderstorms",
        _ => "cloudy",
    };
    format!("{}{}/{name}", if day { "day" } else { "night" }, if dark { "dark" } else { "light" })
}

impl App {
    pub(in crate::widgets) fn weather_art(&self) -> Option<Rc<Art>> {
        self.wid.weather_art.get_or_init(|| Art::load().map(Rc::new)).clone()
    }

    /// The symbol, code and daylight it shows now.
    fn weather_now(&self, w: &Widget, wx: &data::Weather) -> (String, u32, bool) {
        let (code, day) = Self::sky_of(w, wx);
        let own = wx.symbol.len() >= 4 && w.opt("testSky").is_empty();
        (if own { wx.symbol.clone() } else { symbol_of(code, day) }, code, day)
    }

    /// Whether its background has something that moves.
    pub(in crate::widgets) fn weather_art_moves(&self, w: &Widget) -> bool {
        let (Some(art), Some(wx)) = (self.weather_art(), self.weather_of(w).0) else { return false };
        let (symbol, code, day) = self.weather_now(w, wx);
        art.scenes.get(&scene_name(&symbol, code, day, !self.light)).is_some_and(|s| !s.drops.is_empty())
    }

    /// The card's color and, from the folder, its background. It plays while it is pointed at.
    pub(in crate::widgets) fn paint_weather_art(&self, dc: &Dc, w: &Widget, card: Rect, rad: f32) -> r::R<()> {
        let Some(wx) = self.weather_of(w).0 else { return Ok(()) };
        let (symbol, code, day) = self.weather_now(w, wx);
        let dark = !self.light;
        let name = scene_name(&symbol, code, day, dark);
        let art = self.weather_art();
        let found = art.as_ref().and_then(|a| Some((a, a.scenes.get(&name)?)));
        let base = found.map_or_else(|| fill(code, day, dark), |(_, s)| s.fill);
        r::fill_round(dc, super::super::rf(card), rad, base)?;
        let Some((art, scene)) = found else { return Ok(()) };
        // How far it is, on from where it stopped.
        let mut played = self.wid.weather_played.borrow_mut();
        let p = played.entry(w.id).or_default();
        let now = Instant::now();
        if self.weather_lives(w) {
            p.0 += p.1.replace(now).map_or(0.0, |t| now.duration_since(t).as_secs_f32().min(0.1));
        } else {
            p.1 = None;
        }
        let t = scene.from + (p.0 * 60.0).rem_euclid(scene.to - scene.from);
        drop(played);
        let px = |v: f32| (v * self.scale).round().max(1.0) as u32;
        let (left, top) = (card.right() - 1.0 - LEFT, card.y + 1.0);
        super::super::gfx::round_clipped(dc, &self.gpu.factory, card, rad, || {
            if let Some(b) = art.picture(self, &format!("scenes/{}.png", name.replace('/', "-")), (px(WIDE), px(252.0))) {
                let size = unsafe { b.GetSize() };
                let to = r::rect(left + scene.back.0 * HALF, top + scene.back.1 * HALF, WIDE, WIDE * size.height / size.width.max(1.0));
                // (Fog goes on to its lower edge: no line there on a taller card.)
                super::super::gfx::faded(dc, Rect::new(card.x, top, card.w, 251.0f32.min(card.h)), 90.0, false, card.h > 252.0, || {
                    dc.bitmap(&b, to, None, 1.0);
                    Ok(())
                })?;
            }
            let Some(sheet) = scene.drops.first().and_then(|_| art.picture(self, "sprites.png", (2048, 1))) else { return Ok(()) };
            // (Nothing falls past the picture's own lower edge, or across the forecast.)
            r::push_clip(dc, r::rect(card.x, top, card.w, Self::weather_falls_to(card)));
            for d in scene.drops.iter().filter(|d| (d.from..d.to).contains(&t)) {
                let ([_, x, y], [_, a]) = (at(&d.way, t), at(&d.shown, t));
                let s = &art.sprites[d.sprite];
                if a > 0.0 && s[2] > 0.0 {
                    dc.bitmap(&sheet, r::rect(left + (x + s[4]) * HALF, top + (y + s[5]) * HALF, s[2] * HALF, s[3] * HALF), Some(r::rect(s[0], s[1], s[2], s[3])), (a / 100.0).min(1.0));
                }
            }
            r::pop_clip(dc);
            Ok(())
        })
    }

    /// The color behind the forecast (what falls does not cross it).
    pub(super) fn weather_base(&self, w: &Widget, wx: &data::Weather) -> Color {
        let (symbol, code, day) = self.weather_now(w, wx);
        self.weather_art().and_then(|a| Some(a.scenes.get(&scene_name(&symbol, code, day, !self.light))?.fill)).unwrap_or_else(|| fill(code, day, !self.light))
    }

    /// A forecast icon in a square of `s` around (`cx`, `cy`): from the folder, else our own.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn weather_symbol(&self, dc: &Dc, symbol: &str, code: u32, day: bool, cx: f32, cy: f32, s: f32, look: &super::super::Look) -> r::R<()> {
        let made = if symbol.len() >= 4 { symbol.to_string() } else { symbol_of(code, day) };
        let file = icon_file(&made).or_else(|| icon_file(&symbol_of(code, day)));
        let px = (s * self.scale).round().max(8.0) as u32;
        if let Some(b) = self.weather_art().zip(file).and_then(|(a, f)| a.picture(self, &format!("icons/{f}.png"), (px, px))) {
            r::draw_bitmap(dc, &b, r::rect(cx - s / 2.0, cy - s / 2.0, s, s), 1.0);
            return Ok(());
        }
        self.weather_icon(dc, code, day, cx, cy, s * 1.1, look)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CODES: [u32; 28] = [0, 1, 2, 3, 45, 48, 51, 53, 55, 56, 57, 61, 63, 65, 66, 67, 71, 73, 75, 77, 80, 81, 82, 85, 86, 95, 96, 99];

    #[test]
    fn every_weather_has_an_icon_and_a_background() {
        for code in CODES {
            for day in [true, false] {
                let s = symbol_of(code, day);
                assert!(icon_file(&s).is_some(), "{code} {s}");
                assert!(!scene_name(&s, code, day, true).ends_with('/'));
            }
        }
        assert_eq!((icon_file("d3000"), icon_file("N3000")), (Some("feed-MostlyCloudyDay"), Some("feed-MostlyCloudyNight")));
        assert_eq!((icon_file("n4101"), icon_file("n4001"), icon_file("🔥🔥"), icon_file("d9")), (Some("LightRainV3"), Some("WindyV2"), None, None));
        assert_eq!(scene_name("d3000", 3, true, true), "daydark/mostly_cloudy");
        assert_eq!(scene_name("d4000", 45, true, false), "daylight/fog");
        assert_eq!(scene_name("n2000", 2, false, false), "nightlight/partly_cloudy");
    }

    #[test]
    fn what_moves_goes_straight_between_its_points() {
        let way = [[10.0, 0.0, 100.0], [20.0, 10.0, 200.0], [30.0, 10.0, 0.0]];
        assert_eq!((at(&way, 0.0), at(&way, 15.0)), ([10.0, 0.0, 100.0], [15.0, 5.0, 150.0]));
        assert_eq!((at(&way, 25.0), at(&way, 99.0)), ([25.0, 10.0, 100.0], [30.0, 10.0, 0.0]));
    }

    #[test]
    fn a_damaged_folder_is_none() {
        let v = |s: &str| serde_json::from_str::<Value>(s).unwrap();
        assert!(read_scene(&v(r#"{"back":[0,0],"from":5,"to":5,"drops":[]}"#), &Value::Null, 1).is_none());
        let s = read_scene(&v(r##"{"fill":"#102030","back":[0,-1],"from":0,"to":60,"drops":[[0,0,9,[[0,1,2]],[[0,50]]],[7,0,9,[[0,1,2]],[[0,50]]],[0,0,9,[],[]],["x"]]}"##), &Value::Null, 1).unwrap();
        assert_eq!(s.drops.len(), 1);
        // By name; a name that is not there: nothing to show.
        let (falls, named) = (v(r#"{"rain":[[0,0,9,[[0,1,2]],[[0,50]]]]}"#), |n: &str| v(&format!(r#"{{"back":[0,0],"from":0,"to":60,"drops":"{n}"}}"#)));
        assert_eq!(read_scene(&named("rain"), &falls, 1).unwrap().drops.len(), 1);
        assert!(read_scene(&named("hail"), &falls, 1).is_none());
    }

    #[test]
    fn our_own_set_has_every_weather() {
        let art = Art::read(set::SCENES, None).unwrap();
        for code in CODES {
            for (day, dark) in [(true, true), (true, false), (false, true), (false, false)] {
                let s = symbol_of(code, day);
                let name = scene_name(&s, code, day, dark);
                assert!(art.scenes.contains_key(&name), "{name}");
                assert!(art.bytes(&format!("scenes/{}.png", name.replace('/', "-"))).is_some(), "{name}");
                assert!(art.bytes(&format!("icons/{}.png", icon_file(&s).unwrap())).is_some(), "{s}");
            }
        }
        // (Symbols only MSN gives, too.)
        for a in "dn".chars() {
            for n in 0..1000 {
                if let Some(f) = icon_file(&format!("{a}{n:03}0")) {
                    assert!(art.bytes(&format!("icons/{f}.png")).is_some(), "{f}");
                }
            }
        }
        for f in ["WindyV2", "sprites"] {
            assert!(art.bytes(&if f == "sprites" { "sprites.png".to_string() } else { format!("icons/{f}.png") }).is_some());
        }
        assert!(art.scenes["daydark/rain"].drops.len() > 20 && art.scenes["daydark/sunny"].drops.is_empty());
    }
}
