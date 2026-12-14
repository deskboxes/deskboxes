//! Windows' icon cache made again (Settings › General › Advanced): when the icons Windows hands out
//! are old (an app's new icon not shown), its cache files are the cause, and Explorer holds them
//! open. Explorer is asked to exit (its own Exit Explorer, as Ctrl+Shift+right-click on the taskbar
//! offers), anything of it still running after 3 s is ended, the files are deleted, and Explorer is
//! started again; every program is then told that icons changed. Folder windows close; the taskbar
//! is gone for a few seconds. (The Restart Manager was tried first: it waited ~25 s for Explorer's
//! process to end after its windows were long gone.)

use std::path::PathBuf;
use std::time::{Duration, Instant};
use windows::core::{w, BOOL, PCSTR};
use windows::Win32::Foundation::*;
use windows::Win32::System::Diagnostics::ToolHelp::*;
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::Win32::System::RemoteDesktop::ProcessIdToSessionId;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Shell::{SHChangeNotify, SHCNE_ASSOCCHANGED, SHCNF_IDLIST};
use windows::Win32::UI::WindowsAndMessaging::{FindWindowExW, FindWindowW, PostMessageW, WM_CLOSE, WM_USER};

/// What was done, for the log.
#[derive(Debug, Default)]
pub struct Rebuilt {
    pub explorers: usize,
    /// Explorer processes still running 3 s after being asked to exit, ended.
    pub ended: usize,
    pub deleted: usize,
    /// Cache files Windows would not let go of (made again anyway when Explorer asks for them).
    pub kept: Vec<String>,
    /// Started by us (not by Windows).
    pub started_by_us: bool,
    /// Time of each step, ms: exit, delete, taskbar back.
    pub ms: [u32; 3],
}

/// The step being done, for Settings to show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Closing,
    Deleting,
    Starting,
}

/// The cache files: `%LOCALAPPDATA%\Microsoft\Windows\Explorer\iconcache_*.db` and the old
/// `%LOCALAPPDATA%\IconCache.db`.
fn cache_files() -> Vec<PathBuf> {
    let Some(local) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from) else { return vec![] };
    let mut v: Vec<PathBuf> = std::fs::read_dir(local.join(r"Microsoft\Windows\Explorer"))
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.to_ascii_lowercase().starts_with("iconcache_") && n.to_ascii_lowercase().ends_with(".db")))
        .collect();
    let old = local.join("IconCache.db");
    if old.exists() {
        v.push(old);
    }
    v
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
    let mut out = Rebuilt::default();
    unsafe {
        // 1. Explorer asked to exit, ended if it has not after 3 s.
        step(Step::Closing);
        let t = Instant::now();
        let procs: Vec<HANDLE> = explorers().into_iter().filter_map(|id| OpenProcess(PROCESS_SYNCHRONIZE | PROCESS_TERMINATE, false, id).ok()).collect();
        out.explorers = procs.len();
        // (WM_USER + 436: the taskbar's Exit Explorer.)
        if let Some(tray) = taskbar() {
            let _ = PostMessageW(Some(tray), WM_USER + 436, WPARAM(0), LPARAM(0));
        }
        // (Folder windows of their own process: asked to close too.)
        let mut folder = FindWindowExW(None, None, w!("CabinetWClass"), None).ok();
        while let Some(h) = folder.filter(|h| !h.is_invalid()) {
            let _ = PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0));
            folder = FindWindowExW(None, Some(h), w!("CabinetWClass"), None).ok();
        }
        let gone = |h: &HANDLE| WaitForSingleObject(*h, 0) == WAIT_OBJECT_0;
        wait_until(Duration::from_secs(3), || procs.iter().all(gone));
        for h in &procs {
            if !gone(h) {
                let _ = TerminateProcess(*h, 1);
                out.ended += 1;
            }
        }
        wait_until(Duration::from_secs(2), || procs.iter().all(gone));
        for h in procs {
            let _ = CloseHandle(h);
        }
        out.ms[0] = t.elapsed().as_millis() as u32;

        // 2. The files deleted (let go of a moment after the process is gone).
        step(Step::Deleting);
        let t = Instant::now();
        let mut left = vec![];
        wait_until(Duration::from_secs(2), || {
            let files = cache_files();
            left = files.iter().filter(|p| std::fs::remove_file(p).is_err()).cloned().collect();
            out.deleted += files.len() - left.len();
            left.is_empty()
        });
        out.kept = left.iter().map(|p| p.display().to_string()).collect();
        out.ms[1] = t.elapsed().as_millis() as u32;

        // 3. Explorer started again, unless Windows did (a second one started while a shell runs
        // would only open a folder window).
        step(Step::Starting);
        let t = Instant::now();
        if !wait_until(Duration::from_millis(300), || taskbar().is_some() || !explorers().is_empty()) {
            let windir = std::env::var("WINDIR").unwrap_or_else(|_| r"C:\Windows".into());
            out.started_by_us = std::process::Command::new(PathBuf::from(windir).join("explorer.exe")).spawn().is_ok();
        }
        let back = wait_until(Duration::from_secs(15), || taskbar().is_some());
        out.ms[2] = t.elapsed().as_millis() as u32;
        // Every program's own copy of the icons dropped (Explorer's new cache is made as it goes).
        SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None);
        file_icon_init();
        if !back {
            return Err(format!("the taskbar did not come back in 15 s: {out:?}"));
        }
    }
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
