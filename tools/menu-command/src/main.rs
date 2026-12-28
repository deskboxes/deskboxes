//! `menu-command <icon> <file>`: a menu command with a submenu, served by a program of its own
//! until it is ended. It does what "Custom Context Menu" (ikas-mc/ContextMenuForWindows11) does,
//! which every host has to get right:
//!
//! - the state is `E_PENDING` until the host allows the slow question, and that question reads the
//!   submenu;
//! - on the background there is no selection for the state: the command finds the folder through
//!   the site the host gave it, and hides if there is a selection as well (PowerRename does);
//! - an entry that is run gets the folder both ways, as from Explorer: as the selection (releases
//!   up to 5.9 know no other way) and through the site given to that very object (later ones);
//! - the icon is a string of its own choice (`<icon>`).
//!
//! What an entry was asked to do is added to `<file>`, one line each:
//! `title<TAB>first of the selection<TAB>folder of the site`.

use std::cell::RefCell;
use std::io::Write;
use windows::core::{implement, IUnknown, Interface, Result, BOOL, GUID, HRESULT, HSTRING, PWSTR};
use windows::Win32::Foundation::{CLASS_E_NOAGGREGATION, E_NOTIMPL, S_FALSE, S_OK};
use windows::Win32::System::Com::*;
use windows::Win32::System::Ole::{IObjectWithSite, IObjectWithSite_Impl};
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::{DispatchMessageW, GetMessageW, TranslateMessage, MSG};

const E_PENDING: HRESULT = HRESULT(0x8000_000A_u32 as i32);
#[allow(non_upper_case_globals)]
const SID_SFolderView: GUID = GUID::from_u128(0xcde725b0_ccc9_4519_917e_325d72fab4ce);
const ID: GUID = GUID::from_u128(0x5b0d0c9e_0d0b_4c1e_9f57_dbe5b0c50001);

fn arg(n: usize) -> String {
    std::env::args().nth(n).unwrap_or_default()
}

fn text(s: &str) -> Result<PWSTR> {
    unsafe { SHStrDupW(&HSTRING::from(s)) }
}

/// The folder of the view the host shows, from the site.
fn folder(site: &RefCell<Option<IUnknown>>) -> Option<String> {
    let site = site.borrow().clone()?;
    unsafe {
        let view: IFolderView = site.cast::<IServiceProvider>().ok()?.QueryService(&SID_SFolderView).ok()?;
        let item: IShellItem = view.GetFolder().ok()?;
        let name = item.GetDisplayName(SIGDN_DESKTOPABSOLUTEPARSING).ok()?;
        let s = name.to_string().ok();
        CoTaskMemFree(Some(name.0 as *const _));
        s
    }
}

fn first(items: Option<&IShellItemArray>) -> Option<String> {
    unsafe {
        let name = items?.GetItemAt(0).ok()?.GetDisplayName(SIGDN_DESKTOPABSOLUTEPARSING).ok()?;
        let s = name.to_string().ok();
        CoTaskMemFree(Some(name.0 as *const _));
        s
    }
}

#[implement(IExplorerCommand, IObjectWithSite)]
struct Command {
    title: &'static str,
    children: &'static [&'static str],
    /// The submenu was read (by the slow question).
    read: RefCell<bool>,
    site: RefCell<Option<IUnknown>>,
}

impl Command {
    fn new(title: &'static str, children: &'static [&'static str]) -> Command {
        Command { title, children, read: RefCell::new(false), site: RefCell::new(None) }
    }
}

impl IExplorerCommand_Impl for Command_Impl {
    fn GetTitle(&self, _: windows::core::Ref<IShellItemArray>) -> Result<PWSTR> {
        text(self.title)
    }
    fn GetIcon(&self, _: windows::core::Ref<IShellItemArray>) -> Result<PWSTR> {
        text(&arg(1))
    }
    fn GetToolTip(&self, _: windows::core::Ref<IShellItemArray>) -> Result<PWSTR> {
        Err(E_NOTIMPL.into())
    }
    fn GetCanonicalName(&self) -> Result<GUID> {
        Ok(if self.children.is_empty() { GUID::zeroed() } else { ID })
    }
    fn GetState(&self, items: windows::core::Ref<IShellItemArray>, slow: BOOL) -> Result<u32> {
        if self.children.is_empty() {
            return Ok(ECS_ENABLED.0 as u32);
        }
        *self.read.borrow_mut() = false;
        if !slow.as_bool() {
            return Err(E_PENDING.into());
        }
        let (selected, shown) = (first(items.as_ref()), folder(&self.site));
        let found = shown.is_some() && selected != shown;
        *self.read.borrow_mut() = found;
        Ok(if found { ECS_ENABLED.0 } else { ECS_HIDDEN.0 } as u32)
    }
    fn Invoke(&self, items: windows::core::Ref<IShellItemArray>, _: windows::core::Ref<IBindCtx>) -> Result<()> {
        // (The app this stands for does nothing without a folder, and reports no error.)
        let (selected, shown) = (first(items.as_ref()).unwrap_or_default(), folder(&self.site).unwrap_or_default());
        let mut f = std::fs::OpenOptions::new().create(true).append(true).open(arg(2)).expect("the file");
        writeln!(f, "{}\t{selected}\t{shown}", self.title).expect("a line");
        Ok(())
    }
    fn GetFlags(&self) -> Result<u32> {
        Ok(if *self.read.borrow() { ECF_HASSUBCOMMANDS.0 } else { ECF_DEFAULT.0 } as u32)
    }
    fn EnumSubCommands(&self) -> Result<IEnumExplorerCommand> {
        let list = self.children.iter().map(|t| Command::new(t, &[]).into()).collect();
        Ok(Commands { list, at: RefCell::new(0) }.into())
    }
}

impl IObjectWithSite_Impl for Command_Impl {
    fn SetSite(&self, site: windows::core::Ref<IUnknown>) -> Result<()> {
        *self.site.borrow_mut() = site.cloned();
        Ok(())
    }
    fn GetSite(&self, riid: *const GUID, out: *mut *mut core::ffi::c_void) -> Result<()> {
        match &*self.site.borrow() {
            Some(s) => unsafe { s.query(riid, out).ok() },
            None => Err(windows::Win32::Foundation::E_FAIL.into()),
        }
    }
}

#[implement(IEnumExplorerCommand)]
struct Commands {
    list: Vec<IExplorerCommand>,
    at: RefCell<usize>,
}

impl IEnumExplorerCommand_Impl for Commands_Impl {
    fn Next(&self, n: u32, out: *mut Option<IExplorerCommand>, got: *mut u32) -> HRESULT {
        let mut at = self.at.borrow_mut();
        let mut k = 0;
        while k < n && *at < self.list.len() {
            unsafe { out.add(k as usize).write(Some(self.list[*at].clone())) };
            *at += 1;
            k += 1;
        }
        if !got.is_null() {
            unsafe { *got = k };
        }
        if k == n { S_OK } else { S_FALSE }
    }
    fn Skip(&self, n: u32) -> Result<()> {
        *self.at.borrow_mut() += n as usize;
        Ok(())
    }
    fn Reset(&self) -> Result<()> {
        *self.at.borrow_mut() = 0;
        Ok(())
    }
    fn Clone(&self) -> Result<IEnumExplorerCommand> {
        Ok(Commands { list: self.list.clone(), at: RefCell::new(*self.at.borrow()) }.into())
    }
}

#[implement(IClassFactory)]
struct Factory;

impl IClassFactory_Impl for Factory_Impl {
    fn CreateInstance(&self, outer: windows::core::Ref<IUnknown>, riid: *const GUID, out: *mut *mut core::ffi::c_void) -> Result<()> {
        if outer.is_some() {
            return Err(CLASS_E_NOAGGREGATION.into());
        }
        let c: IExplorerCommand = Command::new("Test items", &["First", "Second"]).into();
        unsafe { c.query(riid, out).ok() }
    }
    fn LockServer(&self, _: BOOL) -> Result<()> {
        Ok(())
    }
}

fn main() -> Result<()> {
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        let f: IClassFactory = Factory.into();
        let _kept = CoRegisterClassObject(&ID, &f, CLSCTX_LOCAL_SERVER, REGCLS_MULTIPLEUSE)?;
        println!("{{{ID:?}}}");
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&m);
            DispatchMessageW(&m);
        }
    }
    Ok(())
}
