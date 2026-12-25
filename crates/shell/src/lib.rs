//! Shell integration for the core (docs/ARCHITECTURE.md §5, §6). Everything here is a thin,
//! documented wrapper over Windows' own APIs: nothing is written into Desktop folders, files are
//! opened with `FILE_READ_ATTRIBUTES` only (no OneDrive hydration), and file changes go through
//! `IFileOperation`.

pub mod children;
pub mod autostart;
pub mod fileops;
pub mod hide;
pub mod iconcache;
pub mod icons;
pub mod items;
pub mod launch;
pub mod nilesoft;
pub mod reg;
pub mod telemetry;
pub mod turnon;
pub mod view;
pub mod wallpaper;
pub mod watch;

use windows::core::{HSTRING, PCWSTR};

pub fn wide(s: &str) -> HSTRING {
    HSTRING::from(s)
}

pub(crate) fn pcw(h: &HSTRING) -> PCWSTR {
    PCWSTR(h.as_ptr())
}

/// What Windows' notifications know Deskboxes by: its name and picture (`HKCU`). The last part is
/// its id.
pub const NOTIFY_KEY: &str = r"Software\Classes\AppUserModelId\Deskboxes.Deskboxes";

/// RAII guard for COM initialization on a thread.
pub struct ComGuard(bool);

impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.0 {
            unsafe {
                windows::Win32::System::Com::CoUninitialize();
            }
        }
    }
}

/// Initialize COM (STA) on the calling thread and uninitialize when dropped.
pub fn com_sta_guard() -> ComGuard {
    let ok = unsafe {
        windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED | windows::Win32::System::Com::COINIT_DISABLE_OLE1DDE).is_ok()
    };
    ComGuard(ok)
}

/// Initialize COM (MTA: Windows Runtime calls that wait) on the calling thread and uninitialize
/// when dropped.
pub fn com_mta() -> ComGuard {
    ComGuard(unsafe { windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED).is_ok() })
}

/// Initialize COM (STA) on the calling thread for its lifetime.
pub fn com_sta() {
    unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED | windows::Win32::System::Com::COINIT_DISABLE_OLE1DDE);
    }
}

/// Tests that press at random (`--no-open`): nothing is opened, only logged.
pub static NO_OPEN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// True (and logged) when nothing is to be opened.
pub fn not_opened(what: &str) -> bool {
    let no = NO_OPEN.load(std::sync::atomic::Ordering::Relaxed);
    if no {
        log::info!("not opened (--no-open): {what}");
    }
    no
}

/// Open the item with its default verb (what a double-click does), on a fresh STA thread so the
/// UI thread never blocks on a shell call.
pub fn open_default(parsing_names: Vec<String>, owner: isize) {
    if not_opened(&parsing_names.join(", ")) {
        return;
    }
    std::thread::spawn(move || unsafe {
        use windows::Win32::UI::Shell::*;
        let _com = com_sta_guard();
        for p in parsing_names {
            let h = wide(&p);
            let mut pidl = std::ptr::null_mut();
            if SHParseDisplayName(pcw(&h), None, &mut pidl, 0, None).is_err() {
                log::warn!("open: cannot parse {p}");
                continue;
            }
            let mut sei = SHELLEXECUTEINFOW {
                cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
                fMask: SEE_MASK_INVOKEIDLIST | SEE_MASK_NOASYNC,
                hwnd: windows::Win32::Foundation::HWND(owner as _),
                lpIDList: pidl as _,
                nShow: windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL.0,
                ..Default::default()
            };
            let r = ShellExecuteExW(&mut sei);
            log::info!("open {p} -> {r:?}");
            windows::Win32::System::Com::CoTaskMemFree(Some(pidl as _));
        }
    });
}
