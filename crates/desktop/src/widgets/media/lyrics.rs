//! The words of the song that plays, line by line as it goes (a Now playing widget's "Lyrics", off
//! until turned on). They come from LRCLIB (lrclib.net), a free library anyone can read, asked
//! once per song by its title, artist and length, and are kept in memory only.

use super::super::data::{enc, post_widget, Got};
use super::super::gfx::{alpha, faded, Face};
use super::super::{on, size_of, Look};
use super::{unix_ms, Playing};
use crate::app::{ease_out, App};
use deskboxes_core::{Rect, Widget};
use deskboxes_render as r;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

const HOST: &str = "lrclib.net";
/// How many songs' words are kept (skipping back does not ask again).
const KEPT: usize = 30;
pub(super) const TURN: &str = "lyric";
const TURN_S: f32 = 0.35;

/// When each line begins (ms), in order; "" where nothing is sung.
pub type Lines = Arc<Vec<(i64, String)>>;

#[derive(Default)]
pub struct Lyrics {
    /// By song: its lines, or none found.
    kept: HashMap<String, Option<Lines>>,
    asking: Option<String>,
    /// The line shown now (of which song).
    at: (String, Option<usize>),
}

pub(super) fn wanted(w: &Widget) -> bool {
    w.kind == "media" && on(w, "lyrics", false) && size_of(w) != "s"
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
        (sec.is_finite() && (0.0..60.0).contains(&sec)).then_some(m.parse::<u32>().ok()? as i64 * 60_000 + (sec * 1000.0).round() as i64)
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
        out.extend(times.into_iter().map(|t| (t, rest.trim().to_string())));
    }
    out.sort_by_key(|l| l.0);
    out
}

fn ask(title: &str, artist: &str, seconds: i64) -> Result<Option<Lines>, String> {
    let get = |url: &str| -> Result<Value, String> {
        let b = crate::update::web_get(url, &[HOST])?;
        serde_json::from_slice(&b).map_err(|e| e.to_string())
    };
    let lines = |v: &Value| v["syncedLyrics"].as_str().map(read).filter(|l| !l.is_empty()).map(Arc::new);
    let song = format!("track_name={}&artist_name={}", enc(title), enc(artist));
    if seconds > 0 {
        match get(&format!("https://{HOST}/api/get?{song}&duration={seconds}")) {
            Ok(v) => {
                if let Some(l) = lines(&v) {
                    return Ok(Some(l));
                }
            }
            Err(e) if e.contains("404") => {}
            Err(e) => return Err(e),
        }
    }
    // Another recording of about the same length (its words come at the same times).
    let v = get(&format!("https://{HOST}/api/search?{song}"))?;
    let near = |x: &&Value| seconds <= 0 || x["duration"].as_f64().is_some_and(|d| (d - seconds as f64).abs() <= 3.0);
    Ok(v.as_array().into_iter().flatten().filter(near).find_map(lines))
}

impl App {
    /// How far the song is, ms.
    fn song_pos(&self, n: &Playing) -> i64 {
        self.wid.media.pending_seek.map_or_else(|| n.position(unix_ms()), |s| s.position(n, Instant::now()))
    }

    fn lyric_lines(&self) -> Option<&Lines> {
        let n = self.wid.media.now.as_ref()?;
        self.wid.media.lyrics.kept.get(&n.track_key)?.as_ref()
    }

    /// Asks for the song's words when a widget shows them, and has those drawn again whose line
    /// changed. Returns when the next one begins.
    pub(in crate::widgets) fn lyrics_tick(&mut self, now: Instant) -> Option<Instant> {
        let mut show = vec![];
        super::super::visit_widget_pages(&self.layout, self.multi_screen(), |w, seen| {
            if seen && wanted(w) {
                show.push((w.id, self.moves(w)));
            }
        });
        if show.is_empty() {
            return None;
        }
        let n = self.wid.media.now.clone().filter(|n| !n.title.is_empty() && !n.artist.is_empty())?;
        let s = &mut self.wid.media.lyrics;
        if !s.kept.contains_key(&n.track_key) {
            // (One song at a time: skipping through a list asks for where it stops. A new song's
            // length comes a moment after its title.)
            if s.asking.is_none() && n.end > 0 {
                s.asking = Some(n.track_key.clone());
                let (key, title, artist, seconds) = (n.track_key.clone(), plain_title(&n.title), n.artist.clone(), (n.end + 500) / 1000);
                let made = std::thread::Builder::new().name("lyrics-fetch".into()).spawn(move || {
                    let res = ask(&title, &artist, seconds);
                    match &res {
                        Ok(l) => log::info!("lyrics: {}", l.as_ref().map_or("none for this song".into(), |l| format!("{} lines", l.len()))),
                        Err(e) => log::warn!("lyrics: {e}"),
                    }
                    post_widget(Got::Lyrics(key, res.unwrap_or(None)));
                });
                if made.is_err() {
                    s.asking = None;
                }
            }
            return None;
        }
        let lines = self.lyric_lines().cloned()?;
        let pos = self.song_pos(&n);
        let at = (n.track_key.clone(), line_at(&lines, pos));
        if self.wid.media.lyrics.at != at {
            let turned = self.wid.media.lyrics.at.0 == at.0;
            self.wid.media.lyrics.at = at.clone();
            for (id, moves) in show {
                self.wid.damage.insert(id);
                if turned && moves {
                    self.reply_animation(id, TURN, TURN_S);
                }
            }
        }
        let next = lines.get(at.1.map_or(0, |i| i + 1))?;
        n.playing.then(|| now + Duration::from_millis((next.0 - pos).clamp(20, 60_000) as u64))
    }

    pub(in crate::widgets) fn lyrics_got(&mut self, key: String, lines: Option<Lines>) {
        let s = &mut self.wid.media.lyrics;
        if s.asking.as_ref() == Some(&key) {
            s.asking = None;
        }
        if s.kept.len() >= KEPT {
            s.kept.clear();
        }
        s.kept.insert(key, lines);
        self.widget_due_all(true);
    }

    /// The line sung now, for a widget with room for one.
    pub(super) fn lyric_now(&self, w: &Widget) -> Option<&str> {
        let lines = self.lyric_lines().filter(|_| wanted(w))?;
        let i = line_at(lines, self.song_pos(self.wid.media.now.as_ref()?))?;
        Some(lines[i].1.as_str()).filter(|t| !t.is_empty())
    }

    pub(super) fn has_lyrics(&self, w: &Widget) -> bool {
        wanted(w) && self.lyric_lines().is_some()
    }

    /// The words around the line sung now, that one bright, going up as the song goes on.
    pub(super) fn paint_lyrics(&self, dc: &r::Dc, w: &Widget, at: Rect, look: &Look) -> r::R<()> {
        const LINE: f32 = 32.0;
        let (Some(lines), Some(n)) = (self.lyric_lines(), self.wid.media.now.as_ref()) else { return Ok(()) };
        let cur = line_at(lines, self.song_pos(n)).map_or(-1.0, |i| i as f32);
        let t = if self.moves(w) { ease_out(self.anim_t(w.id, TURN)) } else { 1.0 };
        let mid = cur - (1.0 - t);
        faded(dc, at, 36.0, true, true, || {
            for (i, (_, text)) in lines.iter().enumerate() {
                let off = i as f32 - mid;
                let y = at.y + at.h / 2.0 + off * LINE;
                if y < at.y - LINE || y > at.bottom() + LINE {
                    continue;
                }
                let near = (1.0 - (i as f32 - cur).abs().min(1.0)) * if t < 1.0 { t } else { 1.0 };
                let text = if text.is_empty() { "♪" } else { text };
                let size = (15.5 * (at.w - 8.0) / self.text_width(text, Face::Text, 15.5, 600).max(1.0)).clamp(11.5, 15.5);
                self.text(dc, text, Face::Text, size, 600, at.x + at.w / 2.0, y + 5.0, 0.5, at.w - 8.0, alpha(look.fg, 0.42 + 0.58 * near))?;
            }
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_are_read_in_order_with_their_times() {
        let l = read("[ar:Someone]\n[00:12.50]first\n[01:02.3][00:20.00] again \n[00:15.00]\nno time\n[99:99.00]bad");
        assert_eq!(l, [(12_500, "first".to_string()), (15_000, String::new()), (20_000, "again".into()), (62_300, "again".into())]);
        assert!(read("words without times").is_empty());
    }

    #[test]
    fn the_line_sung_now() {
        let l = read("[00:10.00]a\n[00:20.00]b");
        assert_eq!([0, 9_999, 10_000, 19_999, 20_000, 500_000].map(|p| line_at(&l, p)), [None, None, Some(0), Some(0), Some(1), Some(1)]);
        assert_eq!(line_at(&[], 5), None);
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
