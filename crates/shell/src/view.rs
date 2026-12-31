//! Explorer's desktop view as a source of truth (read-only, public COM API, no injection):
//! icon spacing and, on first run, where the user had placed each icon. Plus drop targets and
//! paste, which go to Windows' own folder drop targets.

use crate::{hide, pcw, wide};
use windows::Win32::Foundation::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::Ole::*;
use windows::Win32::System::SystemServices::{MODIFIERKEYS_FLAGS, SFGAO_DROPTARGET};
use windows::Win32::UI::Shell::Common::*;
use windows::Win32::UI::Shell::*;

#[derive(Clone, Debug, Default)]
pub struct NativeView {
    /// Icon spacing (cell size) in physical px.
    pub spacing: (i32, i32),
    /// (parsing name, x, y): item positions in the desktop list view's client coordinates.
    pub positions: Vec<(String, i32, i32)>,
}

/// Current icon-view spacing, without enumerating files or waiting on Explorer COM. A dock
/// can change this after it changes the work area. LVM_GETITEMSPACING returns two unsigned
/// physical pixel sizes in its result; the message has no foreign pointers. Worker thread only.
pub fn icon_spacing() -> Option<(u32, u32)> {
    use windows::Win32::UI::Controls::{LVM_GETITEMSPACING, LVS_ICON, LVS_SMALLICON, LVS_TYPEMASK};
    use windows::Win32::UI::WindowsAndMessaging::*;
    let parent = hide::defview();
    if parent.is_invalid() {
        return None;
    }
    unsafe {
        let list = FindWindowExW(Some(parent), None, windows::core::w!("SysListView32"), None).ok()?;
        // Report/list layouts do not define an icon grid. Leave spacing to IFolderView in
        // those modes instead of repeatedly replacing its answer with the large-icon pitch.
        let small = match GetWindowLongW(list, GWL_STYLE) as u32 & LVS_TYPEMASK {
            LVS_ICON => 0,
            LVS_SMALLICON => 1,
            _ => return None,
        };
        let mut packed = 0usize;
        let ok = SendMessageTimeoutW(list, LVM_GETITEMSPACING, WPARAM(small), LPARAM(0), SMTO_BLOCK | SMTO_ABORTIFHUNG | SMTO_ERRORONEXIT, 80, Some(&mut packed));
        let (x, y) = ((packed & 0xffff) as u32, ((packed >> 16) & 0xffff) as u32);
        (ok.0 != 0 && (1..=4096).contains(&x) && (1..=4096).contains(&y)).then_some((x, y))
    }
}

pub fn native_view(with_positions: bool) -> Option<NativeView> {
    unsafe {
        let fv = hide::desktop_folder_view().ok()?;
        let mut sp = POINT::default();
        fv.GetSpacing(&mut sp).ok()?;
        let mut nv = NativeView {
            spacing: (sp.x, sp.y),
            positions: vec![],
        };
        if with_positions {
            let desk = SHGetDesktopFolder().ok()?;
            let n = fv.ItemCount(SVGIO_ALLVIEW).unwrap_or(0);
            for i in 0..n {
                let Ok(pidl) = fv.Item(i) else { continue };
                let pos = fv.GetItemPosition(pidl);
                let mut sr = STRRET::default();
                let mut name = String::new();
                if desk.GetDisplayNameOf(pidl, SHGDN_FORPARSING, &mut sr).is_ok() {
                    let mut p = windows::core::PWSTR::null();
                    if StrRetToStrW(&mut sr, Some(pidl), &mut p).is_ok() {
                        name = p.to_string().unwrap_or_default();
                        CoTaskMemFree(Some(p.0 as _));
                    }
                }
                CoTaskMemFree(Some(pidl as _));
                if let (Ok(pt), false) = (pos, name.is_empty()) {
                    nv.positions.push((name, pt.x, pt.y));
                }
            }
        }
        Some(nv)
    }
}

/// Explorer's desktop icon size (View > Large / Medium / Small icons), in DIPs (48 / 32 / 16).
pub fn set_desktop_icon_size(dip: u32) -> windows::core::Result<()> {
    unsafe {
        let fv = hide::desktop_folder_view()?;
        fv.SetViewModeAndIconSize(FVM_ICON, dip as i32)
    }
}

/// The drop target of a folder's background (`None` = the desktop): what Explorer drops into.
pub fn background_drop_target(folder: Option<&str>, hwnd: isize) -> windows::core::Result<IDropTarget> {
    unsafe {
        let sf: IShellFolder = match folder {
            None => SHGetDesktopFolder()?,
            Some(f) => {
                let h = wide(f);
                let si: IShellItem = SHCreateItemFromParsingName(pcw(&h), None)?;
                si.BindToHandler(None, &BHID_SFObject)?
            }
        };
        sf.CreateViewObject(HWND(hwnd as _))
    }
}

/// The drop target of an item (folder, program, zip...): `SFGAO_DROPTARGET` items only.
pub fn item_drop_target(parsing: &str) -> Option<IDropTarget> {
    unsafe {
        let h = wide(parsing);
        let si: IShellItem = SHCreateItemFromParsingName(pcw(&h), None).ok()?;
        let a = si.GetAttributes(SFGAO_DROPTARGET).ok()?;
        if a.0 & SFGAO_DROPTARGET.0 == 0 {
            return None;
        }
        si.BindToHandler(None, &BHID_SFUIObject).ok()
    }
}

/// Paste the clipboard into a folder the way Explorer does: drop the clipboard's data object on
/// the folder's drop target with the effect the source asked for (`Preferred DropEffect`), or a
/// link for "Paste shortcut". Needs an OLE-initialized STA thread.
pub fn paste(folder: Option<&str>, hwnd: isize, link: bool, pt: (i32, i32)) -> windows::core::Result<()> {
    unsafe {
        let obj = OleGetClipboard()?;
        let target = background_drop_target(folder, hwnd)?;
        let want = if link { DROPEFFECT_LINK } else { preferred_effect(&obj).unwrap_or(DROPEFFECT_COPY) };
        let p = POINTL { x: pt.0, y: pt.1 };
        let keys = MODIFIERKEYS_FLAGS(if link { 0x000C } else { 0 }); // Ctrl+Shift asks for a link.
        drop_object(&target, &obj, keys, p, want)
    }
}

/// The files `obj` holds (CF_HDROP), if it holds files.
pub fn files_of(obj: &IDataObject) -> Vec<String> {
    use windows::Win32::UI::Shell::{DragQueryFileW, HDROP};
    const CF_HDROP: u16 = 15;
    unsafe {
        let fmt = FORMATETC { cfFormat: CF_HDROP, ptd: std::ptr::null_mut(), dwAspect: DVASPECT_CONTENT.0, lindex: -1, tymed: TYMED_HGLOBAL.0 as u32 };
        let Ok(mut m) = obj.GetData(&fmt) else { return vec![] };
        let mut v = vec![];
        if m.tymed == TYMED_HGLOBAL.0 as u32 {
            let h = HDROP(m.u.hGlobal.0);
            for i in 0..DragQueryFileW(h, u32::MAX, None) {
                let mut b = vec![0u16; DragQueryFileW(h, i, None) as usize + 1];
                let n = DragQueryFileW(h, i, Some(&mut b)) as usize;
                v.push(String::from_utf16_lossy(&b[..n]));
            }
        }
        ReleaseStgMedium(&mut m);
        v
    }
}

/// The files on the clipboard, and whether they were cut. Needs an OLE-initialized STA thread.
pub fn clipboard_files() -> (Vec<String>, bool) {
    let Ok(o) = (unsafe { OleGetClipboard() }) else { return Default::default() };
    (files_of(&o), preferred_effect(&o) == Some(DROPEFFECT_MOVE))
}

/// Cut files were pasted: not to be pasted again.
pub fn clear_clipboard() {
    if let Err(e) = unsafe { OleSetClipboard(None) } {
        log::warn!("clipboard: {e}");
    }
}

fn preferred_effect(obj: &IDataObject) -> Option<DROPEFFECT> {
    use windows::Win32::System::Memory::*;
    unsafe {
        let cf = windows::Win32::System::DataExchange::RegisterClipboardFormatW(windows::core::w!("Preferred DropEffect"));
        let fmt = FORMATETC {
            cfFormat: cf as u16,
            ptd: std::ptr::null_mut(),
            dwAspect: DVASPECT_CONTENT.0,
            lindex: -1,
            tymed: TYMED_HGLOBAL.0 as u32,
        };
        let mut m = obj.GetData(&fmt).ok()?;
        let v = (|| {
            if m.tymed != TYMED_HGLOBAL.0 as u32 {
                return None;
            }
            let hg = m.u.hGlobal;
            if GlobalSize(hg) < size_of::<u32>() {
                return None;
            }
            let p = GlobalLock(hg) as *const u32;
            if p.is_null() {
                return None;
            }
            let v = p.read_unaligned();
            let _ = GlobalUnlock(hg);
            Some(v)
        })();
        ReleaseStgMedium(&mut m);
        v.map(|v| if v & DROPEFFECT_MOVE.0 != 0 { DROPEFFECT_MOVE } else { DROPEFFECT_COPY })
    }
}

/// Put items on the clipboard as Explorer does (shell data object + `Preferred DropEffect`).
pub fn set_clipboard(paths: &[String], cut: bool) -> windows::core::Result<()> {
    unsafe {
        let obj = crate::fileops::data_object(paths)?;
        set_preferred_effect(&obj, if cut { DROPEFFECT_MOVE } else { DROPEFFECT_COPY | DROPEFFECT_LINK })?;
        OleSetClipboard(&obj)?;
        OleFlushClipboard()
    }
}

fn set_preferred_effect(obj: &IDataObject, eff: DROPEFFECT) -> windows::core::Result<()> {
    unsafe {
        use windows::Win32::System::Memory::*;
        let cf = windows::Win32::System::DataExchange::RegisterClipboardFormatW(windows::core::w!("Preferred DropEffect"));
        let hg = GlobalAlloc(GMEM_MOVEABLE, 4)?;
        let p = GlobalLock(hg) as *mut u32;
        if p.is_null() {
            let e = windows::core::Error::from_thread();
            let _ = GlobalFree(Some(hg));
            return Err(e);
        }
        *p = eff.0;
        let _ = GlobalUnlock(hg);
        let fmt = FORMATETC {
            cfFormat: cf as u16,
            ptd: std::ptr::null_mut(),
            dwAspect: DVASPECT_CONTENT.0,
            lindex: -1,
            tymed: TYMED_HGLOBAL.0 as u32,
        };
        let m = STGMEDIUM {
            tymed: TYMED_HGLOBAL.0 as u32,
            u: STGMEDIUM_0 { hGlobal: hg },
            pUnkForRelease: std::mem::ManuallyDrop::new(None),
        };
        let result = obj.SetData(&fmt, &m, true);
        if result.is_err() {
            let _ = GlobalFree(Some(hg));
        }
        result
    }
}

/// Drop items onto another item (a folder, a program): what dragging onto its icon does.
pub fn drop_on_item(target: &str, paths: &[String], copy: bool) -> windows::core::Result<()> {
    unsafe {
        let t = item_drop_target(target).ok_or_else(|| windows::core::Error::from(E_INVALIDARG))?;
        let obj = crate::fileops::data_object(paths)?;
        let want = if copy { DROPEFFECT_COPY } else { DROPEFFECT_MOVE };
        let keys = MODIFIERKEYS_FLAGS(if copy { 0x0008 } else { 0x0004 }); // MK_CONTROL / MK_SHIFT
        let p = POINTL::default();
        drop_object(&t, &obj, keys, p, want)
    }
}

/// Drop these items on an item's own drop target (an archive, a program) with one effect (copy
/// or link), as Windows does for the entry picked in a right-drag's menu: the target is offered
/// only that effect, with the keys that ask for it (Ctrl: copy, Ctrl+Shift: link), so it neither
/// asks again nor picks another. Needs an OLE-initialized STA.
pub fn drop_with_effect(target: &str, _hwnd: isize, paths: &[String], link: bool) -> windows::core::Result<()> {
    unsafe {
        let t = item_drop_target(target).ok_or_else(|| windows::core::Error::from(E_INVALIDARG))?;
        let obj = crate::fileops::data_object(paths)?;
        let want = if link { DROPEFFECT_LINK } else { DROPEFFECT_COPY };
        let keys = MODIFIERKEYS_FLAGS(if link { 0x000C } else { 0x0008 }); // MK_CONTROL (| MK_SHIFT)
        let p = POINTL { x: 0, y: 0 };
        drop_object(&t, &obj, keys, p, want)
    }
}

unsafe fn drop_object(target: &IDropTarget, obj: &IDataObject, keys: MODIFIERKEYS_FLAGS, pt: POINTL, want: DROPEFFECT) -> windows::core::Result<()> {
    let mut eff = want;
    target.DragEnter(obj, keys, pt, &mut eff)?;
    if eff.0 & want.0 == 0 {
        let _ = target.DragLeave();
        return Err(E_ABORT.into());
    }
    eff = want;
    if let Err(e) = target.DragOver(keys, pt, &mut eff) {
        let _ = target.DragLeave();
        return Err(e);
    }
    if eff.0 & want.0 == 0 {
        let _ = target.DragLeave();
        return Err(E_ABORT.into());
    }
    target.Drop(obj, keys, pt, &mut eff)
}

/// Plain text on the clipboard (CF_UNICODETEXT), for the box title field.
pub fn clipboard_text(owner: isize) -> Option<String> {
    use windows::Win32::System::DataExchange::*;
    use windows::Win32::System::Memory::*;
    unsafe {
        OpenClipboard(Some(HWND(owner as *mut _))).ok()?;
        let r = (|| {
            let h = GetClipboardData(13).ok()?; // CF_UNICODETEXT
            let hg = HGLOBAL(h.0);
            let n = GlobalSize(hg) / 2;
            if n == 0 {
                return None;
            }
            let p = GlobalLock(hg) as *const u16;
            if p.is_null() {
                return None;
            }
            let s = std::slice::from_raw_parts(p, n);
            let end = s.iter().position(|c| *c == 0).unwrap_or(n);
            let t = String::from_utf16_lossy(&s[..end]);
            let _ = GlobalUnlock(hg);
            Some(t)
        })();
        let _ = CloseClipboard();
        r
    }
}

/// Put plain text on the clipboard.
pub fn set_clipboard_text(owner: isize, text: &str) -> windows::core::Result<()> {
    use windows::Win32::System::DataExchange::*;
    use windows::Win32::System::Memory::*;
    unsafe {
        let w: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
        OpenClipboard(Some(HWND(owner as *mut _)))?;
        let r = (|| {
            EmptyClipboard()?;
            let hg = GlobalAlloc(GMEM_MOVEABLE, w.len() * 2)?;
            let p = GlobalLock(hg) as *mut u16;
            if p.is_null() {
                let e = windows::core::Error::from_thread();
                let _ = GlobalFree(Some(hg));
                return Err(e);
            }
            std::ptr::copy_nonoverlapping(w.as_ptr(), p, w.len());
            let _ = GlobalUnlock(hg);
            let result = SetClipboardData(13, Some(HANDLE(hg.0))).map(|_| ());
            if result.is_err() {
                let _ = GlobalFree(Some(hg));
            }
            result
        })();
        let _ = CloseClipboard();
        r
    }
}

#[cfg(test)]
mod dock_probe {
    use super::*;
    /// Opt-in, read-only integration check on an interactive Windows desktop. Never sets the
    /// taskbar, shows a window, or requests item names/positions; ordinary tests use fixtures.
    #[test]
    #[ignore = "requires an interactive Explorer desktop"]
    fn bounded_spacing_matches_explorers_folder_view() {
        let bounded = icon_spacing().expect("Explorer desktop list view unavailable");
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().unwrap(); }
        let native = native_view(false).map(|v| v.spacing);
        unsafe { CoUninitialize(); }
        let native = native.expect("Explorer desktop folder view unavailable");
        println!("bounded list-view spacing={bounded:?} px; IFolderView::GetSpacing={native:?} px");
        assert_eq!((bounded.0 as i32, bounded.1 as i32), native);
    }
}
