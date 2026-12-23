//! (Tests: `DBX_MEDIA_SAMPLE` = a folder with `song.json` (title, artist, app, pos and end in ms,
//! playing), `cover.png`, and what the lyrics library would say to a song's name (`answer.json`) and
//! to a search (`search.json`), plays that song instead of looking at what the PC plays, and asks
//! nobody.)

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
        };
        std::thread::spawn(move || {
            let _com = deskboxes_shell::com_mta();
            let art = dir().and_then(|d| std::fs::read(d.join("cover.png")).ok()).and_then(|b| decode_bytes(&b, (640, 640)).ok());
            post_widget(Got::Media { now: Some(now), art: Some(art) });
        });
    });
    true
}

/// The library's answer (None: no sample; an empty one: it knows no such song).
pub(super) fn answer(url: &str) -> Option<Value> {
    dir()?;
    Some(json(if url.contains("/api/search?") { "search.json" } else { "answer.json" }).unwrap_or_default())
}
