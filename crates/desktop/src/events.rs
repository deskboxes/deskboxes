//! Worker → UI thread events: a queue plus one posted message to wake the UI thread.

use deskboxes_core::snapshot::IconImage;
use deskboxes_core::Item;
use deskboxes_shell::view::NativeView;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::Mutex;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, PBT_APMRESUMEAUTOMATIC, PBT_POWERSETTINGCHANGE, WM_APP, WM_POWERBROADCAST, WM_TIMECHANGE};

pub const WM_APP_EVENTS: u32 = WM_APP + 1;
pub const WM_APP_DRAW: u32 = WM_APP + 2;
/// Give the focus back to a name field that just opened (see WM_KILLFOCUS).
pub const WM_APP_REFOCUS: u32 = WM_APP + 3;
/// The icon name field (lParam: its text box) is done: wParam 1 commit (Enter), 0 cancel (Esc), 2 it
/// lost the focus, 3 the next icon's name (Tab), 4 the one before.
pub const WM_APP_RENAME_END: u32 = WM_APP + 6;
/// Open the folder picker asked for (folder boxes), outside the App's borrow.
pub const WM_APP_PICKFOLDER: u32 = WM_APP + 7;
/// A widget's text box (a note, a task) is done: wParam 1 Enter, 0 Esc, 2 it lost the focus. lParam is the child HWND.
pub const WM_APP_WEDIT_END: u32 = WM_APP + 12;
/// Settings › Export (wParam 0) or Import (1): the file dialog, outside the App's borrow.
pub const WM_APP_TRANSFER: u32 = WM_APP + 9;
/// The wheel turned while something is dragged over a box (from the drag's mouse hook).
pub const WM_APP_DRAGWHEEL: u32 = WM_APP + 8;
/// Explorer's menu asked for closed (wParam 1) or could not show (0): see `App::nilesoft_menu`.
pub const WM_APP_NILESOFT: u32 = WM_APP + 10;
/// Something was picked in Explorer's menu: lParam = Box<nilesoft::Pick> (`App::explorer_pick`).
pub const WM_APP_EXPLORER_PICK: u32 = WM_APP + 11;
/// The graphics device is gone (`device.rs`); wParam 1: taken as gone (a fixture's tests).
pub const WM_APP_DEVICE_LOST: u32 = WM_APP + 13;
/// Something about the windows behind the desktop has changed (`live.rs`).
pub const WM_APP_LIVE: u32 = WM_APP + 14;
/// The compositor has put the glass over a live wallpaper on screen (`App::frost`).
pub const WM_APP_GLASS: u32 = WM_APP + 15;
/// The live wallpaper under Glass has a new picture (`App::wall_moved`).
pub const WM_APP_LIQUID: u32 = WM_APP + 17;
/// The keyboard went to a window of the desktop, or away, while the App was busy: it looks now. wParam 1: Explorer
/// gave it to its own icons (`watch_keys`).
pub const WM_APP_FOCUS: u32 = WM_APP + 18;
/// File types changed (`icons::watch_types`).
pub const WM_APP_TYPES: u32 = WM_APP + 16;
/// The wallpaper settings in the registry changed (see `watch_wallpaper`).
pub const WM_APP_WALLPAPER: u32 = WM_APP + 4;

/// Tell `hwnd` whenever HKCU\Control Panel\Desktop changes (the wallpaper, its layout, a
/// slideshow): Windows does not always broadcast WM_SETTINGCHANGE for a new wallpaper.
/// Another window came to the front (see `watch_foreground`); lParam = that window.
pub const WM_APP_FOREGROUND: u32 = WM_APP + 5;
/// An owned time/resume/display notification is pending; no raw Windows payload is replayed.
pub const WM_APP_SYSTEM_STATE: u32 = WM_APP + 19;

thread_local! {
    // A shell call can pump messages while the UI thread still has App borrowed. These
    // notifications refer to state kept elsewhere (e.g. Queue::events). Their senders
    // suppress further wakes until the first is handled. Keep one of each until then.
    static DEFERRED: std::cell::RefCell<Vec<(u32, WPARAM, LPARAM)>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// State copied from synchronous time/power notifications, never their borrowed payload.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct SystemChanges {
    pub clock_changed: bool,
    pub resumed: bool,
    pub check_energy: bool,
    pub display_off: Option<bool>,
}

impl SystemChanges {
    fn record_power(&mut self, display_off: Option<bool>) {
        self.check_energy = true;
        if display_off.is_some() {
            self.display_off = display_off;
        }
    }
}

thread_local! {
    static SYSTEM_CHANGES: std::cell::RefCell<SystemChanges> = const {
        std::cell::RefCell::new(SystemChanges {
            clock_changed: false, resumed: false, check_energy: false, display_off: None,
        })
    };
}

pub fn is_system_notification(m: u32, w: WPARAM) -> bool {
    m == WM_TIMECHANGE || (m == WM_POWERBROADCAST
        && matches!(w.0 as u32, PBT_APMRESUMEAUTOMATIC | PBT_POWERSETTINGCHANGE))
}

/// Called only after App is available. If it is already taking this state, a queued wake
/// is unnecessary. A previously posted wake will harmlessly find no pending changes.
pub fn take_system_changes() -> SystemChanges {
    DEFERRED.with(|q| q.borrow_mut().retain(|e| e.0 != WM_APP_SYSTEM_STATE));
    SYSTEM_CHANGES.with(|q| std::mem::take(&mut *q.borrow_mut()))
}

pub fn defer(m: u32, w: WPARAM, l: LPARAM) {
    // A power-setting message's pointer is only valid during its original synchronous callback.
    // Copy any changed display state now (and update seen's process state), then coalesce owned
    // changes until App can apply them. All arrivals, including those with App available, use
    // this path so an old deferred display change cannot overwrite a newer one.
    let (m, w, l) = if is_system_notification(m, w) {
        let power = m == WM_POWERBROADCAST && w.0 as u32 == PBT_POWERSETTINGCHANGE;
        let display = if power { crate::seen::display_setting(l) } else { None };
        let _ = SYSTEM_CHANGES.try_with(|q| {
            let mut q = q.borrow_mut();
            if m == WM_TIMECHANGE {
                q.clock_changed = true;
            } else if power {
                q.record_power(display);
            } else {
                q.resumed = true;
            }
        });
        (WM_APP_SYSTEM_STATE, WPARAM(0), LPARAM(0))
    } else {
        (m, w, l)
    };
    // Never replay input, pointers or synchronous Windows requests. The two wallpaper
    // messages have separate jobs: a picture arrived, or the compositor cleared a pane.
    match (m, w.0) {
        (WM_APP_EVENTS | WM_APP_DRAW | WM_APP_FOREGROUND | WM_APP_DEVICE_LOST | WM_APP_GLASS | WM_APP_LIVE | WM_APP_SYSTEM_STATE, 0)
        | (WM_APP_LIQUID | WM_APP_FOCUS | WM_APP_WALLPAPER, 0 | 1) => {}
        _ => return,
    }
    let _ = DEFERRED.try_with(|q| {
        let mut q = q.borrow_mut();
        if let Some(old) = q.iter_mut().find(|e| (e.0, e.1) == (m, w)) {
            old.2 = l;
        } else {
            q.push((m, w, l));
        }
    });
}

/// Only after App is available again. Posting immediately would spin in the nested loop.
pub fn resume(h: HWND) {
    let _ = DEFERRED.try_with(|q| {
        q.borrow_mut().retain(|&(m, w, l)| unsafe { PostMessageW(Some(h), m, w, l) }.is_err());
    });
}

static FG_TARGET: AtomicIsize = AtomicIsize::new(0);

unsafe extern "system" fn on_foreground(_: windows::Win32::UI::Accessibility::HWINEVENTHOOK, _: u32, hwnd: HWND, _: i32, _: i32, _: u32, _: u32) {
    let _ = PostMessageW(Some(HWND(FG_TARGET.load(Ordering::SeqCst) as _)), WM_APP_FOREGROUND, WPARAM(0), LPARAM(hwnd.0 as isize));
}

/// Tell `hwnd` (WM_APP_FOREGROUND) whenever the foreground window changes. Out of context, on
/// this (the UI) thread's message loop.
pub fn watch_foreground(hwnd: HWND) {
    use windows::Win32::UI::Accessibility::SetWinEventHook;
    use windows::Win32::UI::WindowsAndMessaging::{EVENT_SYSTEM_FOREGROUND, WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS};
    FG_TARGET.store(hwnd.0 as isize, Ordering::SeqCst);
    unsafe {
        let h = SetWinEventHook(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND, None, Some(on_foreground), 0, 0, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS);
        if h.is_invalid() {
            log::warn!("foreground hook failed");
        }
    }
}

unsafe extern "system" fn on_keys(_: windows::Win32::UI::Accessibility::HWINEVENTHOOK, _: u32, _: HWND, _: i32, _: i32, _: u32, _: u32) {
    let _ = PostMessageW(Some(HWND(FG_TARGET.load(Ordering::SeqCst) as _)), WM_APP_FOCUS, WPARAM(1), LPARAM(0));
}

/// Tell the window of `watch_foreground` whenever a window of Explorer's gets the keyboard. (Win+D gives it to `desk`, its
/// desktop, from another thread than the desktop's. Again for a new `desk`: the old one's hook goes.)
pub fn watch_keys(desk: HWND) {
    use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
    use windows::Win32::UI::WindowsAndMessaging::{GetWindowThreadProcessId, EVENT_OBJECT_FOCUS, WINEVENT_OUTOFCONTEXT};
    static HOOK: AtomicIsize = AtomicIsize::new(0);
    unsafe {
        let mut explorer = 0u32;
        let thread = GetWindowThreadProcessId(desk, Some(&mut explorer));
        let new = if thread == 0 { HWINEVENTHOOK::default() } else { SetWinEventHook(EVENT_OBJECT_FOCUS, EVENT_OBJECT_FOCUS, None, Some(on_keys), explorer, 0, WINEVENT_OUTOFCONTEXT) };
        if new.is_invalid() {
            log::warn!("not told when Explorer's icons get the keyboard");
        }
        let old = HWINEVENTHOOK(HOOK.swap(new.0 as isize, Ordering::SeqCst) as _);
        if !old.is_invalid() {
            let _ = UnhookWinEvent(old);
        }
    }
}

pub fn watch_wallpaper(hwnd: HWND) {
    let h = hwnd.0 as isize;
    std::thread::spawn(move || unsafe {
        use windows::Win32::System::Registry::*;
        let mut key = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, windows::core::w!(r"Control Panel\Desktop"), None, KEY_NOTIFY, &mut key).is_err() {
            return;
        }
        loop {
            if RegNotifyChangeKeyValue(key, false, REG_NOTIFY_CHANGE_LAST_SET, None, false).is_err() {
                return;
            }
            let _ = PostMessageW(Some(HWND(h as _)), WM_APP_WALLPAPER, WPARAM(0), LPARAM(0));
        }
    });
}

pub enum Ev {
    /// Explorer grid spacing in primary physical pixels, or a temporarily unavailable view.
    GridMetrics(Option<(u32, u32)>),
    /// The update installer asked for from Settings: started (Deskboxes exits for it), or not.
    Installing {
        started: bool,
        relaunch: bool,
        /// Not started though there was one to install (said in a dialog).
        failed: bool,
    },
    Scanned {
        items: Vec<Item>,
        icons: Vec<(u32, IconImage)>,
        native: Option<NativeView>,
        ms: f64,
        first: bool,
        /// Every desktop folder's icons are in it. If not (a folder redirected to a drive that is
        /// not there yet), icons missing from it are not taken for deleted.
        complete: bool,
        resolved: usize,
        /// Icon ids the worker may hand out again without their image (shared icons it keeps
        /// by system icon index, at every size): never let go of.
        keep: Vec<u32>,
    },
    /// The Space preview's file was read (by the number it was asked with).
    Peek(u64, crate::peek::Loaded),
    /// Something changed on disk (watcher) or after one of our operations.
    Rescan,
    /// Windows' icon cache was made again (`App::rebuild_icon_cache`): what was done, or why not.
    IconCacheRebuilt(Result<String, String>),
    /// The step of it now being done (Settings shows it).
    IconCacheStep(&'static str),
    /// Something changed in this folder (its watcher): only it needs listing again.
    DirChanged(String),
    /// (With the host's number, `App::host_count`: one replaced since is let go.)
    HostReady(u32, deskboxes_ipc::HostClient),
    HostMsg(serde_json::Value),
    HostGone(u32),
    /// The updater's status changed (Settings shows it).
    Update,
    /// Explorer's tooltip text for an item (empty: none).
    InfoTip {
        key: deskboxes_core::ItemKey,
        text: String,
    },
    /// A new file operation went through (for undo), with what really happened.
    FileDone {
        op: deskboxes_core::layout::FileOp,
    },
    /// An undo (`undo`) or redo of a file operation finished: what really went through (None:
    /// nothing did).
    FileStepDone {
        op: Option<deskboxes_core::layout::FileOp>,
        undo: bool,
        /// Nothing did, and nothing will: its files are gone.
        gone: bool,
    },
    /// `path` was to have a name another file has (`taken`); `free` is the same with a number.
    NameTaken { path: String, taken: String, free: String },
    /// The files a paste is about to make copies of (`App::await_drop`).
    DropFiles(Vec<String>),
    /// A screen reader puts the focus on an icon of this window (its key).
    FocusIcon(isize, String),
    /// The shell host was started, or could not be.
    HostStarted(std::io::Result<std::process::Child>),
    /// Icons made at another size for boxes (see `views`): (desktop icon id, its id at `px`).
    IconsAt {
        px: u32,
        map: Vec<(u32, u32)>,
        icons: Vec<(u32, IconImage)>,
    },
    /// Game covers read (see `covers`): Steam app id, its cover if there is one.
    Covers(Vec<(u32, Option<IconImage>)>),
    /// Pictures are being made after a scan (true) or all are made (false): while they are,
    /// the items in view are asked for first (`Req::PicturesFirst`).
    PicturesPending(bool),
    /// Pictures made after the scan that listed their items (`worker::spawn_pictures`):
    /// (parsing name, its icon id now), and the new icons.
    Pictures {
        items: Vec<(String, u32)>,
        icons: Vec<(u32, IconImage)>,
    },
    /// A widget's weather, prices, places or pictures (`widgets::data`).
    Widget(crate::widgets::Got),
}

struct Queue {
    events: Vec<Ev>,
    target: isize,
    posted: bool,
}

static QUEUE: Mutex<Queue> = Mutex::new(Queue { events: Vec::new(), target: 0, posted: false });

impl Queue {
    fn wake(&mut self) {
        if !self.posted && self.target != 0 && !self.events.is_empty() {
            self.posted = unsafe { PostMessageW(Some(HWND(self.target as _)), WM_APP_EVENTS, WPARAM(0), LPARAM(0)).is_ok() };
        }
    }
}

pub fn set_target(h: HWND) {
    let mut q = QUEUE.lock().unwrap_or_else(|p| p.into_inner());
    if q.target != h.0 as isize {
        q.target = h.0 as isize;
        q.posted = false;
    }
    q.wake();
}

pub fn post(ev: Ev) {
    let mut q = QUEUE.lock().unwrap_or_else(|p| p.into_inner());
    q.events.push(ev);
    q.wake();
}

pub fn take() -> Vec<Ev> {
    let mut q = QUEUE.lock().unwrap_or_else(|p| p.into_inner());
    q.posted = false;
    std::mem::take(&mut q.events)
}

#[cfg(test)]
mod system_wake_tests {
    use super::*;
    use windows::Win32::System::Power::POWERBROADCAST_SETTING;
    use windows::Win32::System::SystemServices::GUID_POWER_SAVING_STATUS;
    use windows::Win32::UI::WindowsAndMessaging::{PBT_APMRESUMEAUTOMATIC, PBT_POWERSETTINGCHANGE, WM_POWERBROADCAST, WM_TIMECHANGE};

    #[test]
    fn nested_system_notifications_keep_one_pointer_free_wake() {
        // Only the production re-entry deferral gate: no HWND, message loop, shell,
        // render device or real power event. The stack payload dies before inspection.
        DEFERRED.with(|q| q.borrow_mut().clear());
        for _ in 0..3 {
            defer(WM_TIMECHANGE, WPARAM(0), LPARAM(0));
            defer(WM_POWERBROADCAST, WPARAM(PBT_APMRESUMEAUTOMATIC as usize), LPARAM(0));
            let payload = POWERBROADCAST_SETTING {
                PowerSetting: GUID_POWER_SAVING_STATUS,
                DataLength: 1,
                Data: [1],
            };
            defer(WM_POWERBROADCAST, WPARAM(PBT_POWERSETTINGCHANGE as usize), LPARAM((&payload as *const POWERBROADCAST_SETTING) as isize));
        }
        let queued = DEFERRED.with(|q| std::mem::take(&mut *q.borrow_mut()));
        assert_eq!(queued, vec![(WM_APP_SYSTEM_STATE, WPARAM(0), LPARAM(0))],
            "system notifications must survive a busy App as one pointer-free wake");
        assert_eq!(take_system_changes(), SystemChanges {
            clock_changed: true, resumed: true, check_energy: true, display_off: None,
        });
        assert_eq!(take_system_changes(), SystemChanges::default());
    }

    #[test]
    fn pending_power_state_uses_latest_explicit_display_change() {
        let mut pending = SystemChanges { clock_changed: true, resumed: true, ..Default::default() };
        pending.record_power(Some(true));
        pending.record_power(None); // Energy saver does not replace the known display state.
        assert_eq!(pending.display_off, Some(true));
        pending.record_power(Some(false));
        pending.record_power(None);
        assert_eq!(pending, SystemChanges {
            clock_changed: true, resumed: true, check_energy: true, display_off: Some(false),
        });
    }

    #[test]
    fn console_display_values_are_copied_before_payload_dies() {
        use windows::Win32::System::SystemServices::GUID_CONSOLE_DISPLAY_STATE;
        DEFERRED.with(|q| q.borrow_mut().clear());
        let before = crate::seen::display_off();
        let force_on = cfg!(debug_assertions) && std::env::var_os("DBX_DISPLAY_ON").is_some();
        let notify = |value| {
            let payload = POWERBROADCAST_SETTING {
                PowerSetting: GUID_CONSOLE_DISPLAY_STATE,
                DataLength: 1,
                Data: [value],
            };
            defer(WM_POWERBROADCAST, WPARAM(PBT_POWERSETTINGCHANGE as usize), LPARAM((&payload as *const POWERBROADCAST_SETTING) as isize));
        };
        // Fake, stack-owned notification data only: no power broadcast or OS API.
        notify(0);
        let after_off = crate::seen::display_off();
        notify(1);
        let after_on = crate::seen::display_off();
        let copied = take_system_changes();
        if before && !force_on {
            notify(0);
            let _ = take_system_changes();
        }
        assert_eq!(after_off, !force_on);
        assert!(!after_on);
        assert!(copied.check_energy);
        assert_eq!(copied.display_off, if force_on && !before { None } else { Some(false) });
    }

    #[test]
    fn consuming_system_state_does_not_discard_unrelated_wakes() {
        DEFERRED.with(|q| q.borrow_mut().clear());
        defer(WM_APP_EVENTS, WPARAM(0), LPARAM(0));
        defer(WM_TIMECHANGE, WPARAM(0), LPARAM(0));
        assert!(take_system_changes().clock_changed);
        assert_eq!(take_system_changes(), SystemChanges::default());
        let queued = DEFERRED.with(|q| std::mem::take(&mut *q.borrow_mut()));
        assert_eq!(queued, vec![(WM_APP_EVENTS, WPARAM(0), LPARAM(0))]);
    }
}
