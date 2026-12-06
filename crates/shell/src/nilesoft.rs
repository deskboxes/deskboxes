//! Menus shown by Explorer (Settings › Use Windows' classic menus / Nilesoft Shell menus).
//!
//! Nilesoft Shell (github.com/moudey/shell) draws menus only inside explorer.exe: its default
//! shell.nss has `exclude.where = !process.is_explorer`. So with the setting on, Deskboxes hands
//! Explorer's desktop view a context menu object (`Composite`) through
//! `IContextMenuSite::DoContextMenuPopup`. Explorer shows it as a classic menu at the click point
//! (Shell restyles that). The object holds Explorer's own menu for the desktop, its selected icons
//! or a folder box's folder, with our entries put where the shell host puts them (MenuBuilder.cpp),
//! and Explorer's View / Sort by / Refresh / Paste / Undo (which act on its hidden desktop)
//! swapped for ours.
//!
//! The object is made in Explorer when it can be: our DLL (deskboxes_menu.dll, a copy per build,
//! see `register`) is a desktop-background menu handler that adds nothing to Explorer's menus but,
//! once loaded, offers a class factory in the running object table (`serve`). Made there, its calls
//! into Explorer's menu stay in Explorer, so verbs work (Explorer's stub hands another process one
//! character of them) and our entries can have pictures (bitmaps from another process do not draw).
//! Without it (no DLL, Explorer did not load it) the object is made here, without pictures.

use crate::{hide, reg};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Mutex;
use windows::core::{implement, AgileReference, IUnknown, Interface, Ref, BOOL, GUID, HRESULT, PCWSTR, PSTR, PWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::LibraryLoader::{LoadLibraryExW, LOAD_LIBRARY_AS_DATAFILE, LOAD_LIBRARY_AS_IMAGE_RESOURCE};
use windows::Win32::System::Registry::{RegEnumKeyExW, RegGetValueW, RegOpenKeyExW, RegCloseKey, HKEY, HKEY_CLASSES_ROOT, HKEY_CURRENT_USER, KEY_READ, RRF_RT_REG_SZ};
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

/// Shell's context-menu handler (its CLSID `CLS_ContextMenu`), registered by `shell.exe -register`.
const HANDLER: &str = r"CLSID\{BAE3934B-8A6A-4BFB-81BD-3FC599A1BAF1}\InprocServer32";
/// The registry verb an earlier build of this feature added (removed when seen).
const OLD_VERB: &str = r"Software\Classes\DesktopBackground\Shell\DeskboxesMenu";

/// Setup's answer (HKCU key, DWORD value), taken over by Deskboxes when it starts.
pub const SETUP_VALUE: (&str, &str) = (r"Software\Deskboxes", "Nilesoft");

/// Shell is registered and its DLL is there.
pub fn installed() -> bool {
    let k = crate::wide(HANDLER);
    let mut buf = [0u16; 1024];
    let mut sz = (buf.len() * 2) as u32;
    let ok = unsafe { RegGetValueW(HKEY_CLASSES_ROOT, crate::pcw(&k), None, RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr() as _), Some(&mut sz)) }.is_ok();
    let n = buf.iter().position(|&c| c == 0).unwrap_or(0);
    ok && Path::new(String::from_utf16_lossy(&buf[..n]).trim_matches('"')).is_file()
}

pub fn remove_old_verb() {
    if reg::key_exists(OLD_VERB) {
        let _ = reg::delete_tree(OLD_VERB);
    }
}

// ---------------------------------------------------------------------------------------------
// Our DLL in Explorer: registered per build, found through the running object table.

/// The handler's key (DesktopBackground: Explorer loads it for its desktop's menu, so for the
/// menus we have it make, and never for a File Explorer window's).
const HANDLER_KEY: &str = r"Software\Classes\DesktopBackground\shellex\ContextMenuHandlers\DeskboxesMenus";
const CLSID_KEY: &str = r"Software\Classes\CLSID";
/// Our CLSIDs: this, with the last 48 bits from the build's stamp (`clsid_for`).
const CLSID_BASE: u128 = 0x5D1B0A3E_2C4F_4E8B_9F61_000000000000;
const CLSID_PREFIX: &str = "{5D1B0A3E-2C4F-4E8B-9F61-";
/// The DLL's file name (crates/menuext), next to deskboxes.exe.
pub const DLL: &str = "deskboxes_menu.dll";

/// The build this copy of Deskboxes registered (`register`): its CLSID and ROT name follow.
static STAMP: Mutex<Option<String>> = Mutex::new(None);

/// A build's CLSID: a new one per build, so Explorer, which keeps a DLL it loaded until it
/// restarts, loads the new build's copy (a new path) after an update.
pub fn clsid_for(stamp: &str) -> GUID {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in stamp.bytes() {
        h = (h ^ b as u64).wrapping_mul(0x100_0000_01b3);
    }
    GUID::from_u128(CLSID_BASE | (h & 0xFFFF_FFFF_FFFF) as u128)
}

fn rot_name(stamp: &str) -> String {
    format!("Deskboxes.ExplorerMenus.{stamp}")
}

fn guid_text(g: &GUID) -> String {
    format!("{{{g:?}}}").to_uppercase()
}

fn copies_dir() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA").map(|p| PathBuf::from(p).join("Deskboxes").join("explorer"))
}

/// Copy our DLL (`dll`, next to deskboxes.exe) to a folder of its own build and register that
/// copy as the desktop menu handler; copies of other builds go when Explorer lets go of them.
/// Then menus can be made in Explorer (`show_menu`). False: not there (ours are made here).
pub fn register(dll: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(dll) else {
        log::info!("explorer menus: no {} (menus made here, without pictures)", dll.display());
        return false;
    };
    let mtime = meta.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs()).unwrap_or(0);
    let stamp = format!("{}-{mtime:x}-{:x}", env!("CARGO_PKG_VERSION"), meta.len());
    let Some(root) = copies_dir() else { return false };
    let dir = root.join(&stamp);
    let copy = dir.join(DLL);
    if !copy.is_file() {
        let tmp = dir.join(format!("{DLL}.tmp"));
        let r = std::fs::create_dir_all(&dir).and_then(|_| std::fs::copy(dll, &tmp)).and_then(|_| std::fs::rename(&tmp, &copy));
        if let Err(e) = r {
            log::warn!("explorer menus: could not copy {} to {}: {e}", dll.display(), dir.display());
            return false;
        }
    }
    let clsid = guid_text(&clsid_for(&stamp));
    let key = format!(r"{CLSID_KEY}\{clsid}");
    let ok = reg::set_string(&key, "", "Deskboxes menus").is_ok()
        && reg::set_string(&format!(r"{key}\InprocServer32"), "", &copy.display().to_string()).is_ok()
        && reg::set_string(&format!(r"{key}\InprocServer32"), "ThreadingModel", "Apartment").is_ok()
        && reg::set_string(HANDLER_KEY, "", &clsid).is_ok();
    if !ok {
        log::warn!("explorer menus: could not register {clsid}");
        return false;
    }
    // Other builds' registrations and copies (a copy Explorer still has loaded stays till later).
    for k in our_clsids().into_iter().filter(|k| !k.eq_ignore_ascii_case(&clsid)) {
        let _ = reg::delete_tree(&format!(r"{CLSID_KEY}\{k}"));
    }
    for d in std::fs::read_dir(&root).into_iter().flatten().flatten() {
        if d.file_name() != stamp.as_str() {
            let _ = std::fs::remove_dir_all(d.path());
        }
    }
    log::info!("explorer menus: {clsid} -> {}", copy.display());
    *STAMP.lock().unwrap_or_else(|e| e.into_inner()) = Some(stamp);
    true
}

/// No more menus made in Explorer (the setting off, Deskboxes off or uninstalled). Explorer keeps
/// a copy it loaded until it restarts: that copy is removed by the next `register`.
pub fn unregister() {
    if reg::key_exists(HANDLER_KEY) {
        let _ = reg::delete_tree(HANDLER_KEY);
    }
    for k in our_clsids() {
        let _ = reg::delete_tree(&format!(r"{CLSID_KEY}\{k}"));
    }
    *STAMP.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

/// Copies of our DLL (uninstall: those Explorer has let go of).
pub fn remove_copies() {
    if let Some(root) = copies_dir() {
        let _ = std::fs::remove_dir_all(root);
    }
}

/// Our CLSIDs' key names under HKCU\Software\Classes\CLSID.
fn our_clsids() -> Vec<String> {
    let mut out = vec![];
    unsafe {
        let k = crate::wide(CLSID_KEY);
        let mut h = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, crate::pcw(&k), None, KEY_READ, &mut h).is_err() {
            return out;
        }
        let mut i = 0;
        loop {
            let mut name = [0u16; 256];
            let mut n = name.len() as u32;
            if RegEnumKeyExW(h, i, Some(PWSTR(name.as_mut_ptr())), &mut n, None, None, None, None).is_err() {
                break;
            }
            let s = String::from_utf16_lossy(&name[..n as usize]);
            if s.to_uppercase().starts_with(CLSID_PREFIX) {
                out.push(s);
            }
            i += 1;
        }
        let _ = RegCloseKey(h);
    }
    out
}

static SERVED: AtomicBool = AtomicBool::new(false);

/// In Explorer (our DLL, when Explorer first asks its handler for entries): offer our class
/// factory in the running object table under this build's name, for as long as Explorer runs.
/// Only on the thread of Explorer's desktop: our menu host (which makes the desktop's menu too, at
/// start), a dllhost or a File Explorer window load the handler as well, and a factory of theirs
/// found first made the menus over there (their pictures came out on black in Explorer, its
/// extensions' too, 2026-11-29).
pub fn serve(stamp: &str) {
    let desktop = unsafe { GetWindowThreadProcessId(hide::defview(), None) };
    if desktop != unsafe { windows::Win32::System::Threading::GetCurrentThreadId() } {
        return;
    }
    if SERVED.swap(true, Ordering::SeqCst) {
        return;
    }
    let r = unsafe {
        GetRunningObjectTable(0).and_then(|rot| {
            let mk = CreateItemMoniker(windows::core::w!("!"), &windows::core::HSTRING::from(rot_name(stamp)))?;
            let f: IClassFactory = Factory.into();
            rot.Register(ROTFLAGS_REGISTRATIONKEEPSALIVE, &f, &mk)
        })
    };
    if r.is_err() {
        SERVED.store(false, Ordering::SeqCst);
    }
}

/// The factory is offered: the DLL must stay loaded (the table holds our object).
pub fn serving() -> bool {
    SERVED.load(Ordering::SeqCst)
}

#[implement(IClassFactory)]
struct Factory;

impl IClassFactory_Impl for Factory_Impl {
    fn CreateInstance(&self, outer: Ref<IUnknown>, iid: *const GUID, out: *mut *mut std::ffi::c_void) -> windows::core::Result<()> {
        guard(|| unsafe {
            if out.is_null() {
                return Err(E_POINTER.into());
            }
            *out = std::ptr::null_mut();
            if iid.is_null() {
                return Err(E_POINTER.into());
            }
            if outer.is_some() {
                return Err(CLASS_E_NOAGGREGATION.into());
            }
            let cm: IContextMenu = Composite::new(true, None).into();
            cm.query(iid, out).ok()
        })
    }
    fn LockServer(&self, _: BOOL) -> windows::core::Result<()> {
        Ok(())
    }
}

/// A panic must not reach Explorer (it would end it): an error instead.
fn guard<T>(f: impl FnOnce() -> windows::core::Result<T>) -> windows::core::Result<T> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).unwrap_or_else(|_| Err(E_UNEXPECTED.into()))
}

/// The factory of this build in Explorer, if Explorer has our DLL loaded.
unsafe fn factory(stamp: &str) -> Option<IClassFactory> {
    let rot = GetRunningObjectTable(0).ok()?;
    let mk = CreateItemMoniker(windows::core::w!("!"), &windows::core::HSTRING::from(rot_name(stamp))).ok()?;
    rot.GetObject(&mk).ok()?.cast().ok()
}

/// Explorer whose loading of our handler was already asked for (a pid): not again.
static ASKED_PID: AtomicU32 = AtomicU32::new(0);

/// Have Explorer load our handler (it does when it makes its desktop's background menu): once per
/// Explorer. Explorer's handlers' QueryContextMenu runs on a menu that is never shown.
unsafe fn load_in_explorer(view: &IShellView) {
    let mut pid = 0u32;
    GetWindowThreadProcessId(hide::defview(), Some(&mut pid));
    if pid == 0 || ASKED_PID.swap(pid, Ordering::SeqCst) == pid {
        return;
    }
    let t = std::time::Instant::now();
    if let (Ok(cm), Ok(m)) = (view.GetItemObject::<IContextMenu>(SVGIO_BACKGROUND), CreatePopupMenu()) {
        let _ = cm.QueryContextMenu(m, 0, 1, 0x7fff, CMF_NORMAL);
        let _ = DestroyMenu(m);
    }
    log::info!("explorer menus: asked Explorer to load our handler ({:.0} ms)", t.elapsed().as_secs_f64() * 1000.0);
}

/// Ahead of the first menu (with COM on this thread): our DLL loaded in Explorer.
pub fn prepare() {
    let Some(stamp) = STAMP.lock().unwrap_or_else(|e| e.into_inner()).clone() else { return };
    unsafe {
        if factory(&stamp).is_none() {
            if let Ok(view) = hide::desktop_folder_view().and_then(|fv| fv.cast::<IShellView>()) {
                load_in_explorer(&view);
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------
// The menu.

/// One of our entries (the app's menu entries, as it sends them to the shell host).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Item {
    pub id: String,
    /// Plain text, or "@dll,-id" (Windows' own).
    pub text: String,
    pub checked: bool,
    pub radio: bool,
    pub disabled: bool,
    pub separator: bool,
    pub children: Vec<Item>,
    /// Its picture (made in Explorer only): a Segoe Fluent Icons glyph, an icon ("path,index") or
    /// a color ("#RRGGBB").
    pub glyph: String,
    pub icon: String,
    pub color: String,
}

/// Our part of a menu Explorer shows.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Ours {
    /// Explorer's own entries too (not for a widget's or a page's menu).
    pub explorer: bool,
    /// Above everything (Box settings, a widget's entries, an icon's own entries).
    pub top: Vec<Item>,
    /// Explorer's entries that do ours (see `own_entries`): the one with the same text stays where
    /// Explorer (and Shell's config) put it, with our check mark, and picking it does ours.
    pub own: Vec<Item>,
    /// Before Explorer's New (the Deskboxes submenu).
    pub before_new: Vec<Item>,
    /// Before Properties (an icon's menu).
    pub before_props: Vec<Item>,
    /// At the end.
    pub end: Vec<Item>,
}

/// A menu to show: Explorer's for `items` (none: the background) of its desktop or of `folder`,
/// with `ours`. Picks go to `hwnd` (WM_COPYDATA, `pick_of`) from a menu made in Explorer.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Spec {
    folder: Option<String>,
    items: Vec<String>,
    ours: Ours,
    hwnd: isize,
}

/// WM_COPYDATA's dwData for a pick from a menu made in Explorer.
const PICK_DATA: usize = 0x4442_4D50;

/// What was picked in a menu Explorer showed.
#[derive(Debug, PartialEq, Serialize, Deserialize)]
pub enum Pick {
    /// One of ours (or Explorer's Rename / Delete: "rename" / "delete"): its id.
    Ours(String),
    /// One of Explorer's: "new" for one of New's (a file or folder is made), else its verb, or "".
    Explorer(String),
}

/// A pick sent by a menu made in Explorer (WM_COPYDATA's lParam), if it is one.
///
/// # Safety
/// `l` is the lParam of a WM_COPYDATA being handled.
pub unsafe fn pick_of(l: LPARAM) -> Option<Pick> {
    let cd = (l.0 as *const COPYDATASTRUCT).as_ref()?;
    if cd.dwData != PICK_DATA || cd.lpData.is_null() {
        return None;
    }
    serde_json::from_slice(std::slice::from_raw_parts(cd.lpData as *const u8, cd.cbData as usize)).ok()
}

/// Let picks through from Explorer (WM_COPYDATA) if Deskboxes runs elevated.
pub fn allow_picks(hwnd: HWND) {
    unsafe {
        let _ = ChangeWindowMessageFilterEx(hwnd, WM_COPYDATA, MSGFLT_ALLOW, None);
    }
}

// ---------------------------------------------------------------------------------------------
// Explorer's entries.

// Windows' texts for Explorer's entries we look for (its menus' verbs do not cross processes:
// Explorer's IContextMenu stub hands back one character of them). As in shellhost/
// menu_policy.json's "desktopOwnEntries": the desktop view's menu (shell32 MENU 215 on 26H2),
// View and Sort by by position, the rest by command id; an item's menu (MENU 210, 211); "New".
const OWN_MENU: u16 = 215;
const VIEW_POS: [u32; 2] = [0, 2];
const SORT_POS: [u32; 2] = [0, 3];
const CMD_REFRESH: u32 = 28931;
const CMD_PASTE: u32 = 28698;
const CMD_PASTELINK: u32 = 28700;
const CMD_UNDO: u32 = 28699;
const CMD_REDO: u32 = 28704;
const ITEM_MENU: u16 = 210;
const CMD_DELETE: u32 = 17;
const CMD_RENAME: u32 = 18;
const PROPS_MENU: u16 = 211;
const CMD_PROPERTIES: u32 = 19;
const STR_NEW: u32 = 30315;
const DESKTOP_MENU: u16 = 218;
const CMD_SHOW_ICONS: u32 = 29698;

/// Windows' texts (with their "&" and "\tCtrl+Z").
#[derive(Clone, Default)]
struct Texts {
    /// View, Sort by, Refresh, Paste, Paste shortcut, Undo, Redo.
    own: Vec<String>,
    new: String,
    delete: String,
    rename: String,
    properties: String,
    /// The desktop's View › Show desktop icons.
    show_icons: String,
}

fn texts() -> Texts {
    static TEXTS: Mutex<Option<Texts>> = Mutex::new(None);
    let mut t = TEXTS.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(t) = &*t {
        return t.clone();
    }
    let mut out = Texts::default();
    unsafe {
        let Ok(m) = LoadLibraryExW(windows::core::w!("shell32.dll"), None, LOAD_LIBRARY_AS_DATAFILE | LOAD_LIBRARY_AS_IMAGE_RESOURCE) else { return out };
        let m = HINSTANCE(m.0);
        let text = |h: HMENU, item: u32, flags: MENU_ITEM_FLAGS| {
            let mut b = [0u16; 256];
            let n = GetMenuStringW(h, item, Some(&mut b), flags);
            String::from_utf16_lossy(&b[..n.max(0) as usize])
        };
        let menu = |id: u16| LoadMenuW(Some(m), PCWSTR(id as usize as *const u16)).ok();
        if let Some(menu) = menu(OWN_MENU) {
            let sub = GetSubMenu(menu, VIEW_POS[0] as i32);
            out.own = vec![
                text(sub, VIEW_POS[1], MF_BYPOSITION),
                text(sub, SORT_POS[1], MF_BYPOSITION),
                text(menu, CMD_REFRESH, MF_BYCOMMAND),
                text(menu, CMD_PASTE, MF_BYCOMMAND),
                text(menu, CMD_PASTELINK, MF_BYCOMMAND),
                text(menu, CMD_UNDO, MF_BYCOMMAND),
                text(menu, CMD_REDO, MF_BYCOMMAND),
            ];
            let _ = DestroyMenu(menu);
        }
        if let Some(menu) = menu(ITEM_MENU) {
            out.delete = text(menu, CMD_DELETE, MF_BYCOMMAND);
            out.rename = text(menu, CMD_RENAME, MF_BYCOMMAND);
            let _ = DestroyMenu(menu);
        }
        if let Some(menu) = menu(PROPS_MENU) {
            out.properties = text(menu, CMD_PROPERTIES, MF_BYCOMMAND);
            let _ = DestroyMenu(menu);
        }
        if let Some(menu) = menu(DESKTOP_MENU) {
            out.show_icons = text(menu, CMD_SHOW_ICONS, MF_BYCOMMAND);
            let _ = DestroyMenu(menu);
        }
        let mut b = [0u16; 256];
        let n = LoadStringW(Some(m), STR_NEW, PWSTR(b.as_mut_ptr()), b.len() as i32);
        out.new = String::from_utf16_lossy(&b[..n.max(0) as usize]);
        let _ = FreeLibrary(HMODULE(m.0));
    }
    *t = Some(out.clone());
    out
}

/// "&Undo\tCtrl+Z" → "undo" (for comparing with what Explorer shows: "Undo Rename\tCtrl+Z").
fn bare(s: &str) -> String {
    s.split('\t').next().unwrap_or("").replace('&', "").trim().to_lowercase()
}

/// Explorer's entries of the desktop or a box that do ours (`Ours::own`): `view` and `sort` (our
/// entries in Windows' words: Large icons, Show desktop icons, Name...), Refresh, Paste, Paste
/// shortcut; Undo / Redo when we can (`undo` / `redo`: what they would do, "Undo Move", shown in
/// place of Explorer's). Explorer's other entries (Auto arrange, Display settings...) stay its own.
pub fn own_entries(view: Vec<Item>, sort: Vec<Item>, undo: Option<&str>, redo: Option<&str>) -> Vec<Item> {
    let tx = texts();
    let t = &tx.own;
    if t.len() < 7 {
        return vec![];
    }
    let tab = |s: &str| s.find('\t').map(|i| s[i..].to_string()).unwrap_or_default();
    let e = |id: &str, text: String| Item { id: id.into(), text, ..Default::default() };
    let mut v: Vec<Item> = view
        .into_iter()
        .chain(sort)
        .filter(|i| !i.separator && i.children.is_empty() && !i.id.is_empty())
        .map(|i| if i.id == "showdesktop" { Item { text: tx.show_icons.clone(), ..i } } else { i })
        .collect();
    v.push(e("refresh", t[2].clone()));
    v.push(e("paste", t[3].clone()));
    v.push(e("pastelink", t[4].clone()));
    if let Some(u) = undo {
        v.push(e("undo", if u.is_empty() { t[5].clone() } else { format!("{u}{}", tab(&t[5])) }));
    }
    if let Some(r) = redo {
        v.push(e("redo", if r.is_empty() { t[6].clone() } else { format!("{r}{}", tab(&t[6])) }));
    }
    v
}

/// Windows' "Sort by".
pub fn sort_by_text() -> String {
    texts().own.get(1).cloned().unwrap_or_default()
}

/// What an entry of Explorer's is matched by (bare): Windows' text; for Undo / Redo the start of it
/// (Explorer's say what they undo: "Undo Delete").
fn match_key(it: &Item) -> (String, bool) {
    let t = texts();
    match it.id.as_str() {
        "undo" if t.own.len() > 5 => (bare(&t.own[5]), true),
        "redo" if t.own.len() > 6 => (bare(&t.own[6]), true),
        _ => (bare(&resolve_text(&it.text)), false),
    }
}

/// "@dll,-id" → Windows' text.
fn resolve_text(s: &str) -> String {
    if !s.starts_with('@') {
        return s.to_string();
    }
    let src: Vec<u16> = s.encode_utf16().chain(Some(0)).collect();
    let mut out = [0u16; 512];
    match unsafe { SHLoadIndirectString(PCWSTR(src.as_ptr()), &mut out, None) } {
        Ok(()) => String::from_utf16_lossy(&out[..out.iter().position(|&c| c == 0).unwrap_or(0)]),
        Err(_) => s.to_string(),
    }
}

unsafe fn item_text(menu: HMENU, pos: u32) -> String {
    let mut b = [0u16; 256];
    let n = GetMenuStringW(menu, pos, Some(&mut b), MF_BYPOSITION);
    String::from_utf16_lossy(&b[..n.max(0) as usize])
}

unsafe fn is_separator(menu: HMENU, pos: u32) -> bool {
    let mut mi = MENUITEMINFOW { cbSize: std::mem::size_of::<MENUITEMINFOW>() as u32, fMask: MIIM_FTYPE, ..Default::default() };
    GetMenuItemInfoW(menu, pos, true, &mut mi).is_ok() && (mi.fType.0 & MFT_SEPARATOR.0) != 0
}

unsafe fn item_id(menu: HMENU, pos: u32) -> u32 {
    let mut mi = MENUITEMINFOW { cbSize: std::mem::size_of::<MENUITEMINFOW>() as u32, fMask: MIIM_ID, ..Default::default() };
    if GetMenuItemInfoW(menu, pos, true, &mut mi).is_ok() {
        mi.wID
    } else {
        0
    }
}

fn count(menu: HMENU) -> u32 {
    unsafe { GetMenuItemCount(Some(menu)) }.max(0) as u32
}

#[implement(IContextMenu, IContextMenu2, IContextMenu3, IPersistStream, windows::Win32::System::Ole::IObjectWithSite)]
struct Composite {
    /// Made in Explorer (by our DLL): Explorer's menu is made in `Load`, in Explorer, so its verbs
    /// work, and our entries get pictures.
    in_explorer: bool,
    state: Mutex<State>,
    /// Made here: hears picks (on another thread). In Explorer: None (they go to `Spec::hwnd`).
    pick: Option<Box<dyn Fn(Pick) + Send + Sync>>,
}

#[derive(Default)]
struct State {
    spec: Spec,
    /// Explorer's menu (called on any thread when made here).
    inner: Option<AgileReference<IContextMenu>>,
    built: Built,
    /// Pictures made for our entries (HBITMAPs), deleted with the menu.
    pictures: Vec<isize>,
    /// What Explorer set as the menu's site (its view), passed on to its own menu: some handlers
    /// add their entries only with it (AMD Software's on the desktop).
    site: Option<AgileReference<IUnknown>>,
}

#[derive(Default)]
struct Built {
    /// The menu's first id. Explorer's entries keep theirs from there (as when Explorer shows its
    /// own menu: Shell finds them by them); ours follow, from `first + ours_at`.
    first: u32,
    ours_at: u32,
    /// Our entries' ids, by offset from `ours_at`.
    ids: Vec<String>,
    /// Explorer's entries that do ours (offsets from `first`, our ids): `Ours::own`, and Rename
    /// and Delete (ours edit the name in place, where Explorer's would on its hidden desktop, and
    /// can be undone).
    taken: Vec<(u32, String)>,
    /// Explorer's New submenu, and the ids in it once it opened (it fills on opening).
    new_menu: isize,
    new_ids: Vec<u32>,
}

impl Drop for Composite {
    fn drop(&mut self) {
        let s = self.state.get_mut().unwrap_or_else(|e| e.into_inner());
        for &p in &s.pictures {
            unsafe {
                let _ = DeleteObject(HGDIOBJ(p as _));
            }
        }
    }
}

impl Composite {
    fn new(in_explorer: bool, pick: Option<Box<dyn Fn(Pick) + Send + Sync>>) -> Self {
        Composite { in_explorer, state: Mutex::new(State::default()), pick }
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn inner(&self) -> Option<IContextMenu> {
        self.state().inner.as_ref().and_then(|a| a.resolve().ok())
    }

    fn deliver(&self, p: Pick) {
        if let Some(f) = &self.pick {
            return f(p);
        }
        let hwnd = self.state().spec.hwnd;
        let Ok(data) = serde_json::to_vec(&p) else { return };
        let cd = COPYDATASTRUCT { dwData: PICK_DATA, cbData: data.len() as u32, lpData: data.as_ptr() as _ };
        unsafe {
            let _ = SendMessageTimeoutW(HWND(hwnd as _), WM_COPYDATA, WPARAM(0), LPARAM(&cd as *const _ as isize), SMTO_ABORTIFHUNG | SMTO_BLOCK, 3000, None);
        }
    }

    /// Put `items` into `menu` at `pos` (their ids appended to `ids`; pictures, in Explorer, to
    /// `pictures`).
    unsafe fn insert(&self, menu: HMENU, mut pos: u32, items: &[Item], (first, last): (u32, u32), ids: &mut Vec<String>, pictures: &mut Vec<isize>) {
        for it in items {
            let (id_start, picture_start) = (ids.len(), pictures.len());
            let mut text: Vec<u16> = resolve_text(&it.text).encode_utf16().chain(Some(0)).collect();
            let mut mi = MENUITEMINFOW { cbSize: std::mem::size_of::<MENUITEMINFOW>() as u32, ..Default::default() };
            if it.separator {
                mi.fMask = MIIM_FTYPE;
                mi.fType = MFT_SEPARATOR;
            } else {
                mi.fMask = MIIM_ID | MIIM_STRING | MIIM_STATE | MIIM_FTYPE;
                mi.dwTypeData = PWSTR(text.as_mut_ptr());
                mi.fType = if it.radio { MFT_RADIOCHECK } else { MFT_STRING };
                mi.fState = MENU_ITEM_STATE((if it.checked { MFS_CHECKED.0 } else { 0 }) | (if it.disabled { MFS_DISABLED.0 } else { 0 }));
                let Some(id) = first.checked_add(ids.len() as u32).filter(|id| *id <= last) else { continue };
                mi.wID = id;
                ids.push(it.id.clone());
                if self.in_explorer {
                    if let Some(b) = picture(it) {
                        mi.fMask |= MIIM_BITMAP;
                        mi.hbmpItem = b;
                        pictures.push(b.0 as isize);
                    }
                }
                if !it.children.is_empty() {
                    if let Ok(sub) = CreatePopupMenu() {
                        self.insert(sub, 0, &it.children, (first, last), ids, pictures);
                        mi.fMask |= MIIM_SUBMENU;
                        mi.hSubMenu = sub;
                    }
                }
            }
            if InsertMenuItemW(menu, pos, true, &mi).is_ok() {
                pos += 1;
            } else {
                if !mi.hSubMenu.is_invalid() {
                    let _ = DestroyMenu(mi.hSubMenu);
                }
                ids.truncate(id_start);
                for bitmap in pictures.drain(picture_start..) {
                    let _ = DeleteObject(HGDIOBJ(bitmap as _));
                }
            }
        }
    }

    unsafe fn query(&self, menu: HMENU, index: u32, first: u32, last: u32, flags: u32) -> HRESULT {
        let o = self.state().spec.ours.clone();
        let inner = if o.explorer { self.inner() } else { None };
        let mut built = Built { first, ..Default::default() };
        let (mut ids, mut pictures) = (vec![], vec![]);
        let tx = texts();
        let before = count(menu);
        if let Some(i) = &inner {
            // Explorer's entries get the ids they get when Explorer shows its own menu (from
            // `first`): Shell matches the entries it changes by them. (Through the vtable: its
            // HRESULT carries how many ids it took.)
            let hr = (Interface::vtable(i).QueryContextMenu)(i.as_raw(), menu, index, first, last, flags);
            if hr.is_ok() {
                built.ours_at = (hr.0 & 0xffff) as u32;
            } else {
                log::warn!("explorer menu: Explorer's own entries: {hr:?}");
            }
        }
        let end = index + count(menu).saturating_sub(before);
        if inner.is_some() {
            // Explorer's entries that do ours stay as they are (Shell's config may have moved,
            // renamed or given them pictures); they get our check marks (and our Undo's text).
            let mut mine = o.own.clone();
            for (id, text) in [("rename", &tx.rename), ("delete", &tx.delete)] {
                if !text.is_empty() {
                    mine.push(Item { id: id.into(), text: text.clone(), ..Default::default() });
                }
            }
            let keys: Vec<(String, bool)> = mine.iter().map(match_key).collect();
            let view = tx.own.first().map(|s| bare(s)).unwrap_or_default();
            let sort = tx.own.get(1).map(|s| bare(s)).unwrap_or_default();
            let mut found = vec![];
            for p in index..end {
                let sub = GetSubMenu(menu, p as i32);
                if sub.is_invalid() {
                    take_one(menu, p, None, first, built.ours_at, &mine, &keys, &mut found);
                    continue;
                }
                let text = bare(&item_text(menu, p));
                let group = if !view.is_empty() && text == view {
                    MenuGroup::View
                } else if !sort.is_empty() && text == sort {
                    MenuGroup::Sort
                } else {
                    continue;
                };
                for child in 0..count(sub) {
                    if GetSubMenu(sub, child as i32).is_invalid() {
                        take_one(sub, child, Some(group), first, built.ours_at, &mine, &keys, &mut found);
                    }
                }
            }
            built.taken = found;
        }
        let find = |text: &str, end: u32| if text.is_empty() { None } else { (index..end).find(|&p| bare(&item_text(menu, p)) == bare(text)) };
        let new = find(&tx.new, end);
        if let Some(p) = new {
            built.new_menu = GetSubMenu(menu, p as i32).0 as isize;
        }
        // Ours, from the bottom up (so the places found stay right), with ids after Explorer's.
        let span = (first + built.ours_at, last);
        self.insert(menu, end, &o.end, span, &mut ids, &mut pictures);
        self.insert(menu, find(&tx.properties, end).unwrap_or(end), &o.before_props, span, &mut ids, &mut pictures);
        self.insert(menu, new.unwrap_or(end), &o.before_new, span, &mut ids, &mut pictures);
        let mut top = o.top.clone();
        if !top.is_empty() && count(menu) > index {
            top.push(Item { separator: true, ..Default::default() });
        }
        self.insert(menu, index, &top, span, &mut ids, &mut pictures);
        // No separator first, last or twice.
        let mut p = index;
        let mut prev_sep = true;
        while p < count(menu) {
            let s = is_separator(menu, p);
            if s && prev_sep {
                let _ = DeleteMenu(menu, p, MF_BYPOSITION);
            } else {
                prev_sep = s;
                p += 1;
            }
        }
        let c = count(menu);
        if c > 0 && is_separator(menu, c - 1) {
            let _ = DeleteMenu(menu, c - 1, MF_BYPOSITION);
        }
        let n = built.ours_at + ids.len() as u32;
        built.ids = ids;
        let mut s = self.state();
        s.built = built;
        s.pictures.extend(pictures);
        HRESULT(n as i32)
    }

    unsafe fn invoke(&self, pici: *const CMINVOKECOMMANDINFO) -> windows::core::Result<()> {
        if pici.is_null() {
            return Err(E_POINTER.into());
        }
        let size = (*pici).cbSize as usize;
        if size < std::mem::size_of::<CMINVOKECOMMANDINFO>() {
            return Err(E_INVALIDARG.into());
        }
        let verb = (*pici).lpVerb.0 as usize;
        // The SDK defines CMIC_MASK_UNICODE as SEE_MASK_UNICODE.
        let wide = if size >= std::mem::size_of::<CMINVOKECOMMANDINFOEX>() && (*pici).fMask & SEE_MASK_UNICODE != 0 {
            (*(pici.cast::<CMINVOKECOMMANDINFOEX>())).lpVerbW
        } else {
            PCWSTR::null()
        };
        // A Unicode string takes precedence. A numeric offset, including zero, is in lpVerb.
        let wide_string = (wide.0 as usize) >> 16 != 0;
        let by_id = !wide_string && verb >> 16 == 0;
        let off = verb as u32;
        let (ours, taken, new) = {
            let s = self.state();
            let b = &s.built;
            let ours = off.checked_sub(b.ours_at).and_then(|k| b.ids.get(k as usize)).cloned();
            (ours, b.taken.iter().find(|(o, _)| *o == off).map(|(_, v)| v.clone()), b.new_ids.contains(&b.first.wrapping_add(off)))
        };
        if by_id {
            if let Some(id) = ours.or(taken) {
                self.deliver(Pick::Ours(id));
                return Ok(());
            }
        }
        let Some(i) = self.inner() else { return Err(E_FAIL.into()) };
        let mut name = String::new();
        if by_id {
            if new {
                name = "new".into();
            } else if self.in_explorer {
                name = verb_of(&i, off);
            }
        } else if wide_string {
            name = wide.to_string()?;
        } else if let Ok(s) = (*pici).lpVerb.to_string() {
            name = s;
        }
        if ["rename", "delete"].iter().any(|v| name.eq_ignore_ascii_case(v)) {
            self.deliver(Pick::Ours(name.to_lowercase()));
            return Ok(());
        }
        // Explorer's: its ids are its own, so the call goes on as it is.
        let r = i.InvokeCommand(pici);
        self.deliver(Pick::Explorer(name));
        r
    }

    /// A submenu opened (WM_INITMENUPOPUP, after Explorer filled it): New's ids, if it is New.
    unsafe fn opened(&self, m: u32, w: WPARAM) {
        if m == WM_INITMENUPOPUP {
            let mut s = self.state();
            let b = &mut s.built;
            if b.new_menu != 0 && w.0 as isize == b.new_menu {
                let sub = HMENU(w.0 as _);
                b.new_ids = (0..count(sub)).map(|p| item_id(sub, p)).collect();
            }
        }
    }

    /// The menu to show (in Explorer: Explorer's menu made now, on its desktop's thread, where
    /// the menu is used). E_NOT_THERE: Explorer has no menu for that.
    unsafe fn load(&self, spec: Spec) -> windows::core::Result<()> {
        if self.in_explorer && spec.ours.explorer {
            let inner = make_inner(spec.folder.as_deref(), &spec.items)?.ok_or(windows::core::Error::from(E_NOT_THERE))?;
            self.state().inner = Some(AgileReference::new(&inner)?);
        }
        self.state().spec = spec;
        Ok(())
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum MenuGroup {
    View,
    Sort,
}

/// Match a native entry by its label and its menu position.
#[allow(clippy::too_many_arguments)]
unsafe fn take_one(menu: HMENU, pos: u32, group: Option<MenuGroup>, first: u32, theirs: u32, mine: &[Item], keys: &[(String, bool)], found: &mut Vec<(u32, String)>) {
    let off = item_id(menu, pos).wrapping_sub(first);
    if off >= theirs || is_separator(menu, pos) {
        return;
    }
    let t = bare(&item_text(menu, pos));
    let Some(k) = keys.iter().zip(mine).position(|((key, prefix), it)| {
        let expected = if it.id == "showdesktop" || it.id.starts_with("iconsize.") {
            Some(MenuGroup::View)
        } else if it.id.starts_with("sort.") {
            Some(MenuGroup::Sort)
        } else {
            None
        };
        group == expected && !key.is_empty() && (t == *key || (*prefix && t.starts_with(&format!("{key} "))))
    }) else { return };
    let it = &mine[k];
    found.push((off, it.id.clone()));
    let mut mi = MENUITEMINFOW { cbSize: std::mem::size_of::<MENUITEMINFOW>() as u32, ..Default::default() };
    if group.is_some() {
        mi.fMask = MIIM_STATE | MIIM_FTYPE;
        if GetMenuItemInfoW(menu, pos, true, &mut mi).is_ok() {
            mi.fState = MENU_ITEM_STATE((mi.fState.0 & !MFS_CHECKED.0) | if it.checked { MFS_CHECKED.0 } else { 0 });
            if it.radio {
                mi.fType |= MFT_RADIOCHECK;
            }
            let _ = SetMenuItemInfoW(menu, pos, true, &mi);
        }
    } else if keys[k].1 {
        let mut text: Vec<u16> = resolve_text(&it.text).encode_utf16().chain(Some(0)).collect();
        mi.fMask = MIIM_STRING;
        mi.dwTypeData = PWSTR(text.as_mut_ptr());
        let _ = SetMenuItemInfoW(menu, pos, true, &mi);
    }
}

/// Explorer has no menu for that (an item not on its desktop or not in that folder).
const E_NOT_THERE: HRESULT = HRESULT(0x8007_0490u32 as i32); // HRESULT_FROM_WIN32(ERROR_NOT_FOUND)

/// Explorer's verb for one of its entries (in Explorer only: across processes it comes cut).
unsafe fn verb_of(inner: &IContextMenu, off: u32) -> String {
    let mut b = [0u16; 128];
    match inner.GetCommandString(off as usize, GCS_VERBW, None, PSTR(b.as_mut_ptr() as _), b.len() as u32) {
        Ok(()) => String::from_utf16_lossy(&b[..b.iter().position(|&c| c == 0).unwrap_or(0)]),
        Err(_) => String::new(),
    }
}

impl IContextMenu_Impl for Composite_Impl {
    fn QueryContextMenu(&self, menu: HMENU, index: u32, first: u32, last: u32, flags: u32) -> HRESULT {
        guard(|| Ok(unsafe { self.query(menu, index, first, last, flags) })).unwrap_or(E_UNEXPECTED)
    }

    fn InvokeCommand(&self, pici: *const CMINVOKECOMMANDINFO) -> windows::core::Result<()> {
        guard(|| unsafe { self.invoke(pici) })
    }

    fn GetCommandString(&self, id: usize, t: u32, r: *const u32, name: PSTR, cch: u32) -> windows::core::Result<()> {
        // Made here, none, for Explorer's entries too: theirs would reach Explorer as their first
        // letter (its stub carries one character), and Nilesoft Shell drops entries whose verbs
        // look alike ("c" for Cut and Copy) with `modify.remove.duplicate`. In Explorer, theirs.
        if !self.in_explorer || id >= self.state().built.ours_at as usize {
            return Err(E_NOTIMPL.into());
        }
        guard(|| {
            let i = self.inner().ok_or(windows::core::Error::from(E_NOTIMPL))?;
            unsafe { i.GetCommandString(id, t, (!r.is_null()).then_some(r), name, cch) }
        })
    }
}

impl IContextMenu2_Impl for Composite_Impl {
    fn HandleMenuMsg(&self, m: u32, w: WPARAM, l: LPARAM) -> windows::core::Result<()> {
        guard(|| {
            let r = match self.inner().and_then(|i| i.cast::<IContextMenu2>().ok()) {
                Some(c) => unsafe { c.HandleMenuMsg(m, w, l) },
                None => Ok(()),
            };
            unsafe { self.opened(m, w) };
            r
        })
    }
}

impl IContextMenu3_Impl for Composite_Impl {
    fn HandleMenuMsg2(&self, m: u32, w: WPARAM, l: LPARAM, r: *mut LRESULT) -> windows::core::Result<()> {
        // Their dynamic submenus (New, Open with, Send to) fill on WM_INITMENUPOPUP.
        guard(|| {
            let res = match self.inner().and_then(|i| i.cast::<IContextMenu3>().ok()) {
                Some(c) => unsafe {
                    // (Across processes, Explorer's stub takes no null result pointer.)
                    let mut local = LRESULT(0);
                    let out = if r.is_null() { &mut local as *mut LRESULT } else { r };
                    c.HandleMenuMsg2(m, w, l, Some(out))
                },
                None => {
                    let c2 = self.inner().and_then(|i| i.cast::<IContextMenu2>().ok());
                    match c2 {
                        Some(c) => unsafe { c.HandleMenuMsg(m, w, l) },
                        None => Ok(()),
                    }
                }
            };
            unsafe { self.opened(m, w) };
            res
        })
    }
}

impl windows::Win32::System::Ole::IObjectWithSite_Impl for Composite_Impl {
    fn SetSite(&self, site: Ref<IUnknown>) -> windows::core::Result<()> {
        guard(|| {
            let site = site.as_ref().cloned();
            self.state().site = site.as_ref().and_then(|u| AgileReference::new(u).ok());
            if let Some(o) = self.inner().and_then(|i| i.cast::<windows::Win32::System::Ole::IObjectWithSite>().ok()) {
                unsafe {
                    let _ = o.SetSite(site.as_ref());
                }
            }
            Ok(())
        })
    }

    fn GetSite(&self, iid: *const GUID, out: *mut *mut std::ffi::c_void) -> windows::core::Result<()> {
        guard(|| unsafe {
            if out.is_null() {
                return Err(E_POINTER.into());
            }
            *out = std::ptr::null_mut();
            if iid.is_null() {
                return Err(E_POINTER.into());
            }
            let site = self.state().site.as_ref().and_then(|a| a.resolve().ok()).ok_or(windows::core::Error::from(E_FAIL))?;
            site.query(iid, out).ok()
        })
    }
}

impl IPersist_Impl for Composite_Impl {
    fn GetClassID(&self) -> windows::core::Result<GUID> {
        Err(E_NOTIMPL.into())
    }
}

impl IPersistStream_Impl for Composite_Impl {
    fn IsDirty(&self) -> HRESULT {
        S_FALSE
    }

    /// The menu to show (`Spec`, JSON), from Deskboxes.
    fn Load(&self, stm: Ref<IStream>) -> windows::core::Result<()> {
        guard(|| unsafe {
            let stm = stm.ok()?;
            let mut data = vec![];
            let mut buf = [0u8; 16384];
            loop {
                let mut n = 0u32;
                stm.Read(buf.as_mut_ptr() as _, buf.len() as u32, Some(&mut n)).ok()?;
                if n == 0 {
                    break;
                }
                data.extend_from_slice(&buf[..n as usize]);
                if data.len() > 16 << 20 {
                    return Err(E_INVALIDARG.into());
                }
            }
            let spec: Spec = serde_json::from_slice(&data).map_err(|_| windows::core::Error::from(E_INVALIDARG))?;
            self.load(spec)
        })
    }

    fn Save(&self, _: Ref<IStream>, _: BOOL) -> windows::core::Result<()> {
        Err(E_NOTIMPL.into())
    }

    fn GetSizeMax(&self) -> windows::core::Result<u64> {
        Err(E_NOTIMPL.into())
    }
}

// ---------------------------------------------------------------------------------------------
// Pictures (made in Explorer: a bitmap from another process does not draw there).

/// A 32-bit premultiplied picture for a menu entry, the menu's small icon size.
unsafe fn picture(it: &Item) -> Option<HBITMAP> {
    if it.glyph.is_empty() && it.icon.is_empty() && it.color.is_empty() {
        return None;
    }
    let screen = GetDC(None);
    let dpi = GetDeviceCaps(Some(screen), LOGPIXELSY).max(96);
    ReleaseDC(None, screen);
    let px = (16 * dpi / 96).clamp(16, 64);
    let bi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: px, biHeight: -px, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB.0, ..Default::default() },
        ..Default::default()
    };
    let mut bits = std::ptr::null_mut();
    let bmp = CreateDIBSection(None, &bi, DIB_RGB_COLORS, &mut bits, None, 0).ok()?;
    let n = (px * px) as usize;
    let pix = std::slice::from_raw_parts_mut(bits as *mut u32, n);
    let drawn = if !it.color.is_empty() {
        swatch(pix, px, &it.color)
    } else if !it.icon.is_empty() {
        icon(pix, px, &it.icon)
    } else {
        glyph(bmp, pix, px, &it.glyph)
    };
    if !drawn {
        let _ = DeleteObject(bmp.into());
        return None;
    }
    Some(bmp)
}

/// Premultiplied BGRA.
fn bgra(r: u32, g: u32, b: u32, a: u32) -> u32 {
    (a << 24) | ((r * a / 255) << 16) | ((g * a / 255) << 8) | (b * a / 255)
}

/// A round swatch of "#RRGGBB" (a box color), edged.
fn swatch(pix: &mut [u32], px: i32, color: &str) -> bool {
    let Ok(v) = u32::from_str_radix(color.trim_start_matches('#'), 16) else { return false };
    let (r, g, b) = ((v >> 16) & 255, (v >> 8) & 255, v & 255);
    let c = px as f32 / 2.0;
    let rad = px as f32 * 0.4;
    for y in 0..px {
        for x in 0..px {
            let d = ((x as f32 + 0.5 - c).powi(2) + (y as f32 + 0.5 - c).powi(2)).sqrt();
            let a = ((rad - d + 0.5).clamp(0.0, 1.0) * 255.0) as u32;
            pix[(y * px + x) as usize] = bgra(r, g, b, a);
        }
    }
    true
}

/// An icon "path,index" (the app's own, for the Deskboxes submenu).
unsafe fn icon(pix: &mut [u32], px: i32, spec: &str) -> bool {
    let (path, idx) = match spec.rsplit_once(',') {
        Some((p, i)) => (p, i.trim().parse::<i32>().unwrap_or(0)),
        None => (spec, 0),
    };
    let mut file = [0u16; 260];
    for (d, s) in file.iter_mut().zip(path.encode_utf16().take(259)) {
        *d = s;
    }
    let mut hicon = [HICON::default()];
    if PrivateExtractIconsW(&file, idx, px, px, Some(&mut hicon), None, 0) == 0 || hicon[0].is_invalid() {
        return false;
    }
    let mut ok = false;
    let mut ii = ICONINFO::default();
    if GetIconInfo(hicon[0], &mut ii).is_ok() {
        let dc = CreateCompatibleDC(None);
        let mut bi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: px, biHeight: -px, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB.0, ..Default::default() },
            ..Default::default()
        };
        if !ii.hbmColor.is_invalid() && GetDIBits(dc, ii.hbmColor, 0, px as u32, Some(pix.as_mut_ptr() as _), &mut bi, DIB_RGB_COLORS) == px {
            // Straight alpha in an icon; a menu's picture is premultiplied (no alpha: opaque).
            let any_alpha = pix.iter().any(|p| p >> 24 != 0);
            for p in pix.iter_mut() {
                let a = if any_alpha { *p >> 24 } else { 255 };
                *p = bgra((*p >> 16) & 255, (*p >> 8) & 255, *p & 255, a);
            }
            ok = true;
        }
        let _ = DeleteDC(dc);
        let _ = DeleteObject(ii.hbmColor.into());
        let _ = DeleteObject(ii.hbmMask.into());
    }
    let _ = DestroyIcon(hicon[0]);
    ok
}

/// A Segoe Fluent Icons glyph, in the menu's text color for Windows' app mode.
unsafe fn glyph(bmp: HBITMAP, pix: &mut [u32], px: i32, g: &str) -> bool {
    let dc = CreateCompatibleDC(None);
    let old = SelectObject(dc, bmp.into());
    let mut drawn = false;
    for face in [windows::core::w!("Segoe Fluent Icons"), windows::core::w!("Segoe MDL2 Assets")] {
        let font = CreateFontW(-(px * 7 / 8), 0, 0, 0, 400, 0, 0, 0, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, ANTIALIASED_QUALITY, 0, face);
        if font.is_invalid() {
            continue;
        }
        let of = SelectObject(dc, font.into());
        let mut got = [0u16; 64];
        let n = GetTextFaceW(dc, Some(&mut got));
        let same = n > 0 && String::from_utf16_lossy(&got[..(n as usize).saturating_sub(1)]).eq_ignore_ascii_case(&face.to_string().unwrap_or_default());
        if same {
            pix.fill(0);
            SetBkMode(dc, TRANSPARENT);
            SetTextColor(dc, COLORREF(0x00FF_FFFF));
            let mut t: Vec<u16> = g.encode_utf16().collect();
            let mut rc = RECT { left: 0, top: 0, right: px, bottom: px };
            DrawTextW(dc, &mut t, &mut rc, DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
            let _ = GdiFlush();
            // White on nothing: its coverage is the alpha.
            let (r, gg, b) = if reg::apps_use_light_theme() { (0x1B, 0x1B, 0x1B) } else { (0xFF, 0xFF, 0xFF) };
            for p in pix.iter_mut() {
                let a = (*p >> 16 & 255).max(*p >> 8 & 255).max(*p & 255);
                *p = bgra(r, gg, b, a);
            }
            drawn = true;
        }
        SelectObject(dc, of);
        let _ = DeleteObject(font.into());
        if drawn {
            break;
        }
    }
    SelectObject(dc, old);
    let _ = DeleteDC(dc);
    drawn
}

// ---------------------------------------------------------------------------------------------
// Showing a menu.

/// Explorer shows a classic menu at screen point (x, y), with `ours` in it: its own for `items`
/// (parsing names), or for the background when there are none, of its desktop or of `folder`
/// (a folder box's). Picks reach `hwnd` (WM_COPYDATA, `pick_of`) from a menu made in Explorer,
/// else `pick` (on another thread). Ok(false): Explorer has no menu for that (an item not in that
/// folder), so nothing was shown. Needs COM (STA) on this thread; returns when the menu closed.
pub fn show_menu(folder: Option<&str>, items: &[String], ours: Ours, x: i32, y: i32, hwnd: isize, pick: Box<dyn Fn(Pick) + Send + Sync>) -> windows::core::Result<bool> {
    unsafe {
        let fv = hide::desktop_folder_view()?;
        let view: IShellView = fv.cast()?;
        let spec = Spec { folder: folder.map(String::from), items: items.to_vec(), ours, hwnd };
        let cm: IContextMenu = match made_in_explorer(&view, &spec) {
            Ok(cm) => cm,
            Err(e) if e.code() == E_NOT_THERE => return Ok(false),
            // Explorer's own entries in a menu made here: their apps' pictures came out on black
            // (bitmaps do not cross processes, 2026-11-28). Ours is shown instead.
            Err(e) if spec.ours.explorer => {
                log::warn!("explorer menu: not made in Explorer ({e})");
                return Ok(false);
            }
            Err(e) => {
                log::info!("explorer menu: not made in Explorer ({e}): made here, without pictures");
                let c = Composite::new(false, Some(pick));
                c.state().spec = spec;
                c.into()
            }
        };
        let site: IContextMenuSite = view.cast::<IServiceProvider>()?.QueryService(&IFolderView::IID)?;
        let mut pid = 0u32;
        GetWindowThreadProcessId(hide::defview(), Some(&mut pid));
        let _ = AllowSetForegroundWindow(pid);
        // CMF_EXTENDEDVERBS: Windows 11 then shows the classic menu (where Shell draws), as for
        // Shift+right-click; with 0 it showed its new menu (seen on 26300). CMF_CANRENAME: Rename
        // is there (ours, see `query`).
        site.DoContextMenuPopup(&cm, CMF_EXTENDEDVERBS | CMF_CANRENAME, POINT { x, y })?;
        Ok(true)
    }
}

/// Our menu object made in Explorer by our DLL, with `spec` loaded. E_NOTIMPL: not registered.
unsafe fn made_in_explorer(view: &IShellView, spec: &Spec) -> windows::core::Result<IContextMenu> {
    let stamp = STAMP.lock().unwrap_or_else(|e| e.into_inner()).clone().ok_or(windows::core::Error::from(E_NOTIMPL))?;
    let f = match factory(&stamp) {
        Some(f) => f,
        None => {
            // (Explorer loads it on its own thread: a moment, on a slower PC.)
            let mut got = None;
            for _ in 0..2 {
                load_in_explorer(view);
                for _ in 0..12 {
                    got = factory(&stamp);
                    if got.is_some() {
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(50));
                }
                if got.is_some() {
                    break;
                }
                ASKED_PID.store(0, Ordering::SeqCst);
            }
            got.ok_or(windows::core::Error::from(REGDB_E_CLASSNOTREG))?
        }
    };
    let cm: IContextMenu = f.CreateInstance(None)?;
    let data = serde_json::to_vec(spec).map_err(|_| windows::core::Error::from(E_INVALIDARG))?;
    let stm = SHCreateMemStream(Some(&data)).ok_or(windows::core::Error::from(E_OUTOFMEMORY))?;
    cm.cast::<IPersistStream>()?.Load(&stm)?;
    Ok(cm)
}

/// Explorer's menu for `items` (none: the background) of its desktop or of `folder`. None:
/// Explorer has none for that. (In Explorer, on its desktop's thread.)
unsafe fn make_inner(folder: Option<&str>, items: &[String]) -> windows::core::Result<Option<IContextMenu>> {
    let fv = hide::desktop_folder_view()?;
    let view: IShellView = fv.cast()?;
    match folder {
        None => desktop_menu(&fv, &view, items),
        Some(f) => folder_menu(&fv, f, items),
    }
}

/// The desktop's menu: its background's, or that of `items` selected in Explorer's desktop view
/// (as when they are right-clicked there). None: not all are on Explorer's desktop.
unsafe fn desktop_menu(fv: &IFolderView2, view: &IShellView, items: &[String]) -> windows::core::Result<Option<IContextMenu>> {
    if items.is_empty() {
        return Ok(Some(view.GetItemObject(SVGIO_BACKGROUND)?));
    }
    match selected_in_view(fv, view, items) {
        Ok(Some(cm)) => return Ok(Some(cm)),
        Ok(None) => {}
        Err(e) => log::info!("explorer menu: selecting them in Explorer's desktop view failed ({e})"),
    }
    // Explorer's desktop view doesn't have them (after signing in with its icons hidden it listed
    // none, and every icon's menu failed with E_INVALIDARG, 2026-11-28): the menu of their
    // folder (the Desktop, or the Public Desktop), as a File Explorer window makes it.
    let dirs: Vec<&str> = items.iter().filter_map(|i| i.rsplit_once('\\').map(|(d, _)| d)).collect();
    match dirs.first() {
        Some(d) if dirs.len() == items.len() && dirs.iter().all(|x| x.eq_ignore_ascii_case(d)) => {
            log::info!("explorer menu: made from their folder {d}");
            folder_menu(fv, d, items)
        }
        _ => Ok(None),
    }
}

/// `items` selected in Explorer's desktop view and the view's menu for them (as when they are
/// right-clicked there). None: not all are in it.
unsafe fn selected_in_view(fv: &IFolderView2, view: &IShellView, items: &[String]) -> windows::core::Result<Option<IContextMenu>> {
    let desk = SHGetDesktopFolder()?;
    let mut found = 0;
    for i in 0..fv.ItemCount(SVGIO_ALLVIEW)? {
        let p = fv.Item(i)?;
        let mut sr = Default::default();
        let mut s = PWSTR::null();
        let name = match desk.GetDisplayNameOf(p, SHGDN_FORPARSING, &mut sr).and_then(|_| StrRetToStrW(&mut sr, Some(p), &mut s)) {
            Ok(()) => {
                let n = s.to_string().unwrap_or_default();
                CoTaskMemFree(Some(s.0 as _));
                n
            }
            Err(_) => String::new(),
        };
        CoTaskMemFree(Some(p as _));
        if items.iter().any(|f| f.eq_ignore_ascii_case(&name)) {
            let first = if found == 0 { SVSI_DESELECTOTHERS.0 | SVSI_FOCUSED.0 } else { 0 };
            fv.SelectItem(i, (SVSI_SELECT.0 | first) as u32)?;
            found += 1;
        }
    }
    if found != items.len() {
        log::info!("explorer menu: {found} of {} items are on Explorer's desktop", items.len());
        return Ok(None);
    }
    Ok(Some(view.GetItemObject(SVGIO_SELECTION)?))
}

/// A folder's menu (a folder box's), made by Explorer: the folder object comes from its desktop's,
/// so the menu and its shell extensions live in Explorer, as in a File Explorer window.
unsafe fn folder_menu(fv: &IFolderView2, folder: &str, items: &[String]) -> windows::core::Result<Option<IContextMenu>> {
    let desk: IShellFolder = fv.GetFolder()?;
    let parse = |path: &str| -> windows::core::Result<*mut Common::ITEMIDLIST> {
        let w: Vec<u16> = path.encode_utf16().chain(Some(0)).collect();
        let mut p = std::ptr::null_mut();
        desk.ParseDisplayName(HWND::default(), None, PCWSTR(w.as_ptr()), None, &mut p, std::ptr::null_mut())?;
        Ok(p)
    };
    let fp = parse(folder)?;
    let sub: windows::core::Result<IShellFolder> = desk.BindToObject(fp, None);
    CoTaskMemFree(Some(fp as _));
    let sub = sub?;
    if items.is_empty() {
        return Ok(Some(sub.CreateViewObject(hide::defview())?));
    }
    let mut full = vec![];
    let mut ok = true;
    for it in items {
        match parse(it) {
            Ok(p) => full.push(p),
            Err(_) => ok = false,
        }
    }
    // Each one's last part, relative to the folder (only items right in it: else Explorer has
    // no one menu for them).
    let base = folder.trim_end_matches('\\');
    ok &= items.iter().all(|it| it.rsplit_once('\\').map(|(d, _)| d.eq_ignore_ascii_case(base)).unwrap_or(false));
    let r = if ok {
        let kids: Vec<*const Common::ITEMIDLIST> = full.iter().map(|&p| ILFindLastID(p) as *const _).collect();
        sub.GetUIObjectOf::<IContextMenu>(hide::defview(), &kids, None).map(Some)
    } else {
        log::info!("explorer menu: items not all right in {folder}");
        Ok(None)
    };
    for p in full {
        CoTaskMemFree(Some(p as _));
    }
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bare_text() {
        assert_eq!(bare("&Undo Rename\tCtrl+Z"), "undo rename");
        assert_eq!(bare("Sort &by"), "sort by");
    }

    /// Windows' texts for View, Sort by, Refresh, Paste, Paste shortcut, Undo, Redo, and the rest.
    #[test]
    fn texts_found() {
        let t = texts();
        assert_eq!(t.own.len(), 7, "{:?}", t.own);
        assert!(t.own.iter().all(|s| !s.is_empty()), "{:?}", t.own);
        assert!(![&t.new, &t.delete, &t.rename, &t.properties].iter().any(|s| s.is_empty()));
    }

    #[test]
    fn clsids_per_build() {
        let a = clsid_for("0.2.0-1-2");
        assert_ne!(a, clsid_for("0.2.0-1-3"));
        assert!(guid_text(&a).starts_with(CLSID_PREFIX), "{}", guid_text(&a));
    }

    #[test]
    fn pick_round_trip() {
        let p = Pick::Ours("dbx.newbox".into());
        let data = serde_json::to_vec(&p).unwrap();
        let cd = COPYDATASTRUCT { dwData: PICK_DATA, cbData: data.len() as u32, lpData: data.as_ptr() as _ };
        assert_eq!(unsafe { pick_of(LPARAM(&cd as *const _ as isize)) }, Some(p));
    }

    /// Pictures: a swatch, a glyph, the app's icon (made here: in Explorer the same code runs).
    #[test]
    fn pictures() {
        let mut it = Item { color: "#FF8800".into(), ..Default::default() };
        unsafe {
            let check = |b: Option<HBITMAP>, what: &str| {
                let b = b.unwrap_or_else(|| panic!("no picture: {what}"));
                let mut bm = BITMAP::default();
                GetObjectW(b.into(), std::mem::size_of::<BITMAP>() as i32, Some(&mut bm as *mut _ as _));
                let px = std::slice::from_raw_parts(bm.bmBits as *const u32, (bm.bmWidth * bm.bmHeight) as usize);
                assert!(px.iter().any(|p| p >> 24 > 200), "{what}: something opaque");
                assert!(px.iter().any(|p| p >> 24 == 0), "{what}: something clear");
                let _ = DeleteObject(b.into());
            };
            check(picture(&it), "swatch");
            it.color.clear();
            it.glyph = "\u{E710}".into();
            check(picture(&it), "glyph");
            it.glyph.clear();
            it.icon = r"C:\Windows\explorer.exe,0".into();
            check(picture(&it), "icon");
            assert!(picture(&Item::default()).is_none());
        }
    }

    /// What a composite menu holds (texts, "-" separators, "[sub]" children), built headless.
    unsafe fn shown(menu: HMENU) -> Vec<String> {
        (0..count(menu))
            .map(|p| {
                if is_separator(menu, p) {
                    return "-".to_string();
                }
                let sub = GetSubMenu(menu, p as i32);
                let t = item_text(menu, p);
                if sub.is_invalid() {
                    t
                } else {
                    format!("{t} {:?}", shown(sub))
                }
            })
            .collect()
    }

    fn build(inner: Option<IContextMenu>, ours: Ours) -> Vec<String> {
        build_taken(inner, ours).0
    }

    /// What `build` shows, and Explorer's entries that do ours (their ids, ours).
    fn build_taken(inner: Option<IContextMenu>, ours: Ours) -> (Vec<String>, Vec<(u32, String)>) {
        unsafe {
            let c = windows::core::ComObject::new(Composite::new(false, Some(Box::new(|_| {}))));
            {
                let mut s = c.state();
                s.inner = inner.map(|i| AgileReference::new(&i).unwrap());
                s.spec.ours = ours;
            }
            let cm: IContextMenu = c.to_interface();
            let m = CreatePopupMenu().unwrap();
            let hr = cm.QueryContextMenu(m, 0, 1, 0x7fff, CMF_EXTENDEDVERBS | CMF_CANRENAME);
            assert!(hr.is_ok(), "{hr:?}");
            let t = shown(m);
            let _ = DestroyMenu(m);
            let taken = c.state().built.taken.clone();
            (t, taken)
        }
    }

    /// Deskboxes' icon, as the app gives its submenu (the installed app's).
    fn app_icon() -> String {
        format!(r"{}\Programs\Deskboxes\deskboxes.exe,0", std::env::var("LOCALAPPDATA").unwrap())
    }

    fn it(id: &str, text: &str) -> Item {
        Item { id: id.into(), text: text.into(), ..Default::default() }
    }

    fn view() -> (IFolderView2, IShellView) {
        crate::com_sta();
        let fv = (0..20).find_map(|_| hide::desktop_folder_view().map_err(|_| std::thread::sleep(std::time::Duration::from_millis(100))).ok()).unwrap();
        let v = fv.cast().unwrap();
        (fv, v)
    }

    /// Explorer's desktop background menu with ours in it: Explorer's View, Sort by, Refresh
    /// where they are, doing ours; the Deskboxes submenu before New. Needs Explorer's desktop (no
    /// menu is shown).
    #[test]
    #[ignore]
    fn desktop_background() {
        let (fv, view) = view();
        let inner = unsafe { desktop_menu(&fv, &view, &[]) }.unwrap();
        let large = Item { radio: true, checked: true, ..it("iconsize.large", "@ExplorerFrame.dll,-41729") };
        let ours = Ours {
            explorer: true,
            own: own_entries(vec![large, it("showdesktop", "")], vec![it("sort.name", "@propsys.dll,-38671")], Some("Undo Move"), None),
            before_new: vec![Item { children: vec![it("dbx.newbox", "New box")], ..it("dbx.menu", "Deskboxes") }],
            ..Default::default()
        };
        let (t, taken) = build_taken(inner, ours);
        println!("{t:#?} {taken:?}");
        let own = texts().own;
        assert_eq!(t.iter().filter(|s| s.starts_with(&own[0])).count(), 1, "Explorer's View: {t:?}");
        for id in ["iconsize.large", "showdesktop", "sort.name", "refresh"] {
            assert!(taken.iter().any(|(_, o)| o == id), "{id}: {taken:?}");
        }
        let dbx = t.iter().position(|s| s.starts_with("Deskboxes [")).expect("Deskboxes");
        assert!(t[dbx + 1].replace('&', "").starts_with("New"), "before New: {t:?}");
        assert!(!t.windows(2).any(|w| w[0] == "-" && w[1] == "-") && t.last().map(|s| s != "-").unwrap_or(true), "{t:?}");
    }

    /// A desktop icon's menu (selected in Explorer's view): ours before Properties.
    #[test]
    #[ignore]
    fn desktop_item() {
        let (fv, view) = view();
        let desk = PathBuf::from(std::env::var("USERPROFILE").unwrap()).join("Desktop");
        let one = std::fs::read_dir(&desk).unwrap().flatten().next().unwrap().path().display().to_string();
        let m = unsafe { desktop_menu(&fv, &view, &[one]) }.unwrap();
        let (t, taken) = build_taken(m, Ours { explorer: true, before_props: vec![it("dbx.boxfromsel", "Box from selection")], ..Default::default() });
        println!("{t:#?} {taken:?}");
        assert!(["rename", "delete"].iter().all(|v| taken.iter().any(|(_, o)| o == v)), "{taken:?}");
        let p = t.iter().position(|s| s == "Box from selection").expect("ours");
        assert_eq!(bare(&t[p + 1]), bare(&texts().properties), "{t:?}");
    }

    /// A folder's menu, made by Explorer (a folder box's): its background's and an item's.
    #[test]
    #[ignore]
    fn folder_from_explorer() {
        let (fv, _) = view();
        let dir = std::env::temp_dir().join("dbx-nilesoft-test");
        let _ = std::fs::create_dir_all(&dir);
        let file = dir.join("a.txt");
        std::fs::write(&file, "x").unwrap();
        let d = dir.display().to_string();
        let bg = unsafe { folder_menu(&fv, &d, &[]) }.unwrap();
        let t = build(bg, Ours { explorer: true, own: own_entries(vec![], vec![], None, None), top: vec![it("dbx.boxmenu", "Box settings")], ..Default::default() });
        println!("background {t:#?}");
        assert!(t.len() > 4 && t[0] == "Box settings", "{t:?}");
        let item = unsafe { folder_menu(&fv, &d, &[file.display().to_string()]) }.unwrap();
        let t = build(item, Ours { explorer: true, ..Default::default() });
        println!("item {t:#?}");
        assert!(t.len() > 4, "{t:?}");
        let other = unsafe { folder_menu(&fv, &d, &[r"C:\Windows\notepad.exe".to_string()]) }.unwrap();
        assert!(other.is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Our DLL (a Debug build: `cargo build -p deskboxes-menuext`) loaded in Explorer, our menu
    /// object made there, and its menu built there with pictures (no menu is shown). Explorer
    /// keeps that DLL loaded until it restarts.
    #[test]
    #[ignore]
    fn made_in_explorer_with_pictures() {
        let (_, view) = view();
        let dll = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(r"..\..\target\debug").join(DLL);
        assert!(register(&dll), "registered {}", dll.display());
        let ours = Ours {
            explorer: true,
            own: own_entries(vec![it("iconsize.large", "@ExplorerFrame.dll,-41729")], vec![], None, None),
            before_new: vec![Item { icon: app_icon(), children: vec![Item { glyph: "\u{E710}".into(), ..it("dbx.newbox", "New box") }], ..it("dbx.menu", "Deskboxes") }],
            ..Default::default()
        };
        let spec = Spec { ours, ..Default::default() };
        // Other processes that make the desktop's menu load our handler too (the menu host does,
        // first): theirs must not be the one found.
        unsafe {
            let fg: IShellFolder = SHGetDesktopFolder().unwrap();
            let cm: IContextMenu = fg.CreateViewObject(GetShellWindow()).unwrap();
            let m = CreatePopupMenu().unwrap();
            cm.QueryContextMenu(m, 0, 1, 0x7fff, CMF_NORMAL).ok().unwrap();
            let _ = DestroyMenu(m);
        }
        let cm = unsafe { made_in_explorer(&view, &spec) };
        unsafe {
            let mut pid = 0u32;
            GetWindowThreadProcessId(hide::defview(), Some(&mut pid));
            let stamp = STAMP.lock().unwrap().clone().unwrap();
            assert_eq!(owner_pid(&factory(&stamp).unwrap()), pid as u16, "the factory is Explorer's");
        }
        unregister();
        let cm = cm.expect("made in Explorer");
        unsafe {
            let m = CreatePopupMenu().unwrap();
            let hr = cm.QueryContextMenu(m, 0, 1, 0x7fff, CMF_EXTENDEDVERBS);
            assert!(hr.is_ok(), "{hr:?}");
            let t = shown(m);
            println!("{t:#?}");
            let p = t.iter().position(|s| s.starts_with("Deskboxes [")).expect("Deskboxes");
            let mut mi = MENUITEMINFOW { cbSize: std::mem::size_of::<MENUITEMINFOW>() as u32, fMask: MIIM_BITMAP, ..Default::default() };
            GetMenuItemInfoW(m, p as u32, true, &mut mi).unwrap();
            assert!(!mi.hbmpItem.is_invalid(), "a picture (made in Explorer)");
            assert!(t[p + 1].replace('&', "").starts_with("New"), "before New: {t:?}");
            let _ = DestroyMenu(m);
        }
    }

    /// Shows our menu, made in Explorer by the Debug DLL, on screen at (`DBX_X`, `DBX_Y`; else 200, 200), for a look at
    /// what Shell makes of it: `DBX_SHOW` = an item on the desktop, or empty for the background.
    /// Returns when the menu closes. (Registers the Debug DLL, then unregisters: Deskboxes
    /// registers its own again when it starts or the setting is turned on.)
    #[test]
    #[ignore]
    fn show_wrapped() {
        let (_, view) = view();
        let spec_items = || std::env::var("DBX_SHOW").ok().filter(|s| !s.is_empty()).into_iter().collect::<Vec<String>>();
        let items = spec_items();
        let dll = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(r"..\..\target\debug").join(DLL);
        assert!(register(&dll));
        let large = Item { radio: true, checked: true, ..it("iconsize.large", "@ExplorerFrame.dll,-41729") };
        let shows = Item { checked: true, ..it("showdesktop", "") };
        let ours = Ours {
            explorer: true,
            own: own_entries(vec![large, shows], vec![it("sort.name", "@propsys.dll,-38671")], None, None),
            before_new: vec![Item { icon: app_icon(), children: vec![Item { glyph: "\u{E710}".into(), ..it("dbx.newbox", "New box") }], ..it("dbx.menu", "Deskboxes") }],
            before_props: vec![Item { glyph: "\u{E710}".into(), ..it("dbx.boxfromsel", "Create box from selection") }],
            ..Default::default()
        };
        let spec = Spec { items, ours, ..Default::default() };
        let cm = unsafe { made_in_explorer(&view, &spec) };
        unregister();
        let mut cm = cm.unwrap();
        // DBX_PURE: Explorer's own menu as it is instead, to compare with.
        if std::env::var("DBX_PURE").is_ok_and(|v| !v.is_empty()) {
            let fv: IFolderView2 = view.cast().unwrap();
            cm = unsafe { desktop_menu(&fv, &view, &spec_items()) }.unwrap().unwrap();
        }
        unsafe {
            let site: IContextMenuSite = view.cast::<IServiceProvider>().unwrap().QueryService(&IFolderView::IID).unwrap();
            let mut pid = 0u32;
            GetWindowThreadProcessId(hide::defview(), Some(&mut pid));
            let _ = AllowSetForegroundWindow(pid);
            let at = |v: &str| std::env::var(v).ok().and_then(|s| s.parse().ok()).unwrap_or(200);
            site.DoContextMenuPopup(&cm, CMF_EXTENDEDVERBS | CMF_CANRENAME, POINT { x: at("DBX_X"), y: at("DBX_Y") }).unwrap();
        }
    }

    /// Which process has the factory (of `DBX_STAMP`'s build: a folder in %LOCALAPPDATA%\Deskboxes\explorer).
    #[test]
    #[ignore]
    fn factory_owner() {
        let (_, _view) = view();
        unsafe {
            let f = factory(&std::env::var("DBX_STAMP").unwrap());
            let mut pid = 0u32;
            GetWindowThreadProcessId(hide::defview(), Some(&mut pid));
            println!("factory: {:?}; Explorer's desktop: {pid}", f.map(|f| owner_pid(&f)));
        }
    }

    /// The low word of the process id an object from another process lives in (in its IPID).
    unsafe fn owner_pid(f: &IClassFactory) -> u16 {
        let stm = SHCreateMemStream(None).unwrap();
        Marshal::CoMarshalInterface(&stm, &IClassFactory::IID, f, MSHCTX_LOCAL.0 as u32, None, MSHLFLAGS_NORMAL.0 as u32).unwrap();
        stm.Seek(0, STREAM_SEEK_SET, None).unwrap();
        let mut b = [0u8; 64];
        stm.Read(b.as_mut_ptr() as _, 64, None).unwrap();
        u16::from_le_bytes([b[52], b[53]])
    }

    #[test]
    fn detect_does_not_panic() {
        let _ = installed();
    }
}
