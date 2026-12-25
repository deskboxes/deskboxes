//! deskboxes-watchdog (docs/ARCHITECTURE.md §1, §5).
//!
//! `deskboxes-watchdog --launch [core args...]` (the Start menu, setup)
//! - starts `deskboxes.exe --watchdog-pid <own pid> [core args]` next to itself,
//! `deskboxes-watchdog --attach <handle> [core args...]` (started by the core that sign-in started)
//! - watches the core that started it, whose process handle it was given;
//! both then:
//! - exit code 0 from the core = clean exit (quit, "Disable Deskboxes"): the watchdog exits too,
//! - crash, abnormal exit or a hang (no answer to WM_NULL within 6 s three times in a row, 3 s
//!   apart; while it starts, before its first answer, only after 90 s): native icons are restored at
//!   once, then the core is restarted, at most 3 times in 150 s (a hang takes 25 s to be sure of),
//! - WM_CLOSE to its "DeskboxesWatchdog" window (sent by `deskboxes --restore-icons`): stop without
//!   restarting.
//!
//! `deskboxes-watchdog --after` (the logon task, once the core it started is gone): should the core
//! never have come up (missing, blocked, failed before it had a watchdog), Explorer's icons, which
//! stayed hidden from the last session, are shown.
//! Log: %LOCALAPPDATA%\Deskboxes\logs\watchdog.log.

#![windows_subsystem = "windows"]

use deskboxes_shell::autostart::{WATCHDOG_CORE_DISABLED, WATCHDOG_WINDOW};
use std::io::Write;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::{Duration, Instant};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::WindowsAndMessaging::*;

/// Held by the watchdog, and by a core that starts its own (`guard.rs` of the core).
const MUTEX: PCWSTR = w!(r"Local\DeskboxesWatchdog");
/// Distinct window class for `--after` so it never shadows `WATCHDOG_WINDOW`.
const AFTER_WINDOW: PCWSTR = w!("DeskboxesWatchdogAfter");

static STOP: AtomicBool = AtomicBool::new(false);
static DISABLED_CORE: AtomicU32 = AtomicU32::new(0);
/// Windows is signing out or shutting down: the core ending now is not a crash. The core itself
/// decides whether Explorer's icons come back (they stay hidden when it starts again at sign-in,
/// so Explorer never draws them before Deskboxes).
static ENDING: AtomicBool = AtomicBool::new(false);

/// Milliseconds since this process was created (loading it, and what its first lines waited for).
fn ms_since_created() -> f64 {
    let (mut c, mut e, mut k, mut u) = (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
    unsafe {
        if GetProcessTimes(GetCurrentProcess(), &mut c, &mut e, &mut k, &mut u).is_err() {
            return 0.0;
        }
    }
    let created = ((c.dwHighDateTime as u64) << 32) | c.dwLowDateTime as u64;
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64 / 100).unwrap_or(0) + 116_444_736_000_000_000;
    now.saturating_sub(created) as f64 / 1e4
}

fn log(msg: &str) {
    let dir = std::env::var_os("LOCALAPPDATA").map(std::path::PathBuf::from).unwrap_or_else(std::env::temp_dir).join("Deskboxes").join("logs");
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join("watchdog.log");
    if std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0) > 256 * 1024 {
        let _ = std::fs::rename(&path, dir.join("watchdog.log.1"));
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
        let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        let _ = writeln!(f, "{t} pid={} {msg}", std::process::id());
    }
}

extern "system" fn wndproc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        if m == WM_CLOSE {
            STOP.store(true, Ordering::SeqCst);
            return LRESULT(0);
        }
        if m == WATCHDOG_CORE_DISABLED {
            DISABLED_CORE.store(wp.0 as u32, Ordering::SeqCst);
            return LRESULT(0);
        }
        if m == WM_QUERYENDSESSION {
            ENDING.store(true, Ordering::SeqCst);
            return LRESULT(1);
        }
        if m == WM_ENDSESSION {
            // wParam 0: the end was called off.
            ENDING.store(wp.0 != 0, Ordering::SeqCst);
            return LRESULT(0);
        }
        DefWindowProcW(h, m, wp, lp)
    }
}

/// The core's message window, if it exists (owned by `pid`).
fn core_window(pid: u32) -> Option<HWND> {
    unsafe {
        let mut h = FindWindowExW(None, None, w!("DeskboxesCore"), None).ok()?;
        loop {
            let mut p = 0u32;
            GetWindowThreadProcessId(h, Some(&mut p));
            if p == pid {
                return Some(h);
            }
            h = FindWindowExW(None, Some(h), w!("DeskboxesCore"), None).ok()?;
        }
    }
}

fn pump() {
    unsafe {
        let mut m = MSG::default();
        while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
            DispatchMessageW(&m);
        }
    }
}

enum Outcome {
    Clean,
    Crashed(u32),
    /// It asked to be started again (`telemetry::RESTART_EXIT`): not a crash.
    Restart,
    Hung,
    Stopped,
    SessionEnd,
}

/// The core being watched: started here, or the one that started this (`--attach`).
struct Core {
    h: HANDLE,
    pid: u32,
}

impl Core {
    fn attached(handle: &str) -> Option<Core> {
        let h = HANDLE(handle.parse::<usize>().ok()? as *mut _);
        let pid = unsafe { GetProcessId(h) };
        (pid != 0).then_some(Core { h, pid })
    }

    fn code(&self) -> u32 {
        let mut code = 1u32;
        unsafe {
            WaitForSingleObject(self.h, 5000);
            let _ = GetExitCodeProcess(self.h, &mut code);
        }
        code
    }

    fn kill(&self) {
        unsafe {
            let _ = TerminateProcess(self.h, 1);
            WaitForSingleObject(self.h, 5000);
        }
    }
}

impl From<std::process::Child> for Core {
    fn from(c: std::process::Child) -> Core {
        use std::os::windows::io::IntoRawHandle;
        let pid = c.id();
        Core { h: HANDLE(c.into_raw_handle()), pid }
    }
}

impl Drop for Core {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.h) };
    }
}

fn supervise(core: &Core) -> Outcome {
    let (ph, pid) = (core.h, core.pid);
    let mut last_check = Instant::now();
    const CHECK: Duration = Duration::from_secs(3);
    /// Answers missed in a row that make a hang.
    const HUNG: u32 = 3;
    // The core answers once its first frame is up: until then it is starting, not hung (on a slow
    // PC at sign-in that took over 6 s, and the restart showed Explorer's icons first).
    const STARTING: Duration = Duration::from_secs(90);
    let started = Instant::now();
    let mut answered = false;
    let mut misses = 0u32;
    let ending = || ENDING.load(Ordering::SeqCst) || unsafe { GetSystemMetrics(SM_SHUTTINGDOWN) != 0 };
    loop {
        // Until the next heartbeat check (the core exiting and window messages wake it sooner);
        // while the session ends there is none, only those.
        let wait = if ending() { CHECK } else { CHECK.saturating_sub(last_check.elapsed()) };
        let r = unsafe { MsgWaitForMultipleObjects(Some(&[ph]), false, wait.as_millis() as u32, QS_ALLINPUT) };
        pump();
        if STOP.load(Ordering::SeqCst) {
            return Outcome::Stopped;
        }
        if r == WAIT_OBJECT_0 && ending() {
            return Outcome::SessionEnd;
        }
        if r == WAIT_OBJECT_0 {
            let code = core.code();
            return match code {
                0 => Outcome::Clean,
                deskboxes_shell::telemetry::RESTART_EXIT => Outcome::Restart,
                _ => Outcome::Crashed(code),
            };
        }
        // (While the session ends the core is busy saving: not a hang.)
        if last_check.elapsed() >= CHECK && !ending() {
            if let Some(h) = core_window(pid) {
                // (Waited for in full each time. With SMTO_ABORTIFHUNG only the first wait was one:
                // Windows took the core for hung from then on, and the next came back at once.)
                let ok = unsafe { SendMessageTimeoutW(h, WM_NULL, WPARAM(0), LPARAM(0), SMTO_BLOCK, 6000, None) };
                pump();
                if STOP.load(Ordering::SeqCst) {
                    return Outcome::Stopped;
                }
                if ending() {
                    continue;
                }
                if ok.0 != 0 {
                    if !answered {
                        log(&format!("core answered after {:.1} s", started.elapsed().as_secs_f64()));
                    }
                    answered = true;
                    misses = 0;
                } else if answered {
                    // (Three times in a row, some 24 s: a graphics driver can stand still for
                    // twenty, for every app at once. The core goes on after that. One started in
                    // its place would have to wait as well, with Explorer's icons on the screen.)
                    misses += 1;
                    log(&format!("core did not answer ({misses})"));
                    if misses >= HUNG {
                        return Outcome::Hung;
                    }
                } else if started.elapsed() >= STARTING {
                    log("core never answered while starting");
                    return Outcome::Hung;
                }
            } else if answered {
                misses += 1;
                log(&format!("core window gone while process still alive ({misses})"));
                if misses >= HUNG {
                    return Outcome::Hung;
                }
            } else if started.elapsed() >= STARTING {
                log("core never created its window while starting");
                return Outcome::Hung;
            }
            last_check = Instant::now();
        }
    }
}

/// Start the core. A process started by one of above-normal priority (the logon task's) is of
/// normal priority unless asked for otherwise: the core, which goes back to normal once the desktop
/// is up, would come up behind everything else that starts at sign-in.
fn start_core(core: &std::path::Path, args: &[String], recovery: bool) -> std::io::Result<std::process::Child> {
    use std::os::windows::process::CommandExt;
    let above = unsafe { GetPriorityClass(GetCurrentProcess()) } == ABOVE_NORMAL_PRIORITY_CLASS.0;
    let mut command = std::process::Command::new(core);
    command.arg("--watchdog-pid").arg(std::process::id().to_string());
    if recovery {
        // Only the explicit launch can re-enable Deskboxes if it was turned off.
        command.arg("--watchdog-recovery");
    }
    command.args(args)
        .creation_flags(if above { ABOVE_NORMAL_PRIORITY_CLASS.0 } else { 0 })
        .spawn()
}

fn main() {
    let at_main = ms_since_created();
    // Never a crash dialog on the user's screen.
    unsafe {
        use windows::Win32::System::Diagnostics::Debug::*;
        SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX | SEM_NOOPENFILEERRORBOX);
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    // The core that started this, when it did.
    let mut attached = None;
    match args.first().map(|a| a.as_str()) {
        Some("--launch") => {}
        Some("--after") => return after(),
        Some("--attach") => {
            attached = args.get(1).and_then(|h| Core::attached(h));
            if attached.is_none() {
                log(&format!("--attach: no process ({:?})", args.get(1)));
                std::process::exit(1);
            }
        }
        _ => {
            log("usage: deskboxes-watchdog --launch [core args]");
            std::process::exit(1);
        }
    }
    let attach = attached.is_some();
    // Started inside our menu package (from Windows' desktop menu): start again through Explorer,
    // outside it (a packaged core's HKCU writes are virtualized, and its shell host could hang on
    // the menu's `dllhost`, leaving context menus dead). Once only.
    let relaunched = args.iter().any(|a| a == "--relaunched");
    let core_args: Vec<String> = args[if attach { 2 } else { 1 }..].iter().filter(|a| *a != "--relaunched").cloned().collect();
    if !relaunched && !attach && deskboxes_shell::launch::has_package_identity() {
        deskboxes_shell::com_sta();
        let exe = std::env::current_exe().unwrap_or_default();
        let dir = exe.parent().map(|d| d.to_path_buf()).unwrap_or_default();
        let mut again: Vec<String> = args.iter().map(|a| quote_arg(a)).collect();
        again.push("--relaunched".into());
        let again = again.join(" ");
        match deskboxes_shell::launch::via_explorer(&exe, &again, &dir) {
            Ok(()) => {
                log("started inside the menu package: started again through Explorer");
                return;
            }
            Err(e) => log(&format!("started inside the menu package; through Explorer failed ({e}): going on")),
        }
    }
    unsafe {
        // (Held for as long as this runs. A core that started this holds it, too.)
        let _mutex = CreateMutexW(None, true, MUTEX);
        if GetLastError() == ERROR_ALREADY_EXISTS && !attach {
            log("another watchdog is running; exiting");
            return;
        }
    }
    let core = std::env::current_exe().unwrap_or_default().with_file_name("deskboxes.exe");
    if attach {
        deskboxes_shell::autostart::note_came_up();
    }
    // The desktop first: everything this loads for itself takes its time.
    let before = ms_since_created();
    let mut first = Some(match attached {
        Some(c) => Ok(c),
        None => start_core(&core, &core_args, false).map(Core::from),
    });
    let how = if attach { "attached" } else { "started" };
    let mut timing = format!(" (this process: main at {at_main:.0} ms, {how} from {before:.0} to {:.0} ms)", ms_since_created());
    unsafe {
        let hinst = GetModuleHandleW(None).unwrap_or_default();
        let wc = WNDCLASSW { lpfnWndProc: Some(wndproc), hInstance: hinst.into(), lpszClassName: WATCHDOG_WINDOW, ..Default::default() };
        RegisterClassW(&wc);
        let _ = CreateWindowExW(WINDOW_EX_STYLE(0), WATCHDOG_WINDOW, w!("Deskboxes watchdog"), WS_POPUP, 0, 0, 0, 0, None, None, Some(hinst.into()), None);
        deskboxes_shell::com_sta();
    }
    let mut starts: Vec<Instant> = vec![];
    loop {
        starts.retain(|t| t.elapsed() < Duration::from_secs(150));
        if starts.len() >= 4 {
            log("core failed 4 times within 150 s: giving up with native icons restored");
            deskboxes_shell::hide::restore();
            break;
        }
        starts.push(Instant::now());
        let child = match first.take().unwrap_or_else(|| start_core(&core, &core_args, true).map(Core::from)) {
            Ok(c) => c,
            Err(e) => {
                log(&format!("cannot start {}: {e}; restoring icons", core.display()));
                deskboxes_shell::hide::restore();
                break;
            }
        };
        log(&format!("core started pid={}{}", child.pid, std::mem::take(&mut timing)));
        let outcome = supervise(&child);
        pump(); // a disable signal can arrive during the last heartbeat
        // (Counted for a beta's ping, which says how often the desktop crashed: `count_crash`.)
        if matches!(outcome, Outcome::Crashed(_) | Outcome::Hung) {
            deskboxes_shell::telemetry::count_crash(&deskboxes_shell::telemetry::crash_dir(), deskboxes_shell::telemetry::Part::Desktop);
        }
        if DISABLED_CORE.load(Ordering::SeqCst) == child.pid {
            match outcome {
                Outcome::Hung => {
                    log("core hung while turning off: terminating and restoring icons");
                    child.kill();
                    deskboxes_shell::hide::restore();
                }
                Outcome::Crashed(code) => {
                    log(&format!("core exited with {code:#x} while turning off: restoring icons"));
                    deskboxes_shell::hide::restore();
                }
                _ => {}
            }
            log("Deskboxes was turned off; not restarting");
            break;
        }
        match outcome {
            Outcome::Clean => {
                log("core exited cleanly");
                break;
            }
            Outcome::Stopped => {
                log("stop requested (WM_CLOSE); not restarting");
                break;
            }
            Outcome::SessionEnd => {
                log("the session is ending: the core is gone; Explorer's icons left as it left them");
                break;
            }
            Outcome::Crashed(code) => {
                log(&format!("core exited with {code:#x}: restoring icons, restarting"));
                deskboxes_shell::hide::restore();
            }
            Outcome::Restart => {
                log("core asked to be started again: restoring icons, restarting");
                deskboxes_shell::hide::restore();
            }
            Outcome::Hung => {
                log("core hung (no answer to WM_NULL): terminating, restoring icons, restarting");
                child.kill();
                deskboxes_shell::hide::restore();
            }
        }
    }
}

/// The core that sign-in started is gone (or could not be started). Its watchdog has seen to it,
/// had it one: otherwise nobody would give Explorer's icons back.
fn after() {
    use deskboxes_shell::{autostart, hide};
    let running = || unsafe { OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, false, MUTEX).map(|h| CloseHandle(h)).is_ok() };
    let ending = || ENDING.load(Ordering::SeqCst) || unsafe { GetSystemMetrics(SM_SHUTTINGDOWN) != 0 };
    let nothing_to_do = || autostart::came_up() || running() || hide::reg_hidden() != Some(true) || ending();
    if nothing_to_do() {
        return;
    }
    unsafe {
        let hinst = GetModuleHandleW(None).unwrap_or_default();
        let wc = WNDCLASSW { lpfnWndProc: Some(wndproc), hInstance: hinst.into(), lpszClassName: AFTER_WINDOW, ..Default::default() };
        RegisterClassW(&wc);
        let _ = CreateWindowExW(WINDOW_EX_STYLE(0), AFTER_WINDOW, w!("Deskboxes watchdog after"), WS_POPUP, 0, 0, 0, 0, None, None, Some(hinst.into()), None);
    }
    // Started again meanwhile (by the user, or by setup): that one sees to it.
    let t = Instant::now();
    while t.elapsed() < Duration::from_secs(10) {
        unsafe { MsgWaitForMultipleObjects(None, false, 200, QS_ALLINPUT) };
        pump();
        if STOP.load(Ordering::SeqCst) || nothing_to_do() {
            return;
        }
    }
    log("the core did not come up at sign-in: restoring icons");
    deskboxes_shell::com_sta();
    // On a slow sign-in Explorer's desktop view may not exist at 10 s yet: retry until visible.
    let retry = Instant::now();
    loop {
        let s = hide::restore();
        if s.visible() {
            return;
        }
        if retry.elapsed() >= Duration::from_secs(90) {
            let _ = deskboxes_shell::reg::set_dword(deskboxes_shell::reg::ADVANCED, "HideIcons", 0);
            log("Explorer's desktop view never came up: cleared HideIcons in registry");
            return;
        }
        let step = Instant::now();
        while step.elapsed() < Duration::from_secs(1) {
            unsafe { MsgWaitForMultipleObjects(None, false, 200, QS_ALLINPUT) };
            pump();
            if STOP.load(Ordering::SeqCst) || nothing_to_do() {
                return;
            }
        }
    }
}

/// One argument for a Windows command line, quoted so `CommandLineToArgvW` (and the Rust
/// runtime) give it back unchanged: spaces and quotes inside, backslashes before a quote.
fn quote_arg(a: &str) -> String {
    if !a.is_empty() && !a.contains([' ', '\t', '\n', '"']) {
        return a.to_string();
    }
    let mut out = String::from("\"");
    let mut slashes = 0usize;
    for c in a.chars() {
        match c {
            '\\' => slashes += 1,
            '"' => {
                out.extend(std::iter::repeat_n('\\', slashes * 2 + 1));
                out.push('"');
                slashes = 0;
            }
            _ => {
                out.extend(std::iter::repeat_n('\\', slashes));
                out.push(c);
                slashes = 0;
            }
        }
    }
    out.extend(std::iter::repeat_n('\\', slashes * 2));
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use super::quote_arg;

    #[test]
    fn quoting() {
        assert_eq!(quote_arg("--window"), "--window");
        assert_eq!(quote_arg(r"C:\Test Fixtures\Desktop"), r#""C:\Test Fixtures\Desktop""#);
        assert_eq!(quote_arg(r"C:\Test Fixtures\"), r#""C:\Test Fixtures\\""#);
        assert_eq!(quote_arg(r#"a"b"#), r#""a\"b""#);
        assert_eq!(quote_arg(""), r#""""#);
    }

    /// Arguments (a line each) come out of the command line as they went in.
    #[test]
    fn fuzz_quoting() {
        use windows::core::{HSTRING, PCWSTR};
        use windows::Win32::UI::Shell::CommandLineToArgvW;
        deskboxes_fuzz::Fuzz::bytes("quoting").seed("--desktop-dir\nC:\\Test Fixtures\\").seed("a\"b\\\\\"\n\n\\").words(&["\"", "\\", " ", "\t", "\n", "\\\""]).max_len(200).run(|b| {
            let s = String::from_utf8_lossy(b).replace('\0', "");
            let args: Vec<&str> = s.split('\n').collect();
            let line = HSTRING::from(std::iter::once("x.exe".to_string()).chain(args.iter().map(|a| quote_arg(a))).collect::<Vec<_>>().join(" "));
            let mut n = 0;
            let back: Vec<String> = unsafe {
                let v = CommandLineToArgvW(PCWSTR(line.as_ptr()), &mut n);
                let out = (1..n as usize).map(|i| (*v.add(i)).to_string().unwrap()).collect();
                let _ = windows::Win32::Foundation::LocalFree(Some(windows::Win32::Foundation::HLOCAL(v as _)));
                out
            };
            assert_eq!(back, args);
        });
    }
}
