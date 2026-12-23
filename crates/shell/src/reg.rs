//! HKCU reads (and the one HKCU write the product owns: its Run entry).

use crate::{pcw, wide};
use windows::Win32::System::Registry::*;

pub const ADVANCED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced";
pub const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const PERSONALIZE: &str = r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize";
pub const RUN_APPROVED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";

pub fn get_dword(key: &str, value: &str) -> Option<u32> {
    let (k, v) = (wide(key), wide(value));
    let mut d = 0u32;
    let mut sz = 4u32;
    let r = unsafe { RegGetValueW(HKEY_CURRENT_USER, pcw(&k), pcw(&v), RRF_RT_REG_DWORD, None, Some(&mut d as *mut _ as _), Some(&mut sz)) };
    r.is_ok().then_some(d)
}

pub fn get_string(key: &str, value: &str) -> Option<String> {
    let (k, v) = (wide(key), wide(value));
    let mut sz = 0u32;
    unsafe {
        if RegGetValueW(HKEY_CURRENT_USER, pcw(&k), pcw(&v), RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ, None, None, Some(&mut sz)).is_err() {
            return None;
        }
        let mut buf = vec![0u16; (sz as usize).div_ceil(2) + 1];
        RegGetValueW(HKEY_CURRENT_USER, pcw(&k), pcw(&v), RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ, None, Some(buf.as_mut_ptr() as _), Some(&mut sz)).ok().ok()?;
        let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        Some(String::from_utf16_lossy(&buf[..n]))
    }
}

pub fn get_binary(key: &str, value: &str) -> Option<Vec<u8>> {
    let (k, v) = (wide(key), wide(value));
    let mut sz = 0u32;
    unsafe {
        RegGetValueW(HKEY_CURRENT_USER, pcw(&k), pcw(&v), RRF_RT_REG_BINARY, None, None, Some(&mut sz)).ok().ok()?;
        let mut buf = vec![0u8; sz as usize];
        RegGetValueW(HKEY_CURRENT_USER, pcw(&k), pcw(&v), RRF_RT_REG_BINARY, None, Some(buf.as_mut_ptr() as _), Some(&mut sz)).ok().ok()?;
        buf.truncate(sz as usize);
        Some(buf)
    }
}

pub fn set_string(key: &str, value: &str, data: &str) -> windows::core::Result<()> {
    let (k, v) = (wide(key), wide(value));
    let d: Vec<u16> = data.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, pcw(&k), pcw(&v), REG_SZ.0, Some(d.as_ptr() as _), (d.len() * 2) as u32).ok() }
}

pub fn set_dword(key: &str, value: &str, data: u32) -> windows::core::Result<()> {
    let (k, v) = (wide(key), wide(value));
    unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, pcw(&k), pcw(&v), REG_DWORD.0, Some(&data as *const u32 as _), 4).ok() }
}

/// The names of a key's subkeys (under HKCU).
pub fn subkeys(key: &str) -> Vec<String> {
    let k = wide(key);
    let mut h = HKEY::default();
    let mut out = Vec::new();
    unsafe {
        if RegOpenKeyExW(HKEY_CURRENT_USER, pcw(&k), None, KEY_READ, &mut h).is_err() {
            return out;
        }
        let mut buf = [0u16; 256];
        for i in 0.. {
            let mut n = buf.len() as u32;
            if RegEnumKeyExW(h, i, Some(windows::core::PWSTR(buf.as_mut_ptr())), &mut n, None, None, None, None).is_err() {
                break;
            }
            out.push(String::from_utf16_lossy(&buf[..n as usize]));
        }
        let _ = RegCloseKey(h);
    }
    out
}

/// The key exists (under HKCU).
pub fn key_exists(key: &str) -> bool {
    let k = wide(key);
    let mut h = HKEY::default();
    unsafe {
        let ok = RegOpenKeyExW(HKEY_CURRENT_USER, pcw(&k), None, KEY_READ, &mut h).is_ok();
        if ok {
            let _ = RegCloseKey(h);
        }
        ok
    }
}

/// Make a key that is gone when the user signs out.
pub fn create_volatile_key(key: &str) -> windows::core::Result<()> {
    let k = wide(key);
    let mut h = HKEY::default();
    unsafe {
        RegCreateKeyExW(HKEY_CURRENT_USER, pcw(&k), None, None, REG_OPTION_VOLATILE, KEY_WRITE, None, &mut h, None).ok()?;
        let _ = RegCloseKey(h);
    }
    Ok(())
}

/// Remove a key and everything under it.
pub fn delete_tree(key: &str) -> bool {
    let k = wide(key);
    unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, pcw(&k)).is_ok() }
}

pub fn delete_value(key: &str, value: &str) -> bool {
    let (k, v) = (wide(key), wide(value));
    unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, pcw(&k), pcw(&v)).is_ok() }
}

/// Windows app mode: true = light (`AppsUseLightTheme`, default light).
/// DESKBOXES_THEME=light|dark overrides it (test copies; the menu host reads it too).
pub fn apps_use_light_theme() -> bool {
    match std::env::var("DESKBOXES_THEME").as_deref() {
        Ok("light") => return true,
        Ok("dark") => return false,
        _ => {}
    }
    get_dword(PERSONALIZE, "AppsUseLightTheme").map(|v| v != 0).unwrap_or(true)
}

/// Windows' light or dark mode, for apps and for the taskbar and Start, as "Choose your mode" in
/// Windows' Settings sets both. `tell_light_mode` after.
pub fn set_light_mode(light: bool) -> windows::core::Result<()> {
    set_mode(PERSONALIZE, light)
}

fn set_mode(key: &str, light: bool) -> windows::core::Result<()> {
    set_dword(key, "AppsUseLightTheme", light as u32)?;
    set_dword(key, "SystemUsesLightTheme", light as u32)
}

/// Every window told that the mode changed, as Windows' Settings does. (It waits for each to take
/// it, but not for one that hangs.)
pub fn tell_light_mode() {
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{SendMessageTimeoutW, HWND_BROADCAST, SMTO_ABORTIFHUNG, WM_SETTINGCHANGE};
    let what = wide("ImmersiveColorSet");
    unsafe {
        let _ = SendMessageTimeoutW(HWND_BROADCAST, WM_SETTINGCHANGE, WPARAM(0), LPARAM(what.as_ptr() as isize), SMTO_ABORTIFHUNG, 2000, None);
    }
}

/// Explorer's desktop icon size in pixels at 96 DPI (View → Large/Medium/Small; 48 by default).
pub fn desktop_icon_size() -> u32 {
    get_dword(r"Software\Microsoft\Windows\Shell\Bags\1\Desktop", "IconSize").filter(|v| (16..=256).contains(v)).unwrap_or(48)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_mode_is_set_for_apps_and_windows_alike() {
        let key = format!(r"Software\DeskboxesTest{}", std::process::id());
        for light in [true, false] {
            set_mode(&key, light).unwrap();
            for value in ["AppsUseLightTheme", "SystemUsesLightTheme"] {
                assert_eq!(get_dword(&key, value), Some(light as u32), "{value}");
            }
        }
        delete_tree(&key);
    }

    /// The other mode for two seconds, and back: the taskbar and open apps follow.
    #[test]
    #[ignore = "changes this PC's mode for two seconds"]
    fn windows_follows_the_mode() {
        let now = [get_dword(PERSONALIZE, "AppsUseLightTheme"), get_dword(PERSONALIZE, "SystemUsesLightTheme")];
        set_light_mode(now[0] == Some(0)).unwrap();
        tell_light_mode();
        std::thread::sleep(std::time::Duration::from_secs(2));
        set_dword(PERSONALIZE, "AppsUseLightTheme", now[0].unwrap_or(1)).unwrap();
        set_dword(PERSONALIZE, "SystemUsesLightTheme", now[1].unwrap_or(1)).unwrap();
        tell_light_mode();
    }
}
