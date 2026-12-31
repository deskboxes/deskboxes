//! The clipboard's history on disk: `history.dat` with everything there is to say about the items,
//! and a file for each picture and long text (`<id>.dat`). All of them are encrypted for this Windows
//! user (DPAPI), so another account or another PC cannot read them.

use super::{Content, Item, Picture};
use deskboxes_core::persist::write_atomic;
use serde_json::{json, Value};
use std::collections::{HashSet, VecDeque};
use std::path::{Path, PathBuf};

const INDEX: &str = "history.dat";
/// Since when nothing uses the history (seconds since 1970), while nothing does.
const UNUSED: &str = "unused";
/// A longer text has a file of its own: the index is written again with every copy.
const LONG: usize = 4096;
/// How long a history nothing uses any more is kept.
const UNUSED_S: u64 = 7 * 86_400;

fn seal(bytes: &[u8]) -> Option<Vec<u8>> {
    super::super::github::dpapi(bytes, true)
}

fn unseal(path: &Path) -> Option<Vec<u8>> {
    super::super::github::dpapi(&std::fs::read(path).ok()?, false)
}

pub(super) struct Store {
    dir: PathBuf,
}

impl Store {
    pub fn new(dir: &Path) -> Store {
        Store { dir: dir.into() }
    }

    fn file(&self, id: u64) -> PathBuf {
        self.dir.join(format!("{id:016x}.dat"))
    }

    /// Keep `bytes` as item `id`'s own file.
    pub fn put(&self, id: u64, bytes: &[u8]) -> bool {
        let Some(sealed) = seal(bytes) else { return false };
        write_atomic(&self.file(id), &sealed).inspect_err(|e| log::warn!("clipboard: an item was not saved: {e}")).is_ok()
    }

    pub fn get(&self, id: u64) -> Option<Vec<u8>> {
        unseal(&self.file(id))
    }

    #[cfg(test)]
    pub fn load(&self) -> VecDeque<Item> { self.load_checked().unwrap() }

    /// Missing is a new history; an inaccessible index must never authorize a replacement/sweep.
    pub fn load_checked(&self) -> std::io::Result<VecDeque<Item>> {
        let bytes = match std::fs::read(self.dir.join(INDEX)) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(VecDeque::new()),
            Err(e) => return Err(e),
        };
        let Some(all) = super::super::github::dpapi(&bytes, false).and_then(|b| serde_json::from_slice::<Value>(&b).ok()) else {
            // Existing recovery policy for a genuinely damaged index, not an I/O failure.
            log::warn!("clipboard: the saved history can't be decoded; a new one is begun");
            return Ok(VecDeque::new());
        };
        let mut seen = HashSet::new();
        let mut out = VecDeque::new();
        for v in all["items"].as_array().into_iter().flatten() {
            // An inaccessible long-text payload isn't a missing/corrupt item either. Don't sweep
            // it just because another process has the file open. Read it once, not as preflight.
            let long = if v["long"] == true {
                let Some(id) = v["id"].as_u64() else { continue };
                match std::fs::read(self.file(id)) {
                    Ok(bytes) => super::super::github::dpapi(&bytes, false).and_then(|b| String::from_utf8(b).ok()),
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
                    Err(e) => return Err(e),
                }
            } else { None };
            if let Some(i) = self.item(v, long).filter(|i| seen.insert(i.id)) { out.push_back(i); }
        }
        Ok(out)
    }

    fn item(&self, v: &Value, long: Option<String>) -> Option<Item> {
        let id = v["id"].as_u64()?;
        let content = if let Some(t) = v["text"].as_str() {
            Content::Text(t.into())
        } else if v["long"] == true {
            Content::Text(long?)
        } else if let Some(files) = v["files"].as_array() {
            let files: Vec<String> = files.iter().filter_map(|f| f.as_str().map(Into::into)).collect();
            (!files.is_empty()).then_some(Content::Files(files))?
        } else {
            let n = |i: usize| v["picture"][i].as_u64();
            let size = (u32::try_from(n(0)?).ok()?, u32::try_from(n(1)?).ok()?);
            self.file(id).exists().then_some(())?;
            Content::Picture(Picture { size, len: usize::try_from(n(2)?).ok()?, hash: n(3)?, png: None })
        };
        let app = v["app"].as_str().map(|p| super::app_info(p, v["name"].as_str()));
        Some(Item { id, content, thumb: None, plain: false, pinned: v["pinned"] == true, at: v["at"].as_u64()?, amount: v["amount"].as_u64().unwrap_or(0), app })
    }

    /// Save it all, and take away the files of what is no longer in it.
    pub fn save(&self, items: &VecDeque<Item>) -> bool {
        let mut keep = HashSet::new();
        let list: Vec<Value> = items
            .iter()
            .filter_map(|i| {
                let mut v = json!({ "id": i.id, "at": i.at, "amount": i.amount, "pinned": i.pinned });
                if let Some(a) = &i.app {
                    v["app"] = a.path.clone().into();
                    v["name"] = a.name.clone().into();
                }
                match &i.content {
                    Content::Text(t) if t.len() <= LONG => v["text"] = t.clone().into(),
                    Content::Text(t) => {
                        keep.insert(i.id);
                        (self.file(i.id).exists() || self.put(i.id, t.as_bytes())).then_some(())?;
                        v["long"] = true.into();
                    }
                    Content::Files(f) => v["files"] = f.clone().into(),
                    // (One that could not be put on disk is only in memory.)
                    Content::Picture(p) => {
                        p.png.is_none().then_some(())?;
                        keep.insert(i.id);
                        v["picture"] = json!([p.size.0, p.size.1, p.len, p.hash]);
                    }
                }
                Some(v)
            })
            .collect();
        let Some(sealed) = serde_json::to_vec(&json!({ "v": 1, "items": list })).ok().and_then(|b| seal(&b)) else { return false };
        if let Err(e) = write_atomic(&self.dir.join(INDEX), &sealed) {
            log::warn!("clipboard: the history was not saved: {e}");
            return false;
        }
        self.sweep(&keep);
        true
    }

    /// Only the files of the items in `keep` stay.
    fn sweep(&self, keep: &HashSet<u64>) {
        for f in std::fs::read_dir(&self.dir).into_iter().flatten().flatten() {
            let name = f.file_name();
            let id = name.to_str().and_then(|n| n.strip_suffix(".dat")).filter(|n| n.len() == 16).and_then(|n| u64::from_str_radix(n, 16).ok());
            if id.is_some_and(|id| !keep.contains(&id)) {
                let _ = std::fs::remove_file(f.path());
            }
        }
    }

    /// Nothing of it stays on disk. (Only files of ours go, so the folder too when it had no others.)
    pub fn clear(&self) {
        self.sweep(&HashSet::new());
        for f in [INDEX, UNUSED] {
            let _ = std::fs::remove_file(self.dir.join(f));
        }
        let _ = std::fs::remove_dir(&self.dir);
    }

    /// Something shows the history (again).
    pub fn used(&self) {
        let _ = std::fs::remove_file(self.dir.join(UNUSED));
    }

    /// Nothing shows it, neither a widget nor the shortcut's window: gone after a week of that. (At
    /// once would be too soon: Undo brings a removed widget back, and another screen has a layout of
    /// its own.)
    pub fn unused(&self, now: u64) {
        if !self.dir.join(INDEX).exists() {
            return;
        }
        let mark = self.dir.join(UNUSED);
        match std::fs::read_to_string(&mark).ok().and_then(|t| t.trim().parse::<u64>().ok()) {
            // (A clock set back begins the week again.)
            Some(since) if since <= now => {
                if now - since >= UNUSED_S {
                    log::info!("clipboard: nothing used the saved history for a week, so it is deleted");
                    self.clear();
                }
            }
            _ => {
                let _ = std::fs::write(&mark, now.to_string());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{picture, text};
    use super::*;

    fn fresh(name: &str) -> (Store, PathBuf) {
        let dir = std::env::temp_dir().join(format!("deskboxes-clip-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        (Store::new(&dir), dir)
    }

    fn files(dir: &Path) -> usize {
        std::fs::read_dir(dir).map_or(0, |d| d.count())
    }

    #[test]
    fn a_history_comes_back_as_it_was() {
        let (s, dir) = fresh("back");
        let long = "Zażółć gęślą jaźń 🙂 ".repeat(900);
        let mut all: VecDeque<Item> = [text(9, "short\nsecret-word"), text(7, &long), picture(5, &[1, 2, 3]), Item { content: Content::Files(vec![r"C:\a b\ż.txt".into(), r"C:\c".into()]), ..text(3, "") }].into();
        all[0].pinned = true;
        all[1].app = Some(super::super::app_info(r"C:\none\App.exe", Some("An app")));
        assert!(s.put(5, &[1, 2, 3]));
        if let Content::Picture(p) = &mut all[2].content {
            p.png = None;
        }
        assert!(s.save(&all));
        let back = s.load();
        assert_eq!(back.iter().map(|i| (i.id, i.pinned, i.at, i.amount)).collect::<Vec<_>>(), all.iter().map(|i| (i.id, i.pinned, i.at, i.amount)).collect::<Vec<_>>());
        assert!(back.iter().zip(&all).all(|(a, b)| a.content == b.content));
        assert_eq!(back[1].app.as_ref().map(|a| (a.path.as_str(), a.name.as_str())), Some((r"C:\none\App.exe", "An app")));
        assert_eq!(s.get(5).as_deref(), Some(&[1u8, 2, 3][..]));
        // Nothing of it can be read in the files.
        for f in std::fs::read_dir(&dir).unwrap().flatten() {
            let bytes = std::fs::read(f.path()).unwrap();
            assert!(!bytes.windows(11).any(|w| w == b"secret-word") && !bytes.windows(3).any(|w| w == b"App"), "{:?}", f.path());
        }
        // What is taken out takes its file along.
        assert_eq!(files(&dir), 3);
        all.retain(|i| i.id > 7);
        assert!(s.save(&all));
        assert_eq!((files(&dir), s.load().len()), (1, 1));
        s.clear();
        assert!(!dir.exists() && s.load().is_empty());
    }

    #[test]
    fn a_damaged_history_is_no_harm() {
        let (s, dir) = fresh("damaged");
        assert!(s.put(5, &[1]) && s.save(&[Item { content: Content::Picture(Picture { size: (1, 1), len: 1, hash: 1, png: None }), ..text(5, "") }, text(4, "x")].into()));
        // A picture's file is gone: only that item is.
        std::fs::remove_file(s.file(5)).unwrap();
        assert_eq!(s.load().iter().map(|i| i.id).collect::<Vec<_>>(), [4]);
        for bad in [&b""[..], b"x", &[0xff; 4000]] {
            std::fs::write(dir.join(INDEX), bad).unwrap();
            assert!(s.load().is_empty());
        }
        for json in ["{}", "[1]", r#"{"items":[{"id":1},{"id":-1,"text":"a"},{"id":2,"at":1,"files":[]},{"id":3,"at":1,"picture":[1,2]},7]}"#] {
            std::fs::write(dir.join(INDEX), seal(json.as_bytes()).unwrap()).unwrap();
            assert!(s.load().is_empty(), "{json}");
        }
        // Not ours: stays.
        std::fs::write(dir.join("mine.dat"), "x").unwrap();
        s.clear();
        assert_eq!(files(&dir), 1);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn an_unused_history_goes_after_a_week() {
        let (s, dir) = fresh("unused");
        s.unused(1000);
        assert!(!dir.exists());
        assert!(s.save(&[text(1, "x")].into()));
        s.unused(1000);
        s.unused(1000 + UNUSED_S - 1);
        assert_eq!(s.load().len(), 1);
        // Used again in between: the week begins anew.
        s.used();
        s.unused(1000 + UNUSED_S);
        s.unused(1000 + UNUSED_S + 5);
        assert_eq!(s.load().len(), 1);
        s.unused(1000 + 2 * UNUSED_S);
        assert!(!dir.exists());
    }
}
