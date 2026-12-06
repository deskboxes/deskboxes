//! What a start needs, begun at once: every file read on a thread of its own, and the graphics
//! device made. At sign-in Windows can hold each file a program opens (0.1–0.9 s on the dev PC,
//! until its virus scanner is up): one after another that adds up, side by side it does not.

use crate::app::{self, LAYOUT_NAME};
use crate::{still, update, Args, Paths};
use deskboxes_core::snapshot::Snapshot;
use deskboxes_core::{persist, MonitorLayout, Settings};
use std::thread::{spawn, JoinHandle};
use std::time::Instant;

pub struct Ahead {
    pub device: deskboxes_render::PendingDevice,
    /// Whether there were any yet, and the settings.
    pub settings: JoinHandle<(bool, Settings)>,
    /// An update waits to be installed.
    pub update: JoinHandle<bool>,
    pub layout: JoinHandle<Result<Option<MonitorLayout>, String>>,
    pub snapshot: JoinHandle<Option<Snapshot>>,
}

impl Ahead {
    pub fn begin(args: &Args, paths: &Paths, t0: Instant) -> Ahead {
        // (The picture's window first: the DLLs a first window needs are few, the graphics
        // driver's are many, and Windows loads one program's one after another.)
        if still::wanted(args) {
            still::begin(still::Begin { file: still::file(paths), desktop: !args.window, fixture: still::fixture_of(args), t0, check: args.check_frames });
        }
        let p = paths.settings.clone();
        let settings = spawn(move || (p.exists(), persist::load_settings(&p)));
        let p = paths.update.clone();
        let update = spawn(move || update::has_pending(&p));
        let p = paths.layouts.clone();
        let layout = spawn(move || persist::load_layout_checked(&p, LAYOUT_NAME));
        let p = paths.snapshot.clone();
        let snapshot = spawn(move || std::fs::read(p).ok().and_then(|b| Snapshot::decode(&b)));
        // The wallpaper read and decoded, as small as the glass needs it (Explorer draws it).
        let down = if args.over_wallpaper() { app::BACKDROP_DOWN } else { 1 };
        app::start_wallpaper_prefetch(paths.snapshot.with_file_name("wallpaper.cache"), down);
        // The graphics device, the slow part of starting (the driver: 40 ms, up to 0.8 s at sign-in).
        let device = deskboxes_render::start_device();
        Ahead { device, settings, update, layout, snapshot }
    }
}
