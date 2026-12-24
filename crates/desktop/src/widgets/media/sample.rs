//! (Tests: `DBX_MEDIA_SAMPLE` = a folder with `song.json` (title, artist, app, pos and end in ms,
//! playing), `cover.png`, and what the lyrics libraries would say: LRCLIB to a song's name
//! (`answer.json`) and to a search (`search.json`), lrc.red a file of words (`words.ttml`). It plays
//! that song instead of looking at what the PC plays, and asks nobody. `skips` in `song.json`:
//! [after ms, to ms] each, as the song is skipped in. `videos`: [after ms, title] each, as something
//! without words follows; "" is the song again.)

use super::super::data::{decode_bytes, post_widget, Got};
use super::{unix_ms, Playing};
use serde_json::Value;
use std::path::PathBuf;

fn dir() -> Option<PathBuf> {
    std::env::var_os("DBX_MEDIA_SAMPLE").map(PathBuf::from)
}

fn json(name: &str) -> Option<Value> {
    serde_json::from_slice(&std::fs::read(dir()?.join(name)).ok()?).ok()
}

/// Play it (once). False: no sample asked for.
pub(super) fn play() -> bool {
    static ONCE: std::sync::Once = std::sync::Once::new();
    if dir().is_none() {
        return false;
    }
    ONCE.call_once(|| {
        let s = json("song.json").unwrap_or_default();
        let text = |k: &str| s[k].as_str().unwrap_or("").to_string();
        let now = Playing {
            app: text("app"),
            title: text("title"),
            artist: text("artist"),
            track_key: text("title"),
            playing: s["playing"].as_bool().unwrap_or(true),
            can_prev: true,
            can_next: true,
            can_toggle: true,
            can_seek: true,
            pos: s["pos"].as_i64().unwrap_or(0),
            at: unix_ms(),
            end: s["end"].as_i64().unwrap_or(0),
            start: 0,
            brief: false,
            ..Default::default()
        };
        std::thread::spawn(move || {
            let _com = deskboxes_shell::com_mta();
            let art = dir().and_then(|d| std::fs::read(d.join("cover.png")).ok()).and_then(|b| decode_bytes(&b, (640, 640)).ok());
            post_widget(Got::Media { now: Some(now.clone()), art: Some(art) });
            // (A skip as players tell of it: paused at the new place, then playing again.)
            for skip in s["skips"].as_array().into_iter().flatten() {
                std::thread::sleep(std::time::Duration::from_millis(skip[0].as_u64().unwrap_or(1_000)));
                let to = Playing { pos: skip[1].as_i64().unwrap_or(0), at: unix_ms(), playing: false, brief: true, ..now.clone() };
                post_widget(Got::Media { now: Some(to.clone()), art: None });
                std::thread::sleep(std::time::Duration::from_millis(200));
                post_widget(Got::Media { now: Some(Playing { at: unix_ms(), playing: true, brief: false, ..to }), art: None });
            }
            for next in s["videos"].as_array().into_iter().flatten() {
                std::thread::sleep(std::time::Duration::from_millis(next[0].as_u64().unwrap_or(1_000)));
                let title = next[1].as_str().filter(|t| !t.is_empty()).map_or(now.title.clone(), |t| format!("{t}{VIDEO}"));
                post_widget(Got::Media { now: Some(Playing { at: unix_ms(), pos: 0, track_key: title.clone(), title, ..now.clone() }), art: None });
            }
        });
    });
    true
}

/// What the names of `videos` end in: no library knows them.
const VIDEO: &str = " (clip)";

/// The library's answer (None: no sample; an empty one: it knows no such song).
pub(super) fn answer(url: &str) -> Option<Value> {
    let file = dir()?.join("words.ttml");
    if url.contains("clip") {
        // (As long as it takes to find nothing.)
        std::thread::sleep(std::time::Duration::from_millis(400));
        return Some(Value::Null);
    }
    if url.contains("music.163") {
        return Some(Value::Null);
    }
    if url.ends_with(".ttml") {
        return Some(Value::String(std::fs::read_to_string(file).unwrap_or_default()));
    }
    if url.contains("lrc.red") {
        let s = json("song.json").unwrap_or_default();
        let one = serde_json::json!({ "track_name": s["title"], "artist_name": s["artist"], "duration": s["end"].as_i64().unwrap_or(0) / 1000, "timing_type": "word", "lyricsUrl": "https://lrc.red/s/sample.ttml" });
        return Some(serde_json::json!({ "results": if file.exists() { vec![one] } else { vec![] } }));
    }
    Some(json(if url.contains("/api/search?") { "search.json" } else { "answer.json" }).unwrap_or_default())
}
