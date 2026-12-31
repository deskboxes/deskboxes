//! Directory inventory on the shell worker. A failed enumeration never deletes the last known
//! icons. No Explorer/COM resolution is done here: only the filesystem listing.
use super::dir_key;
use deskboxes_core::Source;
use deskboxes_shell::items::{self, DirSpec, Entry, Filters};
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

#[derive(Default)]
struct Listing {
    entries: Option<Vec<Entry>>,
    failed: bool,
    retry: Option<(Instant, Duration)>,
}

#[derive(Default)]
pub(super) struct Listings(HashMap<String, Listing>);

#[derive(Default)]
pub(super) struct Inventory {
    pub entries: Vec<Entry>,
    pub listed_now: usize,
    /// Every desktop folder's contents are known, from now or before.
    pub complete: bool,
    /// The user's (possibly redirected) desktop could not be enumerated.
    pub away: bool,
}

impl Listings {
    pub fn seed(&mut self, entry: &Entry) {
        let key = dir_key(crate::folderbox::parent_of(&entry.path));
        self.0.entry(key).or_default().entries.get_or_insert_with(Vec::new).push(entry.clone());
    }

    pub fn refresh(&mut self, dirs: &[DirSpec], filters: Filters, scoped: bool, dirty: &HashSet<String>, now: impl Fn() -> Instant) -> Inventory {
        let mut previous = std::mem::replace(&mut self.0, HashMap::with_capacity(dirs.len()));
        let mut inventory = Inventory { complete: true, ..Default::default() };
        for d in dirs {
            let key = dir_key(&d.path.to_string_lossy());
            let mut last = previous.remove(&key).unwrap_or_default();
            // Failure of a folder box must not make every unrelated change on the desktop
            // enumerate it again. Try again on that folder's own notification, on a full scan,
            // or on the next scoped scan after a bounded cooldown. Do not start another timer:
            // a watcher that could not open the folder already retries and notifies us on return.
            // A redirected user desktop still follows the separate, existing away retry policy.
            let retry_due = match last.retry {
                Some((at, _)) if d.source == Source::Folder => now() >= at,
                _ => last.failed || last.entries.is_none(),
            };
            if !scoped || dirty.contains(&key) || retry_due {
                inventory.listed_now += 1;
                let (entries, failed) = items::scan(std::slice::from_ref(d), filters);
                last.failed = !failed.is_empty();
                last.retry = if last.failed && d.source == Source::Folder {
                    let delay = last.retry.map_or(Duration::from_secs(2), |(_, delay)| (delay * 2).min(Duration::from_secs(60)));
                    Some((now() + delay, delay))
                } else {
                    None
                };
                if !last.failed {
                    last.entries = Some(entries);
                } else if let Some(es) = &last.entries {
                    log::warn!("{}: keeping the {} item(s) known from before", d.path.display(), es.len());
                } else {
                    log::warn!("{}: could not be listed, and nothing is known from before", d.path.display());
                }
            }
            if matches!(d.source, Source::User | Source::Fixture) && last.failed {
                inventory.complete &= last.entries.is_some();
                inventory.away = true;
            }
            if let Some(es) = &last.entries {
                inventory.entries.extend(es.iter().cloned());
            }
            self.0.insert(key, last);
        }
        inventory
    }
}

#[cfg(test)]
mod tests;
