//! Windows' icon cache made again (Settings › General › Advanced): when the icons Windows hands out
//! are old (an app's new icon not shown), its cache files are the cause, and Explorer holds them
//! open. Explorer is closed through the Restart Manager (as installers do: it is told to close, not
//! killed), the files are deleted, and Explorer is started again; every program is then told that
//! icons changed. Folder windows close; the taskbar is gone for a few seconds.

use std::path::PathBuf;
use std::time::{Duration, Instant};
use windows::core::{w, BOOL, PCSTR, PWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::System::Diagnostics::ToolHelp::*;
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::Win32::System::RestartManager::*;
use windows::Win32::System::RemoteDesktop::ProcessIdToSessionId;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Shell::{SHChangeNotify, SHCNE_ASSOCCHANGED, SHCNF_IDLIST};
use windows::Win32::UI::WindowsAndMessaging::FindWindowW;

/// What was done, for the log.
#[derive(Debug, Default)]
pub struct Rebuilt {
    pub explorers: usize,
    pub deleted: usize,
    /// Cache files Windows would not let go of (made again anyway when Explorer asks for them).
    pub kept: Vec<String>,
    /// Started by us: the Restart Manager did not bring the taskbar back.
    pub started_by_us: bool,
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

/// This session's Explorer processes, as the Restart Manager names a process (id and start time).
fn explorers() -> Vec<RM_UNIQUE_PROCESS> {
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
                if let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, e.th32ProcessID) {
                    let (mut c, mut x, mut k, mut u) = (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
                    if GetProcessTimes(h, &mut c, &mut x, &mut k, &mut u).is_ok() {
                        v.push(RM_UNIQUE_PROCESS { dwProcessId: e.th32ProcessID, ProcessStartTime: c });
                    }
                    let _ = CloseHandle(h);
                }
            }
            ok = Process32NextW(snap, &mut e).is_ok();
        }
        let _ = CloseHandle(snap);
    }
    v
}

fn taskbar_up() -> bool {
    unsafe { FindWindowW(w!("Shell_TrayWnd"), None).is_ok_and(|h| !h.is_invalid()) }
}

/// Close Explorer, delete Windows' icon cache, start Explorer again; then every program (this one
/// too) is told icons changed. Blocks for a few seconds: not on a window's thread.
pub fn rebuild() -> Result<Rebuilt, String> {
    let mut out = Rebuilt::default();
    let procs = explorers();
    out.explorers = procs.len();
    unsafe {
        let mut session = 0u32;
        let mut key = [0u16; (CCH_RM_SESSION_KEY + 1) as usize];
        let r = RmStartSession(&mut session, None, PWSTR(key.as_mut_ptr()));
        if r != ERROR_SUCCESS {
            return Err(format!("RmStartSession: {}", r.0));
        }
        let res = (|| {
            if !procs.is_empty() {
                let r = RmRegisterResources(session, None, Some(&procs), None);
                if r != ERROR_SUCCESS {
                    return Err(format!("RmRegisterResources: {}", r.0));
                }
                let r = RmShutdown(session, RmForceShutdown.0 as u32, None);
                if r != ERROR_SUCCESS {
                    return Err(format!("RmShutdown: {}", r.0));
                }
            }
            // (The files are let go of a moment after the process is gone.)
            let t = Instant::now();
            loop {
                let files = cache_files();
                let left: Vec<PathBuf> = files.iter().filter(|p| std::fs::remove_file(p).is_err()).cloned().collect();
                out.deleted += files.len() - left.len();
                if left.is_empty() || t.elapsed() > Duration::from_secs(3) {
                    out.kept = left.iter().map(|p| p.display().to_string()).collect();
                    break;
                }
                std::thread::sleep(Duration::from_millis(150));
            }
            Ok(())
        })();
        // Explorer back in any case, whatever failed above.
        let _ = RmRestart(session, None, None);
        let _ = RmEndSession(session);
        let t = Instant::now();
        while !taskbar_up() && t.elapsed() < Duration::from_secs(8) {
            std::thread::sleep(Duration::from_millis(100));
        }
        if !taskbar_up() {
            // (Restarted by nobody: `taskkill` leaves it gone here too, REPORT §26.)
            let windir = std::env::var("WINDIR").unwrap_or_else(|_| r"C:\Windows".into());
            out.started_by_us = std::process::Command::new(PathBuf::from(windir).join("explorer.exe")).spawn().is_ok();
        }
        res?;
        // Every program's own copy of the icons dropped (Explorer's new cache is made as it goes).
        SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None);
        file_icon_init();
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
