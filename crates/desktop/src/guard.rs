//! `--with-watchdog` (sign-in): this process comes first and starts its own watchdog
//! (`deskboxes-watchdog --attach`), so that nothing is in the way of the desktop. The other way
//! around, the watchdog first, is how everything else starts Deskboxes (`--launch`).

use crate::Args;
use deskboxes_shell::autostart;
use std::sync::atomic::{AtomicU32, Ordering};
use windows::core::w;
use windows::Win32::Foundation::*;
use windows::Win32::System::Threading::*;

/// Process ID of the watchdog started by the core at sign-in.
static WATCHDOG_PID: AtomicU32 = AtomicU32::new(0);

/// Take the watchdog's place among processes: false when there is a watchdog (or a core with one).
pub fn only_one() -> bool {
    unsafe {
        // (Held for as long as this process runs; the watchdog has it open by then.)
        let _ = CreateMutexW(None, true, w!(r"Local\DeskboxesWatchdog"));
        if GetLastError() == ERROR_ALREADY_EXISTS {
            return false;
        }
    }
    autostart::forget_came_up();
    true
}

/// Start the watchdog, on a thread: making a process takes its time at sign-in.
pub fn start() {
    let r = std::thread::Builder::new().name("watchdog".into()).spawn(|| match spawn() {
        Ok(pid) => log::info!("watchdog started, pid {pid}"),
        Err(e) => log::error!("no watchdog: {e}"),
    });
    if let Err(e) = r {
        log::error!("no thread to start the watchdog: {e}");
    }
}

fn quote_arg(s: &str) -> String {
    if !s.is_empty() && !s.bytes().any(|b| b == b' ' || b == b'\t' || b == b'"') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    let mut bs = 0usize;
    for ch in s.chars() {
        if ch == '\\' {
            bs += 1;
        } else if ch == '"' {
            for _ in 0..bs * 2 + 1 {
                out.push('\\');
            }
            out.push('"');
            bs = 0;
        } else {
            for _ in 0..bs {
                out.push('\\');
            }
            bs = 0;
            out.push(ch);
        }
    }
    for _ in 0..bs * 2 {
        out.push('\\');
    }
    out.push('"');
    out
}

fn spawn() -> std::io::Result<u32> {
    use windows::core::{PCWSTR, PWSTR};
    let exe = std::env::current_exe()?.with_file_name(autostart::WATCHDOG);
    let me = unsafe { GetCurrentProcess() };
    let rights = PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_TERMINATE;
    let mut h = HANDLE::default();
    unsafe { DuplicateHandle(me, me, me, &mut h, rights.0, true, DUPLICATE_HANDLE_OPTIONS(0))? };
    struct CloseOnDrop(HANDLE);
    impl Drop for CloseOnDrop {
        fn drop(&mut self) {
            if !self.0.is_invalid() {
                let _ = unsafe { CloseHandle(self.0) };
            }
        }
    }
    let _close_h = CloseOnDrop(h);

    let mut cmdline = quote_arg(&exe.to_string_lossy());
    cmdline.push_str(" --attach ");
    cmdline.push_str(&(h.0 as usize).to_string());
    for a in std::env::args().skip(1).filter(|a| a != "--with-watchdog") {
        cmdline.push(' ');
        cmdline.push_str(&quote_arg(&a));
    }
    let mut cmd_w: Vec<u16> = cmdline.encode_utf16().chain(Some(0)).collect();
    let exe_w: Vec<u16> = exe.to_string_lossy().encode_utf16().chain(Some(0)).collect();

    // Limit handle inheritance strictly to `[h]` so concurrent `Command::spawn` calls cannot leak it.
    let mut size = 0usize;
    let _ = unsafe { InitializeProcThreadAttributeList(None, 1, Some(0), &mut size) };
    let mut attr_buf = vec![0u64; size.div_ceil(8).max(1)];
    let attr_list = LPPROC_THREAD_ATTRIBUTE_LIST(attr_buf.as_mut_ptr() as *mut _);
    unsafe { InitializeProcThreadAttributeList(Some(attr_list), 1, Some(0), &mut size)? };
    struct AttrGuard(LPPROC_THREAD_ATTRIBUTE_LIST);
    impl Drop for AttrGuard {
        fn drop(&mut self) {
            unsafe { DeleteProcThreadAttributeList(self.0) };
        }
    }
    let _attr_guard = AttrGuard(attr_list);
    let mut handles = [h];
    unsafe {
        UpdateProcThreadAttribute(
            attr_list,
            0,
            PROC_THREAD_ATTRIBUTE_HANDLE_LIST as usize,
            Some(handles.as_mut_ptr() as *const _),
            std::mem::size_of_val(&handles),
            None,
            None,
        )?;
    }

    let mut si = STARTUPINFOEXW::default();
    si.StartupInfo.cb = std::mem::size_of::<STARTUPINFOEXW>() as u32;
    si.lpAttributeList = attr_list;
    let mut pi = PROCESS_INFORMATION::default();
    unsafe {
        CreateProcessW(
            PCWSTR(exe_w.as_ptr()),
            Some(PWSTR(cmd_w.as_mut_ptr())),
            None,
            None,
            true,
            EXTENDED_STARTUPINFO_PRESENT,
            None,
            None,
            &si.StartupInfo,
            &mut pi,
        )?;
        let _ = CloseHandle(pi.hThread);
        let _ = CloseHandle(pi.hProcess);
    }
    WATCHDOG_PID.store(pi.dwProcessId, Ordering::Release);
    Ok(pi.dwProcessId)
}

/// A watchdog starts this again when it ends with an error.
pub fn watched(args: &Args) -> bool {
    watchdog_pid(args) != 0
}

fn watchdog_pid(args: &Args) -> u32 {
    args.watchdog_pid.unwrap_or_else(|| WATCHDOG_PID.load(Ordering::Acquire))
}

/// Keep recovery running through shutdown, then leave Deskboxes off.
pub fn notify_disabled(args: &Args) {
    use windows::Win32::UI::WindowsAndMessaging::*;
    let pid = watchdog_pid(args);
    if pid == 0 {
        return;
    }
    unsafe {
        let mut after = None;
        while let Ok(hwnd) = FindWindowExW(None, after, autostart::WATCHDOG_WINDOW, None) {
            let mut owner = 0;
            GetWindowThreadProcessId(hwnd, Some(&mut owner));
            if owner == pid {
                let _ = PostMessageW(Some(hwnd), autostart::WATCHDOG_CORE_DISABLED, WPARAM(std::process::id() as usize), LPARAM(0));
                break;
            }
            after = Some(hwnd);
        }
    }
}
