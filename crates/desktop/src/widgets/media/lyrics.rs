//! The words of the song that plays, line by line as it goes (a Now playing widget's "Lyrics", on in
//! new ones (`new_widget`); the large one only, the others have no room). LRCLIB (lrclib.net), a free library
//! anyone can read, says when each line of this very recording is sung; lrc.red and NetEase Cloud
//! Music when each word is ("Word by word", `sung.rs`), and the lines when LRCLIB has none or a bad
//! file. Asked once per song by its title, artist and length, and kept in memory only. Words timed
//! for another version of the song (a remix, a radio edit) are shown too, but no line is lit: when
//! it is sung is a guess.

use crate::beat::Gone;
use super::super::data::{enc, post_widget, Got};
use super::super::gfx::{alpha, faded, Face, FADE};
use super::super::{icons, win};
use super::super::{on, size_of, Look, Part};
use super::super::motion::in_view;
use super::super::notes::line_metrics;
use super::sung::{self, Sing, Sung, Word};
use super::{unix_ms, Playing};
use crate::app::App;
use crate::glide::Glide;
use deskboxes_core::{Rect, Widget};
use deskboxes_render as r;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

const HOST: &str = "lrclib.net";
const NETEASE: &str = "music.163.com";
const RED: &str = "lrc.red";
/// How many songs' words are kept (skipping back does not ask again).
const KEPT: usize = 200;
pub(super) const TURN: &str = "lyric";
const TURN_S: f32 = 0.5;
/// To another part of the song: all the way too, a little longer.
const FAR_S: f32 = 0.7;
/// A line lights up, and the one before it dims.
const LIGHT_S: f32 = 0.35;
/// The button back to it comes in, and goes.
const BACK_S: f32 = crate::pace::NORMAL;
/// So long before a line is sung (ms) the words set out to it: it is there in time.
const LEAD: i64 = 250;
/// Each word lights up as it is sung.
const SING: &str = "sing";
/// The way between the view with the words and the one without.
pub(super) const VIEW: &str = "lyrics view";
const VIEW_S: f32 = crate::pace::LARGE;

/// When each line begins (ms), in order; "" where nothing is sung for long.
pub type Line = (i64, String);
pub type Lines = Arc<Vec<Line>>;
/// After the network failed: when it is tried again.
const AGAIN: Duration = Duration::from_secs(60);
/// A pause in the words this long (ms) shows as a note, as every player has it; in a shorter one
/// the last line stays lit.
pub(super) const BREAK: i64 = 4_000;

/// What is known of a song's words.
#[derive(Clone, Debug, PartialEq)]
pub enum Words {
    /// Each word's time known.
    Sung(Sung),
    Lines(Lines),
    /// Another version's, their times stretched to this one's length.
    Loose(Lines),
    None,
    Instrumental,
    /// The library did not answer (then).
    Failed(Instant),
}

impl Words {
    /// The lines, and whether they are only near where they are sung.
    fn sheet(&self) -> Option<(&Lines, bool)> {
        match self {
            Words::Sung(s) => Some((&s.lines, false)),
            Words::Lines(l) => Some((l, false)),
            Words::Loose(l) => Some((l, true)),
            _ => None,
        }
    }

    fn sing(&self, line: usize) -> Option<&Sing> {
        match self {
            Words::Sung(s) => s.sings.get(line),
            _ => None,
        }
    }
}

/// The line lit, and the one it follows as that dims.
#[derive(Default)]
struct Lit {
    was: Option<usize>,
    now: Option<usize>,
    t: Glide,
}

impl Lit {
    fn at(now: Option<usize>) -> Lit {
        Lit { was: None, now, t: Glide::at(1.0) }
    }

    fn turn(&mut self, now: Option<usize>, seconds: f32) {
        (self.was, self.now, self.t) = (self.now, now, Glide::at(0.0));
        self.t.go(1.0, seconds);
    }

    /// How lit `line` is, 0…1.
    fn of(&self, line: usize) -> f32 {
        if self.now == Some(line) {
            self.t.shown()
        } else if self.was == Some(line) {
            1.0 - self.t.shown()
        } else {
            0.0
        }
    }
}

#[derive(Default)]
pub struct Lyrics {
    /// By song (`key`).
    kept: HashMap<String, Words>,
    asking: Option<String>,
    /// The large widget makes room for the words: there are some (while the next song's are looked
    /// for, as it was). What has none, as a video, looks as with Lyrics off.
    open: bool,
    /// A widget showed them the last time too: a change is a motion then.
    seen: bool,
    /// The song that plays, and since when it does here.
    song: Option<(String, Instant)>,
    /// A widget shows them word by word.
    by_word: bool,
    /// The line sung now (of which song), and the word of it.
    at: (String, Option<usize>),
    word: Option<usize>,
    lit: Lit,
    /// Where each widget with the words is in them.
    places: HashMap<u32, Place>,
}

/// Where a widget is in the words. (How far they are scrolled is `wid.scroll`'s, as of any list.)
#[derive(Default)]
struct Place {
    /// How far they are scrolled where the song is.
    live: f32,
    /// Since when the wheel has turned them away from there.
    look: Option<Instant>,
    /// The button back to the line sung now, coming in (1: there).
    back: Glide,
}

/// What a sheet was laid out from, and it.
pub(in crate::widgets) type KeptSheet = ((u64, u32, u32), std::rc::Rc<Sheet>);

/// The lines as laid out in a widget: each one's top and height, and all of them.
pub(in crate::widgets) struct Sheet {
    rows: Vec<(f32, f32)>,
    all: f32,
}

impl Sheet {
    fn new(heights: impl Iterator<Item = f32>) -> Sheet {
        let mut top = MARGIN;
        let rows = heights.map(|h| { let r = (top, h); top += h + GAP; r }).collect();
        Sheet { rows, all: top - GAP + MARGIN }
    }

    /// How far they scroll in a view `h` tall.
    fn furthest(&self, h: f32) -> f32 {
        (self.all - h).max(0.0)
    }

    /// How far they are scrolled with line `i` sung: the first lines go down from the top, then
    /// the one sung stays a little above the middle, and the last go on down to the bottom.
    fn at(&self, i: usize, h: f32) -> f32 {
        self.rows.get(i).map_or(0.0, |(top, tall)| (top + tall / 2.0 - h * 0.44).clamp(0.0, self.furthest(h)))
    }
}

/// How long the words take to where they go, however far it is: all the way there.
fn turn_time(way: f32, moves: bool) -> f32 {
    match way.abs() {
        _ if !moves => 0.0,
        far if far > 90.0 => FAR_S,
        _ => TURN_S,
    }
}

/// How long the wheel's place in the words is kept.
const LOOK: Duration = Duration::from_secs(6);

pub(super) fn wanted(w: &Widget) -> bool {
    w.kind == "media" && on(w, "lyrics", false) && size_of(w) == "l"
}

/// Whether each word lights up as it is sung.
pub(in crate::widgets) fn by_word(w: &Widget) -> bool {
    on(w, "lyricswords", true)
}

/// What a song's words are kept by.
fn key(n: &Playing, by_word: bool) -> String {
    format!("{}{}", n.track_key, if by_word { "|words" } else { "" })
}

/// Which line is sung at `pos` ms (None: before the first).
fn line_at(lines: &[(i64, String)], pos: i64) -> Option<usize> {
    lines.partition_point(|l| l.0 <= pos).checked_sub(1)
}

/// A title as a library knows it: without "(Official Video)" and the like, which video sites add.
fn plain_title(t: &str) -> String {
    const EXTRA: [&str; 9] = ["official", "video", "lyric", "audio", "remaster", "visualizer", "4k", "hd", "teledysk"];
    let mut s = t.to_string();
    for (a, b) in [('(', ')'), ('[', ']')] {
        while let Some((i, j)) = s.rfind(a).and_then(|i| s[i..].find(b).map(|j| (i, i + j))) {
            let inside = s[i..j].to_lowercase();
            if !EXTRA.iter().any(|e| inside.contains(e)) {
                break;
            }
            s.replace_range(i..=j, "");
        }
    }
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if s.is_empty() { t.to_string() } else { s }
}

/// LRC text ("[00:18.83]words") as lines.
fn read(lrc: &str) -> Vec<(i64, String)> {
    let stamp = |s: &str| -> Option<i64> {
        let (m, rest) = s.split_once(':')?;
        let sec: f64 = rest.replace(':', ".").parse().ok()?;
        let min = m.parse::<u32>().ok()? as i64;
        (0.0..60.0).contains(&sec).then(|| min * 60_000 + (sec * 1000.0).round() as i64)
    };
    let mut out = vec![];
    for line in lrc.lines() {
        // (A refrain can have several times before it.)
        let (mut rest, mut times) = (line.trim(), vec![]);
        while let Some((s, after)) = rest.strip_prefix('[').and_then(|x| x.split_once(']')) {
            match stamp(s) {
                Some(t) => times.push(t),
                None => break,
            }
            rest = after.trim_start();
        }
        let text = sung::written(rest.trim());
        out.extend(times.into_iter().map(|t| (t, text.clone())));
    }
    out.sort_by_key(|l| l.0);
    // An empty line only says the one before is over. Kept where the next is far off.
    let next: Vec<i64> = out.iter().skip(1).map(|l| l.0).chain([i64::MAX]).collect();
    let mut i = 0;
    out.retain(|l| {
        let long = next[i] != i64::MAX && next[i] - l.0 >= BREAK;
        i += 1;
        !l.1.is_empty() || long
    });
    // (Before the first words too.)
    if out.first().is_some_and(|l| l.0 >= BREAK && !l.1.is_empty()) {
        out.insert(0, (0, String::new()));
    }
    out
}

/// The song as the library may have it, the likeliest first: (title, artist).
fn guesses(title: &str, artist: &str) -> Vec<(String, String)> {
    let title = plain_title(title);
    // (YouTube's channels: "Some One - Topic", "SomeOneVEVO".)
    let artist = artist.trim().trim_end_matches(" - Topic").trim();
    let artist = match artist.strip_suffix("VEVO") {
        Some(a) => {
            let mut before = ' ';
            a.trim().chars().fold(String::new(), |mut s, c| {
                if c.is_uppercase() && before.is_lowercase() {
                    s.push(' ');
                }
                before = c;
                s.push(c);
                s
            })
        }
        None => artist.to_string(),
    };
    let first = artist.split([',', ';']).next().unwrap_or("").trim().to_string();
    let mut v = vec![(title.clone(), artist.clone())];
    if let Some((a, b)) = title.split_once(" - ") {
        // "Song - Remastered 2011", and a video's "Someone - Song".
        v.push((a.trim().into(), first.clone()));
        v.push((b.trim().into(), a.trim().into()));
    } else if first != artist {
        v.push((title, first));
    }
    v.retain(|(t, a)| !t.is_empty() && !a.is_empty());
    v
}

fn fetch(url: &str) -> Result<Value, String> {
    #[cfg(debug_assertions)]
    if let Some(v) = super::sample::answer(url) {
        return Ok(v);
    }
    let at = |host: &str| url.strip_prefix("https://").is_some_and(|u| u.strip_prefix(host).is_some_and(|u| u.starts_with('/')));
    // (NetEase answers its own pages only.)
    let b = if at(NETEASE) {
        crate::update::web_get_with(url, &[NETEASE], "Referer: https://music.163.com/\r\n")?
    } else {
        crate::update::web_get(url, &[if at(RED) { RED } else { HOST }])?
    };
    // (A file of words is no JSON: as text.)
    if at(RED) && url.ends_with(".ttml") {
        return Ok(Value::String(String::from_utf8_lossy(&b).into_owned()));
    }
    serde_json::from_slice(&b).map_err(|e| e.to_string())
}

/// A name with only what tells songs apart: no brackets, no " - Radio Edit", small letters and digits.
fn bare(s: &str) -> String {
    let mut depth = 0;
    let s: String = s
        .split(" - ")
        .next()
        .unwrap_or("")
        .chars()
        .filter(|c| {
            match c {
                '(' | '[' => depth += 1,
                ')' | ']' => depth -= 1,
                _ => return depth <= 0,
            }
            false
        })
        .collect();
    s.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect()
}

/// Whether what a library found is this song (some version of it), not one with a like name.
fn same_song((title, artist): &(String, String), found_title: &str, found_artist: &str) -> bool {
    let (a, b) = (bare(title), bare(found_title));
    let people = |s: &str| s.split([',', ';', '/', '&']).map(bare).filter(|x| !x.is_empty()).collect::<Vec<_>>();
    let (ours, theirs) = (people(artist), people(found_artist));
    !a.is_empty() && a == b && ours.iter().any(|x| theirs.iter().any(|y| x == y || (x.len() > 3 && y.contains(x.as_str())) || (y.len() > 3 && x.contains(y.as_str()))))
}

/// NetEase puts who wrote and mixed it before the words ("作词 : …").
fn is_credit(line: &str) -> bool {
    line.split_once([':', '：']).is_some_and(|(who, _)| {
        let who = who.trim();
        !who.is_empty() && who.chars().count() <= 12 && who.chars().all(|c| matches!(c, '\u{4E00}'..='\u{9FFF}' | ' ' | '/'))
    })
}

/// Words as (seconds long, lines with times or without).
type Other = (f64, Vec<Line>);

/// Whether a name says the song was slowed down (1) or sped up (-1).
fn speed(name: &str) -> i8 {
    let n = name.to_lowercase();
    let says = |v: &[&str]| v.iter().any(|w| n.contains(w));
    if says(&["slowed", "slow version", "slowed version", "zwolnion", "spowolnion"]) {
        1
    } else if says(&["sped up", "sped-up", "spedup", "speed up", "speed-up", "nightcore", "przyspieszon"]) {
        -1
    } else {
        0
    }
}

/// The song's own name, without which version it is and how fast.
fn plain_name(name: &str) -> String {
    let name = name.split(['(', '[']).next().unwrap_or("").split(" - ").next().unwrap_or("");
    const PACE: [&str; 13] = ["slowed", "slow", "sped", "speed", "spedup", "up", "nightcore", "super", "ultra", "reverb", "version", "+", "&"];
    if speed(name) == 0 {
        return name.trim().into();
    }
    name.split_whitespace().filter(|w| !PACE.contains(&w.to_lowercase().as_str())).collect::<Vec<_>>().join(" ")
}

/// Whether lines are for a recording of `seconds`: none after its end. (Some files are for a longer version than
/// they say.)
fn ends_in(lines: &[Line], seconds: f64) -> bool {
    lines.iter().rfind(|l| !l.1.is_empty()).is_some_and(|l| l.0 as f64 <= (seconds + SAME) * 1000.0)
}

/// A slowed or sped-up song has the times of the recording it was made from, stretched by as much as it is
/// longer or shorter. Best known by another slowed (sped-up) release: that is mostly the same part of the song.
/// Else by the song itself, where that makes it as much slower as such songs are. (One of a part only is shorter
/// than the song though it is slowed: its length does not say by how much.)
fn paced(guesses: &[(String, String)], pace: i8, seconds: i64, seen: &[Value], get: &mut dyn FnMut(&str) -> Result<Value, String>) -> Option<Vec<Line>> {
    let text = |x: &Value, k: &str| x[k].as_str().unwrap_or("").to_string();
    let long = |x: &Value| x["duration"].as_f64().unwrap_or(0.0);
    let ratio = |x: &Value| seconds as f64 / long(x).max(1.0);
    let lines = |x: &Value| x["syncedLyrics"].as_str().map(read).filter(|l| l.len() > 1 && ends_in(l, long(x)));
    let names: Vec<(String, String)> = guesses.iter().map(|(t, a)| (plain_name(t), a.split([',', ';']).next().unwrap_or("").trim().to_string())).filter(|n| !n.0.is_empty() && !n.1.is_empty()).collect();
    let same = |x: &Value| names.iter().any(|n| same_song(n, &plain_name(&text(x, "trackName")), &text(x, "artistName")));
    let stretch = |x: &Value| Some(lines(x)?.into_iter().map(|(t, l)| ((t as f64 * ratio(x)) as i64, l)).collect::<Vec<Line>>());
    let mut asked: Vec<&(String, String)> = vec![];
    for n in &names {
        // (Two at the most.)
        if asked.contains(&n) || asked.len() == 2 {
            continue;
        }
        asked.push(n);
        let Ok(Value::Array(mut v)) = get(&search_url(&(format!("{} {}", n.0, if pace > 0 { "slowed" } else { "sped up" }), n.1.clone()))) else { continue };
        v.retain(|x| (speed(&text(x, "trackName")) == pace || speed(&text(x, "albumName")) == pace) && same(x) && (0.6..=1.7).contains(&ratio(x)));
        v.sort_by(|a, b| (long(a) - seconds as f64).abs().total_cmp(&(long(b) - seconds as f64).abs()));
        if let Some(l) = v.iter().find_map(&stretch) {
            return Some(l);
        }
    }
    let (range, usual) = if pace > 0 { (1.04..=1.7, 1.2) } else { (0.55..=0.97, 0.8) };
    let mut from: Vec<&Value> = seen.iter().filter(|x| speed(&text(x, "trackName")) == 0 && same(x) && range.contains(&ratio(x))).collect();
    from.sort_by(|a, b| (ratio(a) - usual).abs().total_cmp(&(ratio(b) - usual).abs()));
    if let Some(l) = from.into_iter().find_map(&stretch) {
        return Some(l);
    }
    // (By its plain name: "Song (sped up)" finds only itself.)
    let Ok(Value::Array(mut v)) = get(&search_url(names.first()?)) else { return None };
    v.retain(|x| speed(&text(x, "trackName")) == 0 && same(x) && range.contains(&ratio(x)));
    v.sort_by(|a, b| (ratio(a) - usual).abs().total_cmp(&(ratio(b) - usual).abs()));
    v.iter().find_map(stretch)
}

/// Another version's words for a song of `seconds`: the times stretched to it.
fn stretched((theirs, lines): Other, seconds: i64) -> Words {
    let k = if theirs > 0.0 { seconds as f64 / theirs } else { 1.0 };
    Words::Loose(Arc::new(lines.into_iter().filter(|l| !l.1.is_empty()).map(|(t, l)| ((t as f64 * k) as i64, l)).collect()))
}

/// Words without times, spread over the song.
fn spread(plain: &str, seconds: f64) -> Vec<(i64, String)> {
    let lines: Vec<&str> = plain.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    let (from, over) = (seconds * 80.0, seconds * 850.0 / lines.len().max(1) as f64);
    lines.iter().enumerate().map(|(i, l)| ((from + over * i as f64) as i64, l.to_string())).collect()
}

/// The same line again at once: an echo, or half of a line written twice.
fn again(a: &Line, b: &Line) -> bool {
    b.0 - a.0 < 1_200 && bare(&a.1) == bare(&b.1)
}

/// How many lines follow the one before faster than anyone sings it, or say it again at once. Some
/// files have every echo and half line on its own, a fifth of a second apart: words rush by, and
/// stand there twice.
fn rushed(l: &[Line]) -> usize {
    let sung: Vec<&Line> = l.iter().filter(|l| !l.1.is_empty()).collect();
    let fast = |a: &Line, b: &Line| b.0 - a.0 < (a.1.split_whitespace().count() as i64 * 120).max(350);
    sung.windows(2).filter(|p| fast(p[0], p[1]) || again(p[0], p[1])).count()
}

fn good(l: &[Line]) -> bool {
    rushed(l) * 20 <= l.len()
}

/// A line that comes again at once is there once.
fn tidied(mut l: Vec<Line>) -> Vec<Line> {
    l.dedup_by(|b, a| !b.1.is_empty() && again(a, b));
    l
}

/// A recording this much longer or shorter (s) is the same one.
const SAME: f64 = 3.0;

/// What `ask` asks each library first, all at once (they took up to two seconds one after the
/// other); it takes each answer when it comes to it.
fn ahead(title: &str, artist: &str, seconds: i64, words: bool) -> impl FnMut(&str) -> Result<Value, String> {
    let mut asked = std::collections::HashMap::new();
    if let Some(first) = guesses(title, artist).first() {
        let plain = plainest(title, artist).unwrap_or_else(|| first.clone());
        let more = [red_url(&plain, seconds), netease_url(&plain)];
        for url in [this_url(first, seconds), search_url(first)].into_iter().chain(more.into_iter().filter(|_| words)) {
            let of = url.clone();
            if let Ok(t) = std::thread::Builder::new().name("lyrics-ask".into()).spawn(move || fetch(&of)) {
                asked.insert(url, t);
            }
        }
    }
    move |url| match asked.remove(url) {
        Some(t) => t.join().unwrap_or_else(|_| Err("the request broke off".into())),
        None => fetch(url),
    }
}

fn this_url(song: &(String, String), seconds: i64) -> String {
    format!("https://{HOST}/api/get?track_name={}&artist_name={}&duration={seconds}", enc(&song.0), enc(&song.1))
}

fn search_url(song: &(String, String)) -> String {
    format!("https://{HOST}/api/search?track_name={}&artist_name={}", enc(&song.0), enc(&song.1))
}

fn red_url(song: &(String, String), seconds: i64) -> String {
    format!("https://{RED}/api/v1?track={}&artist={}&duration={seconds}", enc(&song.0), enc(&song.1))
}

fn netease_url(song: &(String, String)) -> String {
    format!("https://{NETEASE}/api/search/get?s={}&type=1&limit=10", enc(&format!("{} {}", song.1, song.0)))
}

/// The song by its plainest name: what the two that know the words one by one are asked for.
fn plainest(title: &str, artist: &str) -> Option<(String, String)> {
    let guesses = guesses(title, artist);
    let first = guesses.first()?;
    guesses.iter().min_by_key(|g| g.0.chars().count()).filter(|g| bare(&g.0) == bare(&first.0)).or(Some(first)).cloned()
}

/// Asks for a song's words: `words`: when each word is sung, too. `soon` is told the lines when
/// they are known and only that is still to come.
fn ask(title: &str, artist: &str, seconds: i64, words: bool, get: &mut dyn FnMut(&str) -> Result<Value, String>, soon: &mut dyn FnMut(Words)) -> Result<Words, String> {
    let guesses = guesses(title, artist);
    let Some(first) = guesses.first() else { return Ok(Words::None) };
    let off = |d: f64| (d - seconds as f64).abs();
    let timed = |v: &Value| v["syncedLyrics"].as_str().map(read).filter(|l| l.len() > 1);
    let mut best: Option<Vec<Line>> = None;
    let better = |best: &mut Option<Vec<Line>>, l: Vec<Line>| {
        if best.as_ref().is_none_or(|b| rushed(&l) < rushed(b)) {
            *best = Some(l);
        }
    };
    let done = |best: &Option<Vec<Line>>| best.as_ref().is_some_and(|l| good(l));
    let mut other: Option<Other> = None;
    // Every file for a recording as long.
    let mut near: Vec<Vec<Line>> = vec![];
    let mut failed = None;
    let pace = speed(title);
    let mut seen: Vec<Value> = vec![];
    // ---- LRCLIB: this very recording, else any as long (its words come at the same times); of
    // several files the first that can be sung.
    match get(&this_url(first, seconds)) {
        Ok(v) => match timed(&v).filter(|l| ends_in(l, seconds as f64)) {
            Some(l) => better(&mut best, l),
            None if v["instrumental"].as_bool() == Some(true) => return Ok(Words::Instrumental),
            None => {}
        },
        Err(e) if e.contains("404") => {}
        Err(e) => failed = Some(e),
    }
    for g in guesses.iter() {
        if failed.is_some() || done(&best) {
            break;
        }
        let mut found = match get(&search_url(g)) {
            Ok(Value::Array(v)) => v,
            Ok(_) => vec![],
            Err(e) => {
                failed = Some(e);
                break;
            }
        };
        let long = |x: &Value| x["duration"].as_f64().unwrap_or(0.0);
        // (The nearest in length first; of those as they came.)
        found.sort_by(|a, b| off(long(a)).total_cmp(&off(long(b))));
        near.extend(found.iter().filter(|x| off(long(x)) <= SAME).filter_map(timed));
        for l in found.iter().filter(|x| off(long(x)) <= SAME).filter_map(timed).filter(|l| ends_in(l, seconds as f64)) {
            better(&mut best, l);
            if done(&best) {
                break;
            }
        }
        if best.is_none() && found.iter().any(|x| off(long(x)) <= SAME && x["instrumental"].as_bool() == Some(true)) {
            return Ok(Words::Instrumental);
        }
        if best.is_none() && other.is_none() {
            // The version nearest in length; one with times before one without.
            let same: Vec<&Value> = found.iter().filter(|x| same_song(g, x["trackName"].as_str().unwrap_or(""), x["artistName"].as_str().unwrap_or(""))).collect();
            other = same.iter().filter(|x| long(x) > 0.0).find_map(|x| Some((long(x), timed(x)?))).or_else(|| {
                same.iter().find_map(|x| x["plainLyrics"].as_str().map(|p| spread(p, seconds as f64)).filter(|l| l.len() > 1)).map(|l| (seconds as f64, l))
            });
        }
        if pace != 0 {
            seen.append(&mut found);
        }
    }
    if pace != 0 && best.is_none() && failed.is_none() {
        best = paced(&guesses, pace, seconds, &seen, get);
    }
    // One file in a few is late or early as a whole: it is timed by hand. So as most files of this recording have it.
    if let Some(l) = best.as_mut().filter(|l| good(l)) {
        if near.is_empty() && failed.is_none() {
            near.extend(get(&search_url(first)).ok().as_ref().and_then(Value::as_array).into_iter().flatten().filter(|x| off(x["duration"].as_f64().unwrap_or(0.0)) <= SAME).filter_map(timed));
        }
        let by = most_say(l, &near);
        l.iter_mut().filter(|l| !l.1.is_empty()).for_each(|l| l.0 = (l.0 + by).max(0));
    }
    let known = best.as_deref().filter(|l| good(l));
    let mut second = None;
    // (Words that come later or earlier than the lines: by how much, and how much longer their recording is.)
    let mut apart: Option<(sung::Sung, i64, f64)> = None;
    if words || known.is_none() {
        // ---- The two that know the words one by one, by the song's plainest name.
        if let Some(l) = known {
            soon(Words::Lines(Arc::new(tidied(l.to_vec()))));
        }
        let plain = plainest(title, artist).unwrap_or_else(|| first.clone());
        for (i, from) in [red, netease].into_iter().enumerate() {
            let any = i == 1 && best.is_none() && other.is_none() && second.is_none();
            match from(&plain, seconds, known, words, any, get) {
                Ok(Some((Words::Sung(s), longer))) => {
                    let by = known.and_then(|k| s.later(k)).unwrap_or(0);
                    match apart.take() {
                        // Three have timed it: the one in the middle is right.
                        Some((s, before, _)) => {
                            let mut all = [before, by, 0];
                            all.sort_unstable();
                            return Ok(Words::Sung(if (before - all[1]).abs() > sung::NEAR { s.earlier(before - all[1]) } else { s }));
                        }
                        None if by.abs() <= sung::NEAR => return Ok(Words::Sung(s)),
                        None => apart = Some((s, by, longer)),
                    }
                }
                Ok(w) => second = second.or(w.map(|w| w.0)),
                Err(e) => failed = failed.or(Some(e)),
            }
        }
    }
    // One against one: words are timed with more care than lines, if it is for this very recording.
    if let Some((s, by, longer)) = apart {
        return Ok(Words::Sung(if longer <= 1.0 { s } else { s.earlier(by) }));
    }
    match (best, second, other, failed) {
        (Some(l), _, _, _) if good(&l) => Ok(Words::Lines(Arc::new(tidied(l)))),
        (_, Some(w @ Words::Lines(_)), _, _) => Ok(w),
        (Some(l), _, _, _) => Ok(Words::Lines(Arc::new(tidied(l)))),
        (_, Some(w), _, _) => Ok(w),
        (_, _, Some(o), _) => Ok(stretched(o, seconds)),
        // (Not "none" when one of them was not reached: it is asked again.)
        (_, _, _, Some(e)) => Err(e),
        _ => Ok(Words::None),
    }
}

/// How much later than `lines` most of the files `near` have them (ms; 0: about the same). The same file is
/// often there for several albums: it counts once.
fn most_say(lines: &[Line], near: &[Vec<Line>]) -> i64 {
    let mut all: Vec<&[Line]> = vec![lines];
    for l in near {
        if !all.iter().any(|a| a.iter().map(|l| l.0).eq(l.iter().map(|l| l.0))) {
            all.push(l);
        }
    }
    let mut by: Vec<i64> = all.iter().filter_map(|l| sung::lines_later(l, lines)).collect();
    by.sort_unstable();
    // (Of two in the middle the one nearer to this file.)
    let mid = by.get(by.len().saturating_sub(1) / 2..by.len() / 2 + 1).unwrap_or(&[]);
    mid.iter().copied().min_by_key(|b| b.abs()).filter(|b| b.abs() > sung::NEAR).unwrap_or(0)
}

/// Fewer lines than this are no song's words.
const FEW: usize = 4;

/// A file of words for a recording as long: used if it is the same text as the lines `known`.
fn suits(s: Sung, known: Option<&[Line]>) -> Option<Words> {
    if s.lines.len() <= FEW || s.sings.iter().all(|s| s.words.is_empty()) {
        return None;
    }
    known.is_none_or(|k| s.later(k).is_some()).then_some(Words::Sung(s))
}

/// Whether words come when the lines `known` do. (A song is there several times, a remaster with another start
/// beside the first release: the one that does is looked for.)
fn in_time(w: &Words, known: Option<&[Line]>) -> bool {
    match (w, known) {
        (Words::Sung(s), Some(k)) => s.later(k).is_some_and(|by| by.abs() <= sung::NEAR),
        _ => true,
    }
}

type Get<'a> = &'a mut dyn FnMut(&str) -> Result<Value, String>;

/// lrc.red's words for the song (and its lines, when none are `known`), and how much longer or shorter (s) their
/// recording is.
fn red(song: &(String, String), seconds: i64, known: Option<&[Line]>, words: bool, _any: bool, get: Get) -> Result<Option<(Words, f64)>, String> {
    let v = get(&red_url(song, seconds))?;
    let near: Vec<&Value> = v["results"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|x| x["duration"].as_f64().is_some_and(|d| (d - seconds as f64).abs() <= SAME))
        .filter(|x| same_song(song, x["track_name"].as_str().unwrap_or(""), x["artist_name"].as_str().unwrap_or("")))
        .collect();
    let mut apart = None;
    for kind in ["word", "line"] {
        // (A few requests at the most.)
        for x in near.iter().filter(|x| x["timing_type"] == kind && if kind == "word" { words || known.is_none() } else { known.is_none() }).take(3) {
            let Some(url) = x["lyricsUrl"].as_str().filter(|u| u.starts_with("https://lrc.red/") && u.ends_with(".ttml")) else { continue };
            let longer = (x["duration"].as_f64().unwrap_or(0.0) - seconds as f64).abs();
            let file = get(url)?;
            let s = sung::ttml(file.as_str().unwrap_or(""));
            let lines = Some(s.lines.clone()).filter(|l| known.is_none() && l.len() > FEW);
            match suits(s, known).filter(|_| words) {
                Some(w) if in_time(&w, known) => return Ok(Some((w, longer))),
                Some(w) => apart = apart.or(Some((w, longer))),
                None => {
                    if let Some(l) = lines {
                        return Ok(Some((Words::Lines(l), longer)));
                    }
                }
            }
        }
    }
    Ok(apart)
}

/// NetEase's words for the song: of a recording as long, else (`any`) of another version.
fn netease(song: &(String, String), seconds: i64, known: Option<&[Line]>, words: bool, any: bool, get: Get) -> Result<Option<(Words, f64)>, String> {
    let v = get(&netease_url(song))?;
    let mut found: Vec<(f64, i64)> = v["result"]["songs"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|x| {
            let by = x["artists"].as_array().into_iter().flatten().filter_map(|a| a["name"].as_str()).collect::<Vec<_>>().join("/");
            same_song(song, x["name"].as_str().unwrap_or(""), &by)
        })
        .filter_map(|x| Some((x["duration"].as_f64()? / 1000.0, x["id"].as_i64()?)))
        .collect();
    let off = |d: f64| (d - seconds as f64).abs();
    found.sort_by(|a, b| off(a.0).total_cmp(&off(b.0)));
    let (mut second, mut apart) = (None, None);
    for (long, id) in found.into_iter().filter(|x| any || off(x.0) <= SAME).take(4) {
        let near = off(long) <= SAME;
        let v = get(&format!("https://{NETEASE}/api/song/lyric/v1?id={id}&cp=false&lv=0&yv=0&tv=-1&rv=-1&kv=-1&ytv=-1&yrv=-1"))?;
        if words && near {
            if let Some(w) = suits(sung::netease(v["yrc"]["lyric"].as_str().unwrap_or(""), &is_credit), known) {
                if in_time(&w, known) {
                    return Ok(Some((w, off(long))));
                }
                apart = apart.or(Some((w, off(long))));
            }
        }
        if known.is_some() || second.is_some() {
            continue;
        }
        let text = v["lrc"]["lyric"].as_str().unwrap_or("");
        if text.contains("纯音乐") && near {
            return Ok(Some((Words::Instrumental, off(long))));
        }
        let text: String = text.lines().filter(|l| !is_credit(l.rsplit(']').next().unwrap_or(l))).collect::<Vec<_>>().join("\n");
        let lines = read(&text);
        if lines.len() > FEW {
            second = Some((if near { Words::Lines(Arc::new(tidied(lines))) } else { stretched((long, lines), seconds) }, off(long)));
            if !words {
                break;
            }
        }
    }
    Ok(apart.or(second))
}

impl App {
    /// How far the song is, ms.
    fn song_pos(&self, n: &Playing) -> i64 {
        n.position(unix_ms())
    }

    /// Whether this widget is laid out for the words now.
    pub(in crate::widgets) fn lyrics_open(&self, w: &Widget) -> bool {
        self.wid.media.lyrics.open && wanted(w)
    }

    fn words(&self) -> Option<&Words> {
        let s = &self.wid.media.lyrics;
        s.kept.get(&key(self.wid.media.now.as_ref()?, s.by_word))
    }

    /// Asks for the song's words when a widget shows them, and has those drawn again whose line
    /// changed. Returns when there is something to do again.
    pub(in crate::widgets) fn lyrics_tick(&mut self, now: Instant) -> Option<Instant> {
        // Which widgets show them, whether they move, and whether word by word.
        let mut show = vec![];
        super::super::visit_widget_pages(&self.layout, self.multi_screen(), |w, seen| {
            if seen && wanted(w) {
                show.push((w.clone(), self.moves(w), by_word(w)));
            }
        });
        if show.is_empty() {
            // (Seen again later, they are at the line sung then at once.)
            self.wid.media.lyrics.at = Default::default();
            self.wid.media.lyrics.seen = false;
            return None;
        }
        let n = self.wid.media.now.clone()?;
        let words = show.iter().any(|s| s.2);
        let key = key(&n, words);
        let s = &mut self.wid.media.lyrics;
        s.by_word = words;
        if s.song.as_ref().is_none_or(|(k, _)| *k != n.track_key) {
            s.song = Some((n.track_key.clone(), now));
        }
        // (The network was away: again a minute later.)
        if matches!(s.kept.get(&key), Some(Words::Failed(t)) if now.duration_since(*t) >= AGAIN) {
            s.kept.remove(&key);
        }
        let open = match s.kept.get(&key) {
            Some(w) => w.sheet().is_some() || matches!(w, Words::Failed(_)),
            None => s.open && n.end > 0 && !n.video,
        };
        let was_seen = std::mem::replace(&mut s.seen, true);
        if std::mem::replace(&mut s.open, open) != open {
            for (w, moves, _) in &show {
                self.wid.damage.insert(w.id);
                if was_seen && *moves {
                    self.reply_animation(w.id, VIEW, VIEW_S);
                }
            }
        }
        let s = &mut self.wid.media.lyrics;
        if !s.kept.contains_key(&key) {
            // (One song at a time: skipping through a list asks for where it stops. A new song's
            // length comes a moment after its title.)
            if s.asking.is_none() && n.end > 0 && !n.video && !n.title.is_empty() {
                s.asking = Some(key.clone());
                let (title, artist, seconds) = (n.title.clone(), n.artist.clone(), (n.end + 500) / 1000);
                let made = std::thread::Builder::new().name("lyrics-fetch".into()).spawn(move || {
                    let t = Instant::now();
                    let mut soon = |w: Words| {
                        log::info!("lyrics: the lines ({:.1} s)", t.elapsed().as_secs_f32());
                        post_widget(Got::Lyrics(key.clone(), w, false));
                    };
                    let res = ask(&title, &artist, seconds, words, &mut ahead(&title, &artist, seconds, words), &mut soon).unwrap_or_else(|e| {
                        log::warn!("lyrics: {e}");
                        Words::Failed(crate::beat::now())
                    });
                    let what = match &res {
                        Words::Sung(s) => format!("{} lines, word by word", s.lines.len()),
                        Words::Lines(l) => format!("{} lines", l.len()),
                        Words::Loose(l) => format!("{} lines of another version", l.len()),
                        Words::None => "none for this song".into(),
                        Words::Instrumental => "an instrumental".into(),
                        Words::Failed(_) => "failed".into(),
                    };
                    log::info!("lyrics: {what} ({:.1} s)", t.elapsed().as_secs_f32());
                    post_widget(Got::Lyrics(key, res, true));
                });
                if made.is_err() {
                    s.asking = None;
                }
            }
            return None;
        }
        let kept = s.kept.get(&key).cloned()?;
        let lines = kept.sheet()?.0.clone();
        let pos = self.song_pos(&n);
        let line = line_at(&lines, pos);
        // (The words set out for a line a little before it is sung.)
        let seen = line_at(&lines, if n.playing { pos + LEAD } else { pos }).unwrap_or(0);
        // How far the line sung now is, and when it is over.
        let (word, over) = match line {
            None => (None, None),
            Some(i) if lines[i].1.is_empty() => (None, lines.get(i + 1).map(|l| l.0)),
            Some(i) => {
                let sing = kept.sing(i);
                (sing.and_then(|s| sung::reached(&s.words, pos)).map(|r| r.0), sing.and_then(Sing::over))
            }
        };
        let moves = show.iter().any(|s| s.1);
        let s = &mut self.wid.media.lyrics;
        s.places.retain(|id, _| show.iter().any(|w| w.0.id == *id));
        // (Just here: at the line sung now, at once.)
        let fresh = s.at.0 != key;
        let turned = s.at.1 != line;
        if fresh {
            (s.at, s.lit) = ((key, line), Lit::at(line));
            s.places.clear();
        } else if turned {
            s.at.1 = line;
            s.lit.turn(line, if moves { LIGHT_S } else { 0.0 });
        }
        let word_changed = std::mem::replace(&mut s.word, word) != word;
        let singing = n.playing && over.is_some_and(|o| pos < o);
        let mut back = None::<Instant>;
        let on = self.wid.hover.current.map(|h| h.0);
        for (w, moves, words) in &show {
            let Some(at) = self.lyric_at(w, &kept) else { continue };
            let live = self.lyric_sheet(&kept, at.w, w).at(seen, at.h);
            let s = &mut self.wid.media.lyrics;
            let new = !s.places.contains_key(&w.id);
            let place = s.places.entry(w.id).or_default();
            place.live = live;
            // (Looked around with the wheel, and the pointer gone long enough: back to where the song is.)
            if place.look.is_some() && on == Some(w.id) {
                place.look = Some(now);
            }
            place.look = place.look.filter(|t| now < *t + LOOK);
            back = back.into_iter().chain(place.look.map(|t| t + LOOK)).min();
            let scroll = self.wid.scroll.entry(w.id).or_default();
            let mut seconds = if turned && *moves { LIGHT_S } else { 0.0 };
            let mut changed = fresh || turned || new;
            if new {
                *scroll = Glide::at(live);
            } else if place.look.is_none() && scroll.to() != live {
                let time = turn_time(scroll.shown() - live, *moves);
                scroll.go(live, time);
                (changed, seconds) = (true, seconds.max(time));
            }
            let away = f32::from(u8::from(place.look.is_some() && (scroll.to() - live).abs() > 10.0));
            if place.back.to() != away {
                let time = if *moves { BACK_S } else { 0.0 };
                place.back.go(away, time);
                (changed, seconds) = (true, seconds.max(time));
            }
            if changed || word_changed && *words && !*moves {
                self.wid.damage.insert(w.id);
            }
            if seconds > 0.0 {
                self.reply_animation(w.id, TURN, seconds);
            }
            if singing && *moves && *words {
                self.reply_animation(w.id, SING, (over.unwrap_or(pos) - pos).clamp(0, 3_600_000) as f32 / 1000.0);
            } else {
                self.wid.anims.borrow_mut().remove(&(w.id, SING));
            }
        }
        // The next line, and before it the way there; where nothing glides, each word too.
        let next = lines.get(line.map_or(0, |i| i + 1)).map(|l| l.0);
        let step = show.iter().any(|s| s.2 && !s.1).then(|| line.and_then(|i| kept.sing(i)?.words.iter().map(|w| w.at).find(|t| *t > pos))).flatten();
        let next = next.into_iter().flat_map(|t| [t - LEAD, t]).chain(step).filter(|t| *t > pos).min().filter(|_| n.playing);
        let next = next.map(|t| now + Duration::from_millis((t - pos).clamp(5, 60_000) as u64));
        [next, back].into_iter().flatten().min()
    }

    /// Whether words light up as they are sung: that goes on for as long as the music does.
    pub(crate) fn lyrics_sing(&self) -> bool {
        let now = crate::beat::now();
        self.wid.anims.borrow().iter().any(|((_, what), a)| *what == SING && a.running(now))
    }

    /// The wheel over the words: they stay there for a moment, or until the button brings them back.
    pub(in crate::widgets) fn lyrics_wheel(&mut self, w: &Widget, notches: f32) -> bool {
        let Some(words) = self.words().filter(|_| wanted(w)).cloned() else { return false };
        let Some(at) = self.lyric_at(w, &words) else { return false };
        let most = self.lyric_sheet(&words, at.w, w).furthest(at.h);
        if !self.wheel_widget(w.id, notches * 48.0, most) {
            return false;
        }
        self.wid.media.lyrics.places.entry(w.id).or_default().look = Some(crate::beat::now());
        self.widget_changed();
        true
    }

    /// The button: back to the line sung now.
    pub(super) fn lyrics_back(&mut self) {
        for place in self.wid.media.lyrics.places.values_mut() {
            place.look = None;
        }
        self.widget_changed();
    }

    /// A song's words (`all`: no more of them come).
    pub(in crate::widgets) fn lyrics_got(&mut self, key: String, words: Words, all: bool) {
        let s = &mut self.wid.media.lyrics;
        if all && s.asking.as_ref() == Some(&key) {
            s.asking = None;
        }
        if s.kept.len() >= KEPT {
            s.kept.clear();
        }
        // (Other lines than those shown so far: they are there at once, not scrolled to.)
        let lines = |w: &Words| w.sheet().map(|s| s.0.clone());
        if s.at.0 == key && s.kept.get(&key).and_then(lines) != lines(&words) {
            s.at = Default::default();
        }
        s.kept.insert(key, words);
        self.widget_due_all(true);
    }

    /// The line shown now (part of what a widget without a background shows).
    pub(in crate::widgets) fn lyric_line(&self) -> (Option<usize>, Option<usize>) {
        (self.wid.media.lyrics.at.1, self.wid.media.lyrics.word)
    }

    /// When line `i` begins, ms (a click on it: the song goes on from there).
    pub(super) fn lyric_start(&self, i: usize) -> Option<i64> {
        self.words()?.sheet()?.0.get(i).map(|l| l.0)
    }

    /// A line as it is laid out in `width`, and what is sung behind it. A long one goes on under
    /// itself, smaller if that is not enough (a wide or tall font): cut short only when nothing
    /// else helps.
    fn lyric_text(&self, words: &Words, line: &Line, i: usize, width: f32) -> (Option<r::TextLayout>, Option<r::TextLayout>) {
        let (size, most) = (16.0, 72.0);
        let text = if line.1.is_empty() { "♪" } else { line.1.as_str() };
        let main = [size, size - 1.5, size - 3.0, 11.0]
            .into_iter()
            .filter_map(|s| self.para(text, s, 600, width, 0.0, 0))
            .find(|l| r::text_height(l) <= most)
            .or_else(|| self.para(text, 11.0, 600, width, most / 2.0, 2));
        let back = words.sing(i).and_then(|s| s.back.as_ref()).and_then(|b| self.para(&b.0, 12.0, 600, width, 17.0, 1));
        (main, back)
    }

    /// The room widget `w` has for the words, from its corner.
    fn lyric_at(&self, w: &Widget, words: &Words) -> Option<Rect> {
        let (dw, dh) = super::super::inner_dims(w);
        let at = self.media_lay(w, Rect::new(0.0, 0.0, dw, dh), self.wid.media.now.as_ref()?).words?;
        Some(Self::lyric_view(words, at))
    }

    /// The lines laid out `width` wide in widget `w`'s font: kept until either changes.
    fn lyric_sheet(&self, words: &Words, width: f32, w: &Widget) -> std::rc::Rc<Sheet> {
        let Some((lines, _)) = words.sheet() else { return std::rc::Rc::new(Sheet::new(std::iter::empty())) };
        self.set_font(w.opt("font"));
        // (Which words, and the font as it comes out: another style of the widget has another, and with the heights of
        // the last one long lines lay over each other.)
        let words_of = {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            lines.iter().for_each(|l| l.1.hash(&mut h));
            h.finish()
        };
        let font = self.para("Hamburgefonts 123", 16.0, 600, 4000.0, 0.0, 0).map_or(0.0, |l| r::text_width(&l));
        let sig = (words_of, width.to_bits(), font.to_bits());
        let mut sheets = self.wid.lyric_sheets.borrow_mut();
        if let Some((_, sheet)) = sheets.get(&w.id).filter(|s| s.0 == sig) {
            return sheet.clone();
        }
        let tall = lines.iter().enumerate().map(|(i, line)| {
            let (main, back) = self.lyric_text(words, line, i, width);
            main.map_or(20.0, |l| r::text_height(&l)) + back.map_or(0.0, |b| BEHIND + r::text_height(&b))
        });
        let sheet = std::rc::Rc::new(Sheet::new(tall));
        sheets.insert(w.id, (sig, sheet.clone()));
        sheet
    }

    /// The lines in view in `at`, each with its top and height.
    fn lyric_rows(&self, words: &Words, at: Rect, w: &Widget) -> Vec<(usize, f32, f32)> {
        let (Some((lines, _)), Some(n)) = (words.sheet(), self.wid.media.now.as_ref()) else { return vec![] };
        let sheet = self.lyric_sheet(words, at.w, w);
        // (Else: not looked at yet by the clock.)
        let off = if self.wid.media.lyrics.places.contains_key(&w.id) {
            self.scrolled(w.id, sheet.furthest(at.h))
        } else {
            sheet.at(line_at(lines, self.song_pos(n)).unwrap_or(0), at.h)
        };
        let first = sheet.rows.partition_point(|(top, h)| top + h < off);
        let rows = sheet.rows.iter().enumerate().skip(first).take_while(|(_, (top, _))| *top <= off + at.h);
        rows.map(|(i, (top, h))| (i, at.y + top - off, *h)).collect()
    }

    /// The button back to the line sung now, and how far it has come in; and whether that line is
    /// further down.
    fn lyric_back(&self, w: &Widget, at: Rect) -> Option<(Rect, f32, bool)> {
        let place = self.wid.media.lyrics.places.get(&w.id)?;
        let there = place.back.shown();
        let down = self.scrolled_to(w.id, f32::MAX) < place.live;
        (there > 0.01).then(|| (Rect::new(at.right() - 36.0, at.bottom() - 36.0, 32.0, 32.0), there, down))
    }

    /// The part of `at` the words have (under another version's it says so).
    fn lyric_view(words: &Words, at: Rect) -> Rect {
        let loose = matches!(words, Words::Loose(_));
        Rect::new(at.x, at.y, at.w, if loose { at.h - 17.0 } else { at.h })
    }

    /// Where each line is pressed.
    pub(super) fn lyric_parts(&self, w: &Widget, at: Rect, can_seek: bool) -> Vec<(Rect, Part)> {
        let Some(words) = self.words() else { return vec![] };
        let at = Self::lyric_view(words, at);
        let mut parts: Vec<(Rect, Part)> = self.lyric_back(w, at).into_iter().map(|b| (b.0.inflate(2.0), Part::Tool(0))).collect();
        // (Another version's are only near where they are sung.)
        if can_seek && !matches!(words, Words::Loose(_)) {
            let rows = self.lyric_rows(words, at, w).into_iter();
            parts.extend(rows.filter_map(|(i, y, h)| Some((in_view(Rect::new(at.x, y - GAP / 2.0, at.w, h + GAP), at)?, Part::Row(i)))));
        }
        parts
    }

    /// The words in `at`: the line sung now bright (word by word as it is sung, when that is
    /// known), those around it quiet, all going up as the song goes on. Or why there are none.
    pub(super) fn paint_lyrics(&self, dc: &r::Dc, w: &Widget, at: Rect, look: &Look) -> r::R<()> {
        let Some(n) = self.wid.media.now.as_ref() else { return Ok(()) };
        let words = self.words();
        let Some((lines, loose)) = words.and_then(Words::sheet) else {
            let since = self.wid.media.lyrics.song.as_ref().filter(|s| s.0 == n.track_key).map_or(0.0, |s| s.1.gone());
            let key = match words {
                Some(Words::Failed(_)) => "wLyricsFailed",
                // (Mostly there in a moment: nothing flashes by before each song's.)
                None if since >= 2.0 => "wLyricsLooking",
                _ => return Ok(()),
            };
            return self.text(dc, self.widget_label(key), Face::Text, 14.0, 400, at.x + at.w / 2.0, at.y + at.h / 2.0 + 4.9, 0.5, at.w, look.fg2).map(|_| ());
        };
        let Some(words) = words else { return Ok(()) };
        // Another version's words: said so under them.
        if loose {
            self.text(dc, self.widget_label("wLyricsOther"), Face::Small, 12.0, 400, at.x + at.w / 2.0, at.bottom() - 2.0, 0.5, at.w, look.fg2)?;
        }
        let at = Self::lyric_view(words, at);
        let s = &self.wid.media.lyrics;
        let pos = self.song_pos(n);
        let fresh = s.at.0 != key(n, s.by_word);
        let now = if fresh { line_at(lines, pos) } else { s.lit.now };
        let (moves, by_word) = (self.moves(w), by_word(w));
        // How much of `words` is sung: the letters of the one sung now, and how far it is.
        let sung = |v: &[Word]| match sung::reached(v, pos) {
            Some((i, part)) => (v[i].from, v[i].to, if moves { part } else { 1.0 }, v.get(i + 1).is_none_or(|n| n.from > v[i].to)),
            None => (0, 0, 0.0, false),
        };
        let draw = |i: usize, y: f32| -> r::R<()> {
            let (main, back) = self.lyric_text(words, &lines[i], i, at.w);
            let Some(main) = main else { return Ok(()) };
            // (The one before dims as this one lights up. Guessed times light none.)
            let lit = if loose { 0.6 } else if fresh { f32::from(u8::from(now == Some(i))) } else { s.lit.of(i) };
            let dim = DIM + 0.2 * self.widget_hot(w.id, Part::Row(i)) * (1.0 - lit);
            let sing = words.sing(i).filter(|s| by_word && !s.words.is_empty() && !sung::right_to_left(&lines[i].1));
            // A pause fills its note.
            let pause = lines[i].1.is_empty().then(|| lines.get(i + 1)).flatten().map(|next| (0, 1, ((pos - lines[i].0) as f32 / (next.0 - lines[i].0).max(1) as f32).clamp(0.0, 1.0), true));
            let filled = if now == Some(i) && !loose { sing.map(|s| sung(&s.words)).or(pause.filter(|_| by_word && moves)) } else { None };
            match filled {
                Some(to) => lit_up_to(dc, &main, at.x, y, to, alpha(look.fg, 1.0), alpha(look.fg, dim))?,
                None => r::draw_text(dc, &main, at.x, y, alpha(look.fg, dim + (1.0 - dim) * lit))?,
            }
            let Some(back) = back else { return Ok(()) };
            let y = y + r::text_height(&main) + BEHIND;
            match sing.filter(|_| now == Some(i)).and_then(|s| s.back.as_ref()) {
                Some(b) => lit_up_to(dc, &back, at.x, y, sung(&b.1), alpha(look.fg, 0.8), alpha(look.fg, DIM_BACK)),
                None => r::draw_text(dc, &back, at.x, y, alpha(look.fg, DIM_BACK + (0.8 - DIM_BACK) * lit)),
            }
        };
        let rows = self.lyric_rows(words, at, w);
        // (Those cut off at an end fade out there.)
        let most = self.lyric_sheet(words, at.w, w).furthest(at.h);
        let off = self.scrolled(w.id, most);
        faded(dc, at, FADE, off > 0.5, off < most - 0.5, || rows.iter().try_for_each(|(i, y, _)| draw(*i, *y)))?;
        // Turned away from the song: the button back, its arrow to where that is.
        let Some((b, there, down)) = self.lyric_back(w, at) else { return Ok(()) };
        let hot = self.widget_hot(w.id, Part::Tool(0));
        // (Windows' flyout, solid: none of the words show through it.)
        r::push_layer(dc, r::rect(b.x - 16.0, b.y - 16.0, b.w + 32.0, b.h + 32.0), there)?;
        let res = win::flyout(dc, b, 4.0, look.light).and_then(|own| {
            r::fill_round(dc, r::rect(b.x, b.y, b.w, b.h), 4.0, alpha(win::subtle(look.light), hot))?;
            self.icon_sized(dc, if down { &icons::CHEVRON_DOWN } else { &icons::CHEVRON_UP }, 16.0, b.x + b.w / 2.0, b.y + b.h / 2.0, own.fg)
        });
        r::pop_layer(dc);
        res
    }
}

/// The light on a word from `a` to `b` of which `part` is sung: all bright up to the first, all dim
/// from the second. The soft edge between them stays on the word: it grows as it begins and closes as
/// it ends, so nothing of the word before dims again (words can be timed in parts: "vis", "age").
fn light(a: f32, b: f32, part: f32) -> (f32, f32) {
    let at = a + (b - a) * part;
    let soft = EDGE.min(at - a).min(b - at).max(0.005);
    (at - soft, at + soft)
}

/// `l` at (`x`, `y`) with its letters lit up to a word's (from, to, how much of it, whether it ends
/// there: a space follows), in `bright`, the others in `dim`: line by line, the edge soft.
fn lit_up_to(dc: &r::Dc, l: &r::TextLayout, x: f32, y: f32, (from, to, part, ends): (u32, u32, f32, bool), bright: r::Color, dim: r::Color) -> r::R<()> {
    let edge = |c: u32, after: bool| {
        let (mut px, mut py, mut m) = (0.0f32, 0.0f32, Default::default());
        unsafe { l.HitTestTextPosition(c, after, &mut px, &mut py, &mut m) }.map(|_| px)
    };
    let (mut first, mut top) = (0u32, 0.0f32);
    let width = unsafe { l.GetMaxWidth() };
    for line in line_metrics(l) {
        let last = first + line.length;
        let row = r::rect(x - 2.0, y + top, width + 4.0, line.height);
        let paint = if to <= first || part <= 0.0 && from <= first {
            None
        } else if from >= last {
            Some(bright.into())
        } else {
            let (a, b) = (edge(from.max(first), false)?, edge(to.min(last).max(1) - 1, true)?);
            // (The last letter reaches a little past its own room.)
            let (lit, unlit) = light(a, if ends || to >= last { b + 1.5 } else { b }, part);
            Some(r::Paint::linear(x + lit, 0.0, x + unlit, 0.0, &[(0.0, bright), (1.0, dim)]))
        };
        r::push_clip(dc, row);
        let drawn = dc.painted_text(l, x, y, paint.unwrap_or_else(|| dim.into()), false, None);
        r::pop_clip(dc);
        drawn?;
        (first, top) = (last, top + line.height);
    }
    Ok(())
}

/// Between two lines, and above the first and under the last.
const GAP: f32 = 9.0;
const MARGIN: f32 = 4.0;
/// Between a line and what is sung behind it.
const BEHIND: f32 = 1.0;
/// Half the width of the edge a word lights up with.
const EDGE: f32 = 6.0;
/// Letters not sung now, and those sung behind others.
const DIM: f32 = 0.45;
const DIM_BACK: f32 = 0.32;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_are_read_in_order_with_their_times() {
        let l = read("[ar:Someone]\n[00:12.50]first\n[01:02.3][00:20.00] again \n[00:15.00]\nno time\n[99:99.00]bad");
        assert_eq!(l, [(0, String::new()), (12_500, "first".to_string()), (15_000, String::new()), (20_000, "again".into()), (62_300, "again".into())]);
        assert!(read("words without times").is_empty());
    }

    /// "vis" and "age", timed apart: as the second begins, the light jumped back over the first.
    #[test]
    fn the_light_on_a_line_never_goes_back() {
        let shine = |(lit, unlit): (f32, f32), x: f32| ((unlit - x) / (unlit - lit)).clamp(0.0, 1.0);
        // Two parts of a word, a short one, and one after a space.
        let words = [(0.0, 19.0), (19.0, 42.0), (42.0, 47.0), (50.5, 80.0)];
        let mut was = [0.0f32; 80];
        for (i, (a, b)) in words.into_iter().enumerate() {
            for k in 0..=100 {
                let now = light(a, b, k as f32 / 100.0);
                for (x, was) in was.iter_mut().enumerate() {
                    let s = shine(now, x as f32 + 0.5);
                    assert!(s >= *was - 0.001, "part {i}, {k} %: at {x} from {was} to {s}");
                    // Nothing of the next one is lit before it is sung.
                    assert!((x as f32) < b || s == 0.0, "part {i}, {k} %: {x} lit {s}");
                    *was = s;
                }
            }
        }
        assert!(was.iter().all(|s| *s == 1.0));
    }

    /// Lyrics come with a new Now playing widget as soon as it is large; one from before asks nobody.
    #[test]
    fn a_new_widget_has_them_and_an_old_one_as_it_was_set() {
        let new = |size: &str| Widget { size: size.into(), ..super::super::super::new_widget("media") };
        assert!(wanted(&new("l")) && !wanted(&new("m")) && !wanted(&new("s")));
        assert!(!wanted(&Widget { kind: "media".into(), size: "l".into(), ..Default::default() }));
        assert!(super::super::super::new_widget("todo").opts.is_empty());
    }

    #[test]
    fn the_line_sung_now() {
        let l = read("[00:03.00]a\n[00:08.00]\n[00:11.00]b");
        assert_eq!([0, 2_999, 3_000, 9_000, 11_000, 500_000].map(|p| line_at(&l, p)), [None, None, Some(0), Some(0), Some(1), Some(1)]);
        assert_eq!(line_at(&[], 5), None);
    }

    #[test]
    fn the_first_line_is_at_the_top_and_they_scroll_from_the_middle_on() {
        // Twenty lines, some of them two rows; a view for about four.
        let s = Sheet::new((0..20).map(|i| if i % 5 == 2 { 42.0 } else { 21.0 }));
        let view = 137.0;
        let top = |i: usize| s.rows[i].0 - s.at(i, view);
        assert_eq!((s.at(0, view), top(0)), (0.0, MARGIN));
        // The one sung goes down until it is near the middle, and stays there.
        assert!(top(1) > top(0) && s.at(1, view) == 0.0);
        let middle = |i: usize| top(i) + s.rows[i].1 / 2.0;
        assert!((4..16).all(|i| (middle(i) - view * 0.44).abs() < 0.01));
        // The last one is at the bottom, no room under it.
        assert_eq!(s.at(19, view), s.furthest(view));
        assert!((top(19) + s.rows[19].1 + MARGIN - view).abs() < 0.01);
        assert!((0..19).all(|i| s.at(i, view) <= s.at(i + 1, view)));
        // All of them fit, or there are none: nothing scrolls.
        let short = Sheet::new([21.0, 21.0].into_iter());
        assert_eq!((short.at(1, view), short.furthest(view)), (0.0, 0.0));
        assert_eq!(Sheet::new(std::iter::empty()).at(3, view), 0.0);
        // However far it is, they go all the way; at once only where animations are off.
        assert_eq!((turn_time(30.0, true), turn_time(-2_000.0, true), turn_time(500.0, false)), (TURN_S, FAR_S, 0.0));
    }

    #[test]
    fn one_line_lights_up_as_the_one_before_dims() {
        let mut l = Lit::at(Some(3));
        assert_eq!((l.of(3), l.of(2), l.of(4)), (1.0, 0.0, 0.0));
        l.turn(Some(30), 60.0);
        // Far away: none of the lines between them lights up on the way.
        assert!(l.of(3) > 0.9 && l.of(30) < 0.1 && (4..30).all(|i| l.of(i) == 0.0));
        l.turn(None, 0.0);
        assert_eq!((l.of(30), l.of(3)), (0.0, 0.0));
    }

    /// Made-up words, `n` lines `gap` ms apart from 10 s on.
    fn made_up(n: i64, gap: i64) -> String {
        (0..n).map(|i| { let t = 10_000 + i * gap; format!("[{:02}:{:02}.{:03}]line number {} of boxes\n", t / 60_000, t / 1000 % 60, t % 1000, (b'a' + i as u8) as char) }).collect()
    }

    #[test]
    fn a_file_that_can_be_sung_is_taken_before_one_that_rushes() {
        use serde_json::json;
        let at = |d: f64, l: String| json!({ "trackName": "S", "artistName": "B", "duration": d, "syncedLyrics": l });
        let mut n = 0;
        // The first answer has every echo on its own; the search has a good one, not its first.
        let w = ask("S", "B", 200, false, &mut |u| {
            n += 1;
            Ok(if u.contains("/api/search?") { json!([at(200.0, made_up(20, 200)), at(260.0, made_up(9, 4_000)), at(201.0, made_up(8, 4_000))]) } else { at(200.0, made_up(20, 200)) })
        }, &mut |_| {});
        let Ok(Words::Lines(l)) = w else { panic!("{w:?}") };
        assert_eq!((l.iter().filter(|l| !l.1.is_empty()).count(), n), (8, 2));
        // Only bad ones anywhere: what stands there twice, once.
        let twice = "[00:10.00]Every little box\n[00:10.40]every little box!\n[00:10.80]On the desk\n[00:20.00]On the desk";
        let w = ask("S", "B", 200, false, &mut |u| if u.contains("lrclib") { Ok(if u.contains("/api/search?") { json!([]) } else { at(200.0, twice.into()) }) } else { Ok(json!({})) }, &mut |_| {});
        let Ok(Words::Lines(l)) = w else { panic!("{w:?}") };
        assert_eq!(l.iter().map(|l| l.1.as_str()).collect::<Vec<_>>(), ["", "Every little box", "On the desk", "On the desk"]);
    }

    /// One file of a song is late as a whole (Shaggy's "Angel", 2026-12-28: all the words were moved 1.4 s to it).
    #[test]
    fn a_file_that_is_late_does_not_move_the_words() {
        use serde_json::json;
        let lrc = |late: i64| (0..8i64).map(|i| { let t = 10_000 + i * 4_000 + late; format!("[{:02}:{:02}.{:03}]line number {} of boxes\n", t / 60_000, t / 1000 % 60, t % 1000, (b'a' + i as u8) as char) }).collect::<String>();
        let at = |d: f64, late: i64| json!({ "trackName": "S", "artistName": "B", "duration": d, "syncedLyrics": lrc(late) });
        // When the first line comes. (`red`: how late lrc.red's words are and for a song how long; `net`: NetEase's.)
        let run = |words: bool, first: i64, others: &[i64], red: Option<(i64, i64)>, net: Option<i64>| {
            let w = ask("S", "B", 200, words, &mut |u| {
                Ok(match u {
                    u if u.contains("/api/search?") => Value::Array(others.iter().map(|o| at(200.0, *o)).collect()),
                    u if u.contains("lrclib") => at(200.0, first),
                    u if u.ends_with(".ttml") => Value::String((0..8i64).map(|i| { let t = (10_000 + i * 4_000 + red.unwrap().0) as f64 / 1000.0; format!("<p begin='{t}' end='{}'><span begin='{t}' end='{}'>line number {} of boxes</span></p>", t + 1.0, t + 1.0, (b'a' + i as u8) as char) }).collect()),
                    u if u.contains("lrc.red") => json!({ "results": red.map(|r| json!({ "track_name": "S", "artist_name": "B", "duration": r.1, "timing_type": "word", "lyricsUrl": "https://lrc.red/s/a.ttml" })).into_iter().collect::<Vec<_>>() }),
                    u if u.contains("/lyric/") => json!({ "yrc": { "lyric": (0..8i64).map(|i| { let t = 10_000 + i * 4_000 + net.unwrap(); format!("[{t},900]({t},900,0)line number {} of boxes\n", (b'a' + i as u8) as char) }).collect::<String>() } }),
                    _ => json!({ "result": { "songs": net.map(|_| json!({ "id": 1, "name": "S", "duration": 200_000, "artists": [{ "name": "B" }] })).into_iter().collect::<Vec<_>>() } }),
                })
            }, &mut |_| {}).unwrap();
            assert_eq!(matches!(w, Words::Sung(_)), words && (red.is_some() || net.is_some()));
            w.sheet().unwrap().0.iter().find(|l| !l.1.is_empty()).unwrap().0
        };
        // The lines alone: as most files have them, each file once; two that differ: the first.
        assert_eq!(run(false, 1_400, &[1_400, 0, 100, -100], None, None), 10_100);
        assert_eq!(run(false, 1_400, &[1_400, 1_400, 0], None, None), 11_400);
        assert_eq!(run(false, 100, &[0, 50, 150], None, None), 10_100);
        // Words against one late file: the second library says who is right.
        assert_eq!(run(true, 1_400, &[], Some((0, 200)), Some(50)), 10_000);
        assert_eq!(run(true, 0, &[], Some((900, 200)), Some(50)), 10_050);
        assert_eq!(run(true, 0, &[], Some((900, 200)), Some(850)), 10_900);
        // No second one: the words as they are, if they are for a song exactly as long.
        assert_eq!(run(true, 1_400, &[], Some((0, 200)), None), 10_000);
        assert_eq!(run(true, 1_400, &[], None, Some(0)), 10_000);
        assert_eq!(run(true, 0, &[], Some((1_400, 202)), None), 10_000);
        // They agree: nobody else is needed, nothing is moved.
        assert_eq!(run(true, 0, &[], Some((200, 202)), Some(2_000)), 10_200);
    }

    #[test]
    fn words_come_from_whoever_has_them_for_this_recording() {
        use serde_json::json;
        let lrc = json!({ "trackName": "S", "artistName": "B", "duration": 200.0, "syncedLyrics": made_up(8, 4_000) });
        let ttml = |late: i64, word: &str| {
            let line = |i: i64| { let t = |ms: i64| (10_000 + i * 4_000 + late + ms) as f64 / 1000.0; format!("<p begin='{}' end='{}'><span begin='{}' end='{}'>{word}</span> <span begin='{}' end='{}'>number {} of boxes</span></p>", t(0), t(900), t(0), t(400), t(400), t(900), (b'a' + i as u8) as char) };
            Value::String((0..8).map(line).collect())
        };
        let found = |kind: &str| json!({ "results": [
            { "track_name": "S (Remix)", "artist_name": "B", "duration": 260, "timing_type": "word", "lyricsUrl": "https://lrc.red/s/no.ttml" },
            { "track_name": "S", "artist_name": "B", "duration": 201, "timing_type": kind, "lyricsUrl": "https://lrc.red/s/yes.ttml" },
            { "track_name": "S", "artist_name": "B", "duration": 200, "timing_type": kind, "lyricsUrl": "https://else.where/s/no.ttml" },
        ] });
        let run = |words: bool, kind: &'static str, late: i64, word: &'static str| {
            let mut asked = vec![];
            let w = ask("S", "B", 200, words, &mut |u| {
                asked.push(u.to_string());
                Ok(match u {
                    u if u.contains("lrclib") => lrc.clone(),
                    u if u.ends_with(".ttml") => { assert!(u.ends_with("lrc.red/s/yes.ttml")); ttml(late, word) }
                    u if u.contains("lrc.red") => found(kind),
                    _ => json!({}),
                })
            }, &mut |_| {});
            (w.unwrap(), asked.len())
        };
        // Off: the lines alone, and no other library is asked.
        assert!(matches!(run(false, "word", 0, "line"), (Words::Lines(_), 2)));
        let (Words::Sung(s), 4) = run(true, "word", 0, "line") else { panic!() };
        assert_eq!((s.lines[1].1.as_str(), s.sings[1].words.len()), ("line number a of boxes", 2));
        // Another text, or none by word: the lines, still.
        assert!(matches!(run(true, "word", 0, "other").0, Words::Lines(_)));
        assert!(matches!(run(true, "line", 0, "line").0, Words::Lines(_)));
    }

    /// What the two libraries may answer, and a song called anything.
    #[test]
    fn fuzz_lyrics_answers() {
        let one = r#"{"title":"Paper Boxes (Official Video)","artist":"SomeOneVEVO","duration":200,"syncedLyrics":"[00:10.00][01:10.5]Morning\n[00:14.00]\n[00:20.00]Coffee","plainLyrics":"Morning\nCoffee"}"#;
        let found = r#"{"list":[{"trackName":"Paper Boxes","artistName":"Some One","duration":230,"syncedLyrics":"[00:10.00]Morning\n[00:14.00]Coffee"}],"instrumental":true}"#;
        let netease = r#"{"title":"Paper Boxes","artist":"Some One","result":{"songs":[{"id":5,"name":"Paper Boxes","duration":201000,"artists":[{"name":"Some One"}]}]},"lrc":{"lyric":"[00:01.00]a\n[00:02.00]b\n[00:03.00]c\n[00:04.00]d\n[00:05.00]e"}}"#;
        let red = r#"{"title":"Paper Boxes","artist":"Some One","results":[{"track_name":"Paper Boxes","artist_name":"Some One","duration":200,"timing_type":"word","lyricsUrl":"https://lrc.red/s/a.ttml"}],"ttml":"<p begin='1' end='2'><span begin='1' end='1.5'>Mor</span><span begin='1.5' end='2'>ning</span></p><p begin='3' end='4'><span begin='3' end='4'>paints</span><span ttm:role='x-bg'><span begin='3.5' end='4'>(ooh)</span></span></p><p begin='5' end='6'><span begin='5' end='6'>the</span></p><p begin='7' end='8'><span begin='7' end='8'>window</span></p><p begin='9' end='10'><span begin='9' end='10'>gold</span></p>"}"#;
        let yrc = r#"{"title":"Paper Boxes","artist":"Some One","result":{"songs":[{"id":5,"name":"Paper Boxes","duration":201000,"artists":[{"name":"Some One"}]}]},"yrc":{"lyric":"[1000,500](1000,200,0)a (1200,300,0)b\n[2000,500](2000,200,0)c (2200,300,0)d\n[3000,500](3000,200,0)e\n[4000,500](4000,200,0)f\n[5000,500](5000,200,0)g"}}"#;
        deskboxes_fuzz::Fuzz::json("lyrics_answers").seed(one).seed(found).seed(netease).seed(red).seed(yrc).words(&["[4294967295:59.99]", "[00:00.00]", "[", "]", " - Topic", "VEVO", " - ", "(feat. ", "syncedLyrics", "duration", "ß", "İ", "<p begin='1:2'>", "<span ttm:role='x-bg'>", "</p>", "&#65;", "(99999,1,0)", "[1,1]"]).run(|b| {
            let Ok(v) = serde_json::from_slice::<Value>(b) else { return };
            let text = |k: &str| v[k].as_str().unwrap_or("Paper Boxes").to_string();
            let seconds = v["duration"].as_i64().unwrap_or(200).clamp(1, 100_000);
            let mut asked = 0;
            let mut get = |url: &str| {
                asked += 1;
                Ok(if url.contains("/api/search?") { v["list"].clone() } else if url.ends_with(".ttml") { v["ttml"].clone() } else { v.clone() })
            };
            let got = ask(&text("title"), &text("artist"), seconds, true, &mut get, &mut |_| {});
            assert!(asked <= 14, "{asked} requests");
            if let Ok(Words::Sung(s)) = &got {
                assert_eq!(s.lines.len(), s.sings.len());
                for (l, s) in s.lines.iter().zip(s.sings.iter()) {
                    for (text, words) in std::iter::once((&l.1, &s.words)).chain(s.back.iter().map(|b| (&b.0, &b.1))) {
                        let n = text.encode_utf16().count() as u32;
                        assert!(words.iter().all(|w| w.from < w.to && w.to <= n && w.at <= w.until), "{text:?} {words:?}");
                        assert!(words.windows(2).all(|p| p[0].at <= p[1].at && p[0].to <= p[1].from), "{text:?} {words:?}");
                        for pos in [i64::MIN, 0, words.first().map_or(0, |w| w.at), i64::MAX] {
                            assert!(sung::reached(words, pos).is_none_or(|(i, part)| i < words.len() && (0.0..=1.0).contains(&part)));
                        }
                    }
                }
            }
            if let Some((l, _)) = got.as_ref().ok().and_then(Words::sheet) {
                assert!(!l.is_empty() && l.windows(2).all(|p| p[0].0 <= p[1].0), "lines out of order");
                for pos in [i64::MIN, -1, 0, l[0].0, l[l.len() - 1].0, i64::MAX] {
                    assert!(line_at(&l, pos).is_none_or(|i| i < l.len()));
                }
            }
        });
    }

    #[test]
    fn a_pause_shows_only_when_it_is_long() {
        let l = read("[00:01.00]a\n[00:03.00]\n[00:20.00]b\n[00:22.00]\n[00:24.00]c\n[00:30.00]");
        assert_eq!(l.iter().map(|x| x.1.as_str()).collect::<Vec<_>>(), ["a", "", "b", "c"]);
    }

    #[test]
    fn a_song_is_looked_for_as_the_library_may_have_it() {
        let g = |t, a| guesses(t, a).into_iter().map(|(t, a)| format!("{t}|{a}")).collect::<Vec<_>>();
        assert_eq!(g("Song", "Band"), ["Song|Band"]);
        assert_eq!(g("Song - Remastered 2011", "Band"), ["Song - Remastered 2011|Band", "Song|Band", "Remastered 2011|Song"]);
        assert_eq!(g("Band - Song (Official Video)", "BandVEVO"), ["Band - Song|Band", "Band|Band", "Song|Band"]);
        assert_eq!(g("Song", "SomeOneVEVO"), ["Song|Some One"]);
        assert_eq!(g("Song", "ABBAVEVO"), ["Song|ABBA"]);
        assert_eq!(g("Song", "A, B"), ["Song|A, B", "Song|A"]);
        assert_eq!(g("Song", "Band - Topic"), ["Song|Band"]);
        assert!(g("Song", "").is_empty());
    }

    #[test]
    fn answers_are_told_apart() {
        use serde_json::json;
        let no = || Err("HTTP 404".to_string());
        let at = |d: f64, l: &str| json!({ "trackName": "S", "artistName": "B", "duration": d, "syncedLyrics": l });
        let lines = |v: &[(i64, &str)]| Arc::new(v.iter().map(|l| (l.0, l.1.to_string())).collect::<Vec<_>>());
        // Known exactly: one request.
        let mut asked = 0;
        let w = ask("S", "B", 200, false, &mut |_| { asked += 1; Ok(at(200.0, "[00:01.00]la\n[00:02.00]li")) }, &mut |_| {});
        assert!(matches!(w, Ok(Words::Lines(_))) && asked == 2);
        // Another recording as long, before one of another length.
        let mut get = |u: &str| if u.contains("/api/search?") { Ok(json!([at(260.0, "[00:01.00]no\n[00:02.00]no"), at(200.0, "[00:01.00]la\n[00:02.00]li")])) } else { no() };
        assert_eq!(ask("S", "B", 201, false, &mut get, &mut |_| {}), Ok(Words::Lines(lines(&[(1_000, "la"), (2_000, "li")]))));
        assert_eq!(ask("S", "B", 200, false, &mut |_| Ok(json!({ "instrumental": true })), &mut |_| {}), Ok(Words::Instrumental));
        // Only another version: its words, stretched, and never as if they were timed.
        let mut get = |u: &str| if u.contains("/api/search?") { Ok(json!([at(100.0, "[00:10.00]la\n[00:20.00]li")])) } else { Ok(json!({})) };
        assert_eq!(ask("S - Remix", "B, C", 200, false, &mut get, &mut |_| {}), Ok(Words::Loose(lines(&[(20_000, "la"), (40_000, "li")]))));
        // A slowed one: another slowed release of it goes before the song itself, whose length says nothing here (this
        // is a part of it), and a file with lines after its end is no help. (In And Out Of Love, 2026-12-28.)
        let named = |t: &str, d: f64, l: &str| json!({ "trackName": t, "artistName": "B", "duration": d, "syncedLyrics": l });
        let mut get = |u: &str| match u {
            u if u.contains("/api/search?") && u.contains("slowed") => Ok(json!([named("S (Slowed Version)", 134.0, "[00:10.00]la\n[02:00.00]li")])),
            u if u.contains("/api/search?") => Ok(json!([named("S", 151.0, "[00:59.00]no\n[05:52.00]no"), named("S", 179.0, "[00:20.00]no\n[02:00.00]no")])),
            _ => no(),
        };
        let k = 151.0 / 134.0;
        assert_eq!(ask("S - Super Slowed Version", "B, C", 151, false, &mut get, &mut |_| {}), Ok(Words::Lines(lines(&[(0, ""), ((10_000.0 * k) as i64, "la"), ((120_000.0 * k) as i64, "li")]))));
        // Without one, the song itself, where it is as much longer as slowed songs are; not where it can't be.
        let mut get = |u: &str| if !u.contains("/api/search?") { no() } else if u.contains("sped") { Ok(json!([])) } else { Ok(json!([named("S", 200.0, "[00:10.00]la\n[00:20.00]li")])) };
        assert_eq!(ask("S (sped up)", "B", 160, false, &mut get, &mut |_| {}), Ok(Words::Lines(lines(&[(0, ""), (8_000, "la"), (16_000, "li")]))));
        assert!(!matches!(ask("S (sped up)", "B", 230, false, &mut get, &mut |_| {}), Ok(Words::Lines(_))));
        assert_eq!((plain_name("S Slowed + Reverb"), plain_name("Speed Up Your Heart Slowed"), speed("Slow Hands"), speed("NIGHTCORE - S")), ("S".into(), "Your Heart".into(), 0, -1));
        // Another song of that name is no version of it.
        let mut get = |u: &str| if u.contains("/api/search?") { Ok(json!([{ "trackName": "S", "artistName": "Else", "duration": 100.0, "syncedLyrics": "[00:10.00]x\n[00:20.00]y" }])) } else { Ok(json!({})) };
        assert_eq!(ask("S", "B", 200, false, &mut get, &mut |_| {}), Ok(Words::None));
        // No answer at all is not "none": it is tried again.
        assert!(ask("S", "B", 200, false, &mut |_| Err("timeout".into()), &mut |_| {}).is_err());
        assert_eq!(ask("S", "", 200, false, &mut |_| Err("not asked".into()), &mut |_| {}), Ok(Words::None));
    }

    #[test]
    fn the_second_library_is_asked_when_the_first_has_none_or_is_away() {
        use serde_json::json;
        let song = json!({ "result": { "songs": [
            { "id": 1, "name": "S (Live)", "duration": 260_000, "artists": [{ "name": "B" }] },
            { "id": 2, "name": "S", "duration": 201_000, "artists": [{ "name": "A" }, { "name": "B" }] },
            { "id": 3, "name": "Other", "duration": 200_000, "artists": [{ "name": "B" }] },
        ] } });
        let text = "{\"t\":0}\n[00:00.00]作词 : 某人\n[00:01.00]one\n[00:02.00]two\n[00:03.00]three\n[00:04.00]four\n[00:05.00]five";
        for away in [false, true] {
            let w = ask("S", "B", 200, false, &mut |u| match u {
                u if u.contains("lrclib") => if away { Err("timeout".into()) } else if u.contains("/get") { Err("HTTP 404".into()) } else { Ok(json!([])) },
                u if u.contains("lrc.red") => Ok(json!({ "results": [] })),
                u if u.contains("search") => Ok(song.clone()),
                u => { assert!(u.contains("id=2")); Ok(json!({ "lrc": { "lyric": text } })) }
            }, &mut |_| {});
            let Ok(Words::Lines(l)) = w else { panic!("{w:?}") };
            assert_eq!((l.len(), l[0].1.as_str()), (5, "one"));
        }
        assert!(is_credit("作曲 : X") && is_credit(" 编曲：X") && !is_credit("Listen: this") && !is_credit("no colon"));
    }

    #[test]
    fn words_without_times_are_spread_over_the_song() {
        let l = spread("a\n\nb\nc\nd", 100.0);
        assert_eq!(l.iter().map(|x| x.1.as_str()).collect::<String>(), "abcd");
        assert!(l[0].0 >= 5_000 && l[3].0 < 95_000 && l.windows(2).all(|w| w[0].0 < w[1].0));
    }

    /// Against the libraries themselves (says only how many lines):
    /// `cargo test -p deskboxes -- --ignored real_songs --nocapture`.
    #[test]
    #[ignore]
    fn real_songs_are_found() {
        let mut all = vec![];
        for (t, a, s) in [
            ("Hung Up - Radio Version", "Madonna", 203),
            ("Angels (Love Is The Answer) - RLS Radio Mix", "Morandi, Rls", 211),
            ("Angels (Love Is The Answer)", "Morandi", 225),
            ("Never Gonna Give You Up (Official Video)", "RickAstleyVEVO", 213),
            ("Bohemian Rhapsody - Remastered 2011", "Queen", 354),
            ("Prayer in C - Robin Schulz Radio Edit", "Lilly Wood and The Prick, Robin Schulz", 189),
            ("Parostatek", "Krzysztof Krawczyk", 251),
            ("Małomiasteczkowy", "Dawid Podsiadło", 203),
            ("Espresso", "Sabrina Carpenter", 175),
            ("The Fate of Ophelia", "Taylor Swift", 226),
            ("Stereo Love", "Edward Maya, Vika Jigulina", 184),
            ("Children", "Robert Miles", 241),
            ("No such song at all 4711", "Nobody 4711", 200),
        ] {
            let (mut n, t0) = (0, Instant::now());
            let (mut all_at_once, mut lines) = (ahead(t, a, s, true), None);
            let w = ask(t, a, s, true, &mut |u| { n += 1; all_at_once(u) }, &mut |_| lines = Some(t0.elapsed().as_secs_f32()));
            let said = match &w {
                Ok(Words::Sung(l)) => format!("{} lines, {} words, {} with others behind", l.lines.len(), l.sings.iter().map(|s| s.words.len()).sum::<usize>(), l.sings.iter().filter(|s| s.back.is_some()).count()),
                Ok(Words::Lines(l)) => format!("{} lines, timed", l.len()),
                Ok(Words::Loose(l)) => format!("{} lines of another version", l.len()),
                other => format!("{other:?}"),
            };
            let rushed = w.as_ref().ok().and_then(Words::sheet).map_or(0, |s| rushed(s.0));
            println!("{t} | {a}: {said}; {rushed} rushed; {n} requests, lines after {lines:.2?} s, all after {:.2} s", t0.elapsed().as_secs_f32());
            all.push(w);
        }
        // Word by word; the remix has the original's lines, unlit; no song nothing.
        assert!(matches!(all[0], Ok(Words::Sung(_))) && matches!(all[1], Ok(Words::Loose(_))));
        assert_eq!(all.last(), Some(&Ok(Words::None)));
    }

    #[test]
    fn titles_lose_only_what_video_sites_add() {
        for (t, want) in [
            ("Song (Official Video)", "Song"), ("Song [Official Audio] (4K)", "Song"), ("Song (Live)", "Song (Live)"),
            ("Song (feat. X) (Lyric Video)", "Song (feat. X)"), ("(Official)", "(Official)"), ("Plain", "Plain"), ("Odd (", "Odd ("),
        ] {
            assert_eq!(plain_title(t), want);
        }
    }
}
