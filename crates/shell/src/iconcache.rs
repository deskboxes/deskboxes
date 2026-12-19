//! Windows' thumbnail and icon caches made again (Settings › General › Advanced). Folder previews
//! live in the thumbnail cache, even when they look like plain folder icons. When the icons Windows hands out
//! are old (an app's new icon not shown), its cache files are the cause, and Explorer holds them
//! open. Explorer is asked to exit (its own Exit Explorer, as Ctrl+Shift+right-click on the taskbar
//! offers), anything of it still running after 3 s is ended, the files are deleted, and Explorer is
//! started again; every program is then told that icons changed. Folder windows close; the taskbar
//! is gone for a few seconds. (The Restart Manager was tried first: it waited ~25 s for Explorer's
//! process to end after its windows were long gone.)

use std::io;
use std::path::PathBuf;
use std::time::{Duration, Instant};
use windows::core::{w, BOOL, PCSTR};
use windows::Win32::Foundation::*;
use windows::Win32::System::Diagnostics::ToolHelp::*;
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::Win32::System::RemoteDesktop::ProcessIdToSessionId;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::LegacyWindowsEnvironmentFeatures::{IEmptyVolumeCache, IEmptyVolumeCacheCallBack, IEmptyVolumeCacheCallBack_Impl};
use windows::Win32::UI::Shell::{SHChangeNotify, SHCNE_ASSOCCHANGED, SHCNF_IDLIST};
use windows::Win32::UI::WindowsAndMessaging::{FindWindowExW, FindWindowW, GetWindowThreadProcessId, PostMessageW, WM_CLOSE, WM_USER};

/// What was done, for the log.
#[derive(Debug, Default)]
pub struct Rebuilt {
    pub explorers: usize,
    /// Explorer processes still running 3 s after being asked to exit, ended.
    pub ended: usize,
    pub deleted: usize,
    /// Original cache files we could not remove before the shell returned.
    pub kept: Vec<String>,
    /// Started by us (not by Windows).
    pub started_by_us: bool,
    /// Time of each step, ms: exit, delete, taskbar back.
    pub ms: [u32; 3],
}

/// The step being done, for Settings to show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Thumbnails,
    Closing,
    Deleting,
    Starting,
}

// Windows Disk Cleanup's Thumbnails handler releases the shared cache even while
// Explorer has it open. It reports progress through a required callback.
#[windows::core::implement(IEmptyVolumeCacheCallBack)]
struct ThumbnailProgress;

#[allow(non_snake_case)]
impl IEmptyVolumeCacheCallBack_Impl for ThumbnailProgress_Impl {
    fn ScanProgress(&self, _: u64, _: u32, _: &windows::core::PCWSTR) -> windows::core::Result<()> {
        Ok(())
    }

    fn PurgeProgress(&self, _: u64, _: u64, _: u32, _: &windows::core::PCWSTR) -> windows::core::Result<()> {
        Ok(())
    }
}

/// Only the current user's cached thumbnails. Never run other Disk Cleanup handlers.
fn clear_thumbnails() -> windows::core::Result<u64> {
    use windows::core::{GUID, PWSTR};
    use windows::Win32::System::Com::{CoCreateInstance, CoTaskMemFree, CLSCTX_INPROC_SERVER};
    use windows::Win32::System::Registry::*;

    const THUMBNAILS: GUID = GUID::from_u128(0x889900c3_59f3_4c2f_ae21_a409ea01e605);
    let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).filter(|p| p.is_absolute()).ok_or(E_INVALIDARG)?;
    let root = local.ancestors().last().ok_or(E_INVALIDARG)?;
    let volume = crate::wide(&root.to_string_lossy());
    let _com = crate::com_sta_guard();
    unsafe {
        let handler: IEmptyVolumeCache = CoCreateInstance(&THUMBNAILS, None, CLSCTX_INPROC_SERVER)?;
        let mut key = HKEY::default();
        RegOpenKeyExW(HKEY_LOCAL_MACHINE, w!(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\VolumeCaches\Thumbnail Cache"), None, KEY_READ, &mut key).ok()?;
        let (mut name, mut description) = (PWSTR::null(), PWSTR::null());
        let init = handler.Initialize(key, crate::pcw(&volume), &mut name, &mut description, &mut Default::default());
        let _ = RegCloseKey(key);
        CoTaskMemFree(Some(name.0.cast()));
        CoTaskMemFree(Some(description.0.cast()));
        init?;
        let progress: IEmptyVolumeCacheCallBack = ThumbnailProgress.into();
        let mut bytes = 0;
        let result = handler.GetSpaceUsed(&mut bytes, &progress).and_then(|_| handler.Purge(u64::MAX, &progress));
        let _ = handler.Deactivate();
        result.map(|_| bytes)
    }
}

/// The cache files: `%LOCALAPPDATA%\Microsoft\Windows\Explorer\iconcache_*.db` and the old
/// `%LOCALAPPDATA%\IconCache.db`.
fn cache_files() -> io::Result<Vec<PathBuf>> {
    let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).ok_or_else(|| io::Error::other("missing LOCALAPPDATA"))?;
    let mut files = vec![];
    match std::fs::read_dir(local.join(r"Microsoft\Windows\Explorer")) {
        Ok(entries) => {
            for entry in entries {
                let entry = entry?;
                let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
                if name.starts_with("iconcache_") && name.ends_with(".db") {
                    files.push(entry.path());
                }
            }
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    let old = local.join("IconCache.db");
    if old.try_exists()? {
        files.push(old);
    }
    Ok(files)
}

// Retry only the original files that were still locked. Once a path is removed,
// it can already refer to the new shell's cache on the next pass.
fn delete_pending(files: &mut Vec<PathBuf>, mut shell_back: impl FnMut() -> bool, mut remove: impl FnMut(&PathBuf) -> io::Result<()>) -> usize {
    let mut deleted = 0;
    files.retain(|p| {
        if shell_back() {
            return true;
        }
        match remove(p) {
            Ok(()) => {
                deleted += 1;
                false
            }
            Err(e) => e.kind() != io::ErrorKind::NotFound,
        }
    });
    deleted
}

// Windows normally restarts a terminated shell itself. An unrelated folder
// process is never proof that the taskbar has come back.
fn restore_taskbar(forced: bool, mut wait: impl FnMut(Duration) -> bool, start: impl FnOnce() -> bool) -> (bool, bool) {
    let grace = if forced { Duration::from_secs(8) } else { Duration::from_millis(300) };
    if wait(grace) {
        return (true, false);
    }
    let started = start();
    (wait(Duration::from_secs(15)), started)
}

/// This session's Explorer processes (ids).
fn explorers() -> Vec<u32> {
    let mut v = vec![];
    unsafe {
        let mut mine = 0u32;
        let _ = ProcessIdToSessionId(GetCurrentProcessId(), &mut mine);
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return v };
        let mut e = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut ok = Process32FirstW(snap, &mut e).is_ok();
        while ok {
            let n = e.szExeFile.iter().position(|c| *c == 0).unwrap_or(e.szExeFile.len());
            let mut sess = 0u32;
            if String::from_utf16_lossy(&e.szExeFile[..n]).eq_ignore_ascii_case("explorer.exe") && ProcessIdToSessionId(e.th32ProcessID, &mut sess).is_ok() && sess == mine {
                v.push(e.th32ProcessID);
            }
            ok = Process32NextW(snap, &mut e).is_ok();
        }
        let _ = CloseHandle(snap);
    }
    v
}

fn taskbar() -> Option<HWND> {
    unsafe { FindWindowW(w!("Shell_TrayWnd"), None).ok().filter(|h| !h.is_invalid()) }
}

fn wait_until(limit: Duration, mut done: impl FnMut() -> bool) -> bool {
    let t = Instant::now();
    while !done() {
        if t.elapsed() > limit {
            return false;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    true
}

/// Close Explorer, delete Windows' icon cache, start Explorer again; then every program (this one
/// too) is told icons changed. `step` hears each step as it starts. Blocks for a few seconds: not
/// on a window's thread.
pub fn rebuild(step: impl Fn(Step)) -> Result<Rebuilt, String> {
    // Fail before closing anything if we cannot even enumerate the cache.
    let mut left = cache_files().map_err(|e| format!("cannot list icon cache: {e}"))?;
    // Run before closing Explorer so cleanup cannot prolong the missing taskbar.
    // Still rebuild ordinary icons if Windows cannot clear the previews.
    step(Step::Thumbnails);
    let thumbnails = clear_thumbnails();
    match &thumbnails {
        Ok(bytes) => log::info!("thumbnail cache cleared ({bytes} bytes reported by Windows)"),
        Err(e) => log::warn!("thumbnail cleanup failed: {e}"),
    }
    let mut out = Rebuilt::default();
    unsafe {
        // 1. Explorer asked to exit, ended if it has not after 3 s.
        step(Step::Closing);
        let t = Instant::now();
        let procs: Vec<_> = explorers().into_iter().filter_map(|id| OpenProcess(PROCESS_SYNCHRONIZE | PROCESS_TERMINATE, false, id).ok().map(|h| (id, h))).collect();
        let mut shell_id = 0;
        let mut forced = false;
        out.explorers = procs.len();
        // (WM_USER + 436: the taskbar's Exit Explorer.)
        if let Some(tray) = taskbar() {
            GetWindowThreadProcessId(tray, Some(&mut shell_id));
            let _ = PostMessageW(Some(tray), WM_USER + 436, WPARAM(0), LPARAM(0));
        }
        // (Folder windows of their own process: asked to close too.)
        let mut folder = FindWindowExW(None, None, w!("CabinetWClass"), None).ok();
        while let Some(h) = folder.filter(|h| !h.is_invalid()) {
            let _ = PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0));
            folder = FindWindowExW(None, Some(h), w!("CabinetWClass"), None).ok();
        }
        let gone = |(_, h): &(u32, HANDLE)| WaitForSingleObject(*h, 0) == WAIT_OBJECT_0;
        wait_until(Duration::from_secs(3), || procs.iter().all(gone));
        for process @ &(id, h) in &procs {
            if !gone(process) && TerminateProcess(h, 1).is_ok() {
                forced |= id == shell_id || shell_id == 0;
                out.ended += 1;
            }
        }
        wait_until(Duration::from_secs(2), || procs.iter().all(gone));
        for (_, h) in procs {
            let _ = CloseHandle(h);
        }
        out.ms[0] = t.elapsed().as_millis() as u32;

        // 2. The files deleted (let go of a moment after the process is gone).
        step(Step::Deleting);
        let t = Instant::now();
        wait_until(Duration::from_secs(2), || {
            out.deleted += delete_pending(&mut left, || taskbar().is_some(), |p| std::fs::remove_file(p));
            left.is_empty() || taskbar().is_some()
        });
        out.kept = left.iter().map(|p| p.display().to_string()).collect();
        out.ms[1] = t.elapsed().as_millis() as u32;

        // 3. Explorer started again, unless Windows did (a second one started while a shell runs
        // would only open a folder window).
        step(Step::Starting);
        let t = Instant::now();
        let (back, started) = restore_taskbar(
            forced,
            |limit| wait_until(limit, || taskbar().is_some()),
            || {
                let windir = std::env::var("WINDIR").unwrap_or_else(|_| r"C:\Windows".into());
                std::process::Command::new(PathBuf::from(windir).join("explorer.exe")).spawn().is_ok()
            },
        );
        out.started_by_us = started;
        out.ms[2] = t.elapsed().as_millis() as u32;
        // Every program's own copy of the icons dropped (Explorer's new cache is made as it goes).
        SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None);
        file_icon_init();
        if !back {
            return Err(format!("the taskbar did not come back in 15 s: {out:?}"));
        }
    }
    // Even a partial deletion must go through shell recovery before returning.
    if !out.kept.is_empty() {
        return Err(format!("icon cache rebuild incomplete: {out:?}"));
    }
    thumbnails.map_err(|e| format!("thumbnail cache rebuild incomplete: {e}"))?;
    Ok(out)
}

/// This process's copy of Windows' icon list made again (shell32 `FileIconInit`, ordinal 660).
pub fn file_icon_init() {
    unsafe {
        let Ok(m) = LoadLibraryW(w!("shell32.dll")) else { return };
        if let Some(f) = GetProcAddress(m, PCSTR(660usize as *const u8)) {
            let f: unsafe extern "system" fn(BOOL) -> BOOL = std::mem::transmute(f);
            let _ = f(TRUE);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "clears this Windows user's thumbnail cache"]
    fn clear_windows_thumbnails() {
        let bytes = clear_thumbnails().expect("Windows thumbnail cleanup");
        println!("Cleared thumbnail cache ({bytes} bytes reported by Windows)");
    }

    #[test]
    fn delayed_shell_restart_does_not_open_a_folder_window() {
        let (back, started) = restore_taskbar(true, |limit| limit >= Duration::from_secs(3), || panic!("duplicate Explorer"));
        assert!(back && !started);
    }

    #[test]
    fn missing_shell_gets_one_fallback_and_a_readiness_check() {
        for forced in [false, true] {
            let mut waits = 0;
            let (back, started) = restore_taskbar(
                forced,
                |_| {
                    waits += 1;
                    waits == 2
                },
                || true,
            );
            assert!(back && started);
            assert_eq!(waits, 2);
        }
        assert_eq!(restore_taskbar(true, |_| false, || true), (false, true));
    }

    #[test]
    fn only_locked_originals_are_retried_and_only_until_the_taskbar_returns() {
        let mut files = vec![PathBuf::from("first"), PathBuf::from("missing"), PathBuf::from("busy")];
        let count = delete_pending(
            &mut files,
            || false,
            |p| match p.to_str().unwrap() {
                "first" => Ok(()),
                "missing" => Err(io::ErrorKind::NotFound.into()),
                _ => Err(io::ErrorKind::PermissionDenied.into()),
            },
        );
        assert_eq!(count, 1);
        assert_eq!(files, [PathBuf::from("busy")]);
        assert_eq!(delete_pending(&mut files, || true, |_| panic!("shell already running")), 0);
        assert_eq!(files.len(), 1);
        assert_eq!(delete_pending(&mut files, || false, |_| Ok(())), 1);
        assert!(files.is_empty());
    }
}
