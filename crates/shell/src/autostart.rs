//! Starting Deskboxes at sign-in. Preferred: a Task Scheduler logon task for this user (starts as
//! soon as the user signs in, above-normal priority, normal rights; the HKCU Run entry Windows
//! starts late and at low priority, which made the desktop come up slowly on a slower PC).
//! Creating a logon task for one's own account needs no admin. If the task cannot be made, the Run
//! entry is used as before. Shared by the installer and the core's "Start with Windows" toggle.
//!
//! What starts is the core itself, which starts its own watchdog (`--with-watchdog`): the watchdog
//! first cost 2.1 s at sign-in on the dev PC before the core was even begun (2026-12-01; Windows
//! held each file it opened). A second action, run once the first program is gone, gives Explorer's
//! icons back should the core never have come up (`deskboxes-watchdog --after`).

use crate::reg;
use std::path::Path;
use windows::core::{w, BSTR, PCWSTR};
use windows::Win32::UI::WindowsAndMessaging::WM_APP;
use windows::Win32::System::Com::*;
use windows::Win32::System::TaskScheduler::*;
use windows::Win32::System::Variant::VARIANT;

/// The task's name (in the root folder) and the Run entry's value name.
pub const NAME: &str = "Deskboxes";

/// The watchdog next to `core`.
pub const WATCHDOG: &str = "deskboxes-watchdog.exe";
pub const WATCHDOG_WINDOW: PCWSTR = w!("DeskboxesWatchdog");
/// The core was turned off by the user. wParam is its process ID.
pub const WATCHDOG_CORE_DISABLED: u32 = WM_APP + 1;
const AT_SIGN_IN: &str = "--with-watchdog";

/// There until the user signs out: the core came up and is being watched, or ended as it meant to.
/// (A key by itself: one made under it that stays could not be.)
const CAME_UP: &str = r"Software\Deskboxes came up";

/// Note that the core came up: the task's second action has nothing to do.
pub fn note_came_up() {
    let _ = reg::create_volatile_key(CAME_UP);
}

/// (A sign-in whose last sign-out left it there.)
pub fn forget_came_up() {
    reg::delete_tree(CAME_UP);
}

pub fn came_up() -> bool {
    reg::key_exists(CAME_UP)
}

fn folder() -> windows::core::Result<ITaskFolder> {
    unsafe {
        let ts: ITaskService = CoCreateInstance(&TaskScheduler, None, CLSCTX_INPROC_SERVER)?;
        let v = VARIANT::default();
        ts.Connect(&v, &v, &v, &v)?;
        ts.GetFolder(&BSTR::from("\\"))
    }
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn user() -> String {
    let name = std::env::var("USERNAME").unwrap_or_default();
    match std::env::var("USERDOMAIN") {
        Ok(d) if !d.is_empty() => format!("{d}\\{name}"),
        _ => name,
    }
}

/// The task: at this user's logon, no delay, priority 3 (above normal), no time limit, not
/// stopped on battery, never a second copy.
fn task_xml(core: &Path) -> String {
    let u = xml_escape(&user());
    let exe = xml_escape(&core.display().to_string());
    let watchdog = xml_escape(&core.with_file_name(WATCHDOG).display().to_string());
    let dir = xml_escape(&core.parent().map(|p| p.display().to_string()).unwrap_or_default());
    format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo><Description>Starts Deskboxes when you sign in.</Description></RegistrationInfo>
  <Triggers><LogonTrigger><Enabled>true</Enabled><UserId>{u}</UserId></LogonTrigger></Triggers>
  <Principals><Principal id="Author"><UserId>{u}</UserId><LogonType>InteractiveToken</LogonType><RunLevel>LeastPrivilege</RunLevel></Principal></Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <AllowHardTerminate>false</AllowHardTerminate>
    <StartWhenAvailable>false</StartWhenAvailable>
    <IdleSettings><StopOnIdleEnd>false</StopOnIdleEnd><RestartOnIdle>false</RestartOnIdle></IdleSettings>
    <AllowStartOnDemand>true</AllowStartOnDemand>
    <Enabled>true</Enabled>
    <Hidden>false</Hidden>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <Priority>3</Priority>
  </Settings>
  <Actions Context="Author">
    <Exec><Command>"{exe}"</Command><Arguments>{AT_SIGN_IN}</Arguments><WorkingDirectory>{dir}</WorkingDirectory></Exec>
    <Exec><Command>"{watchdog}"</Command><Arguments>--after</Arguments><WorkingDirectory>{dir}</WorkingDirectory></Exec>
  </Actions>
</Task>"#
    )
}

fn create_task(core: &Path) -> windows::core::Result<()> {
    unsafe {
        let f = folder()?;
        let v = VARIANT::default();
        f.RegisterTask(&BSTR::from(NAME), &BSTR::from(task_xml(core)), TASK_CREATE_OR_UPDATE.0, &v, &v, TASK_LOGON_INTERACTIVE_TOKEN, &v)?;
    }
    Ok(())
}

fn task() -> Option<IRegisteredTask> {
    unsafe { folder().ok()?.GetTask(&BSTR::from(NAME)).ok() }
}

/// The task's program, if the task exists (and is enabled when `only_enabled` is true).
fn task_target_inner(only_enabled: bool) -> Option<String> {
    let t = task()?;
    unsafe {
        if only_enabled && !t.Enabled().ok()?.as_bool() {
            return None;
        }
        program_in(&t.Xml().ok()?.to_string())
    }
}

/// The task's program, if the task exists and is enabled.
fn task_target() -> Option<String> {
    task_target_inner(true)
}

/// The (first) program of a task.
fn program_in(xml: &str) -> Option<String> {
    let a = xml.find("<Command>")? + "<Command>".len();
    let b = xml[a..].find("</Command>")? + a;
    Some(xml[a..b].replace("&quot;", "").replace("&amp;", "&").trim_matches('"').to_string())
}

fn delete_task(stop: bool) {
    unsafe {
        if let Ok(f) = folder() {
            if stop {
                if let Ok(t) = f.GetTask(&BSTR::from(NAME)) {
                    let _ = t.Stop(0);
                }
            }
            let _ = f.DeleteTask(&BSTR::from(NAME), 0);
        }
    }
}

fn run_approved() -> bool {
    reg::get_binary(reg::RUN_APPROVED, NAME).map(|b| b.first().map(|x| x & 1 == 0).unwrap_or(true)).unwrap_or(true)
}

/// Start Deskboxes (`core`, with its watchdog) at sign-in: the logon task, else the Run entry.
/// Returns which one.
pub fn enable(core: &Path) -> windows::core::Result<&'static str> {
    match create_task(core) {
        Ok(()) => {
            reg::delete_value(reg::RUN, NAME);
            reg::delete_value(reg::RUN_APPROVED, NAME);
            Ok("task")
        }
        Err(e) => {
            log::warn!("autostart: logon task failed ({e}); using the Run entry");
            // Run has no second --after action: keep the watchdog first so missing/crashing core restores icons.
            let watchdog = core.with_file_name(WATCHDOG);
            reg::set_string(reg::RUN, NAME, &format!("\"{}\" --launch", watchdog.display()))?;
            reg::delete_value(reg::RUN_APPROVED, NAME);
            Ok("run")
        }
    }
}

pub fn disable() {
    remove_entry(false);
}

pub fn disable_and_stop() {
    remove_entry(true);
}

fn remove_entry(stop: bool) {
    delete_task(stop);
    reg::delete_value(reg::RUN, NAME);
    reg::delete_value(reg::RUN_APPROVED, NAME);
}

/// The program sign-in will start, if any (task first, then an approved Run entry).
pub fn target() -> Option<String> {
    if let Some(t) = task_target() {
        return Some(t);
    }
    let run = reg::get_string(reg::RUN, NAME)?;
    run_approved().then(|| run.trim_start_matches('"').split('"').next().unwrap_or("").to_string())
}

/// The configured autostart target regardless of whether the task or Run entry is disabled.
pub fn any_target() -> Option<String> {
    if let Some(t) = task_target_inner(false) {
        return Some(t);
    }
    let run = reg::get_string(reg::RUN, NAME)?;
    Some(run.trim_start_matches('"').split('"').next().unwrap_or("").to_string())
}

pub fn is_on() -> bool {
    target().is_some()
}

/// Will sign-in start Deskboxes (the program it names exists)?
pub fn intact() -> bool {
    target().map(|t| Path::new(&t).exists()).unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_task_starts_the_core_then_looks_after_it() {
        let xml = task_xml(Path::new(r"C:\A & B\Deskboxes\deskboxes.exe"));
        assert_eq!(program_in(&xml).as_deref(), Some(r"C:\A & B\Deskboxes\deskboxes.exe"));
        let (one, two) = (xml.find("--with-watchdog").unwrap(), xml.find("--after").unwrap());
        assert!(one < two);
        assert!(xml.contains(r#"<Command>"C:\A &amp; B\Deskboxes\deskboxes-watchdog.exe"</Command>"#));
        assert!(xml.contains(r"<WorkingDirectory>C:\A &amp; B\Deskboxes</WorkingDirectory>"));
        // A task of before this (the watchdog first) is read as well.
        assert_eq!(program_in(r#"<Exec><Command>"C:\D\deskboxes-watchdog.exe"</Command>"#).as_deref(), Some(r"C:\D\deskboxes-watchdog.exe"));
    }
}
