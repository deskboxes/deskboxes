//! File operations, only through `IFileOperation` (Windows' own engine: undo, Recycle Bin, conflict
//! dialogs). `no_ui` is for tests on fixtures (FOF_NO_UI); the product passes false.

use crate::{pcw, wide};
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::*;
use windows::Win32::UI::Shell::*;

/// `undo`: the operation can be undone (Ctrl+Z); for a delete it also means "to the Recycle
/// Bin", so a permanent delete (Shift+Delete) passes false and gets Windows' own confirmation.
fn op(owner: isize, no_ui: bool, undo: bool) -> windows::core::Result<IFileOperation> {
    unsafe {
        let fo: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL)?;
        let mut flags = 0;
        if undo {
            flags |= FOF_ALLOWUNDO.0;
        }
        if no_ui {
            flags |= FOF_NO_UI.0;
        }
        fo.SetOperationFlags(FILEOPERATION_FLAGS(flags))?;
        if owner != 0 {
            fo.SetOwnerWindow(HWND(owner as _))?;
        }
        Ok(fo)
    }
}

fn item(parsing: &str) -> windows::core::Result<IShellItem> {
    let p = wide(parsing);
    unsafe { SHCreateItemFromParsingName(pcw(&p), None) }
}

/// The items at these paths, each with `add` given to an operation. One gone meanwhile is left out:
/// it stopped all the others.
fn each(parsing: &[String], mut add: impl FnMut(&IShellItem) -> windows::core::Result<()>) -> windows::core::Result<()> {
    let (mut added, mut gone) = (0, None);
    for p in parsing {
        match item(p) {
            Ok(i) => {
                add(&i)?;
                added += 1;
            }
            Err(e) => {
                log::warn!("{p}: left out ({e})");
                gone = Some(e);
            }
        }
    }
    gone.filter(|_| added == 0).map_or(Ok(()), Err)
}

/// The shell item array for a selection (drag source, data objects).
pub fn item_array(parsing: &[String]) -> windows::core::Result<IShellItemArray> {
    unsafe {
        let mut pidls = Vec::new();
        for p in parsing {
            let h = wide(p);
            let mut pidl = std::ptr::null_mut();
            if let Err(e) = SHParseDisplayName(pcw(&h), None, &mut pidl, 0, None) {
                for p in pidls {
                    CoTaskMemFree(Some(p as _));
                }
                return Err(e);
            }
            pidls.push(pidl as *const Common::ITEMIDLIST);
        }
        let r = SHCreateShellItemArrayFromIDLists(&pidls);
        for p in pidls {
            CoTaskMemFree(Some(p as _));
        }
        r
    }
}

pub fn data_object(parsing: &[String]) -> windows::core::Result<IDataObject> {
    unsafe { item_array(parsing)?.BindToHandler(None, &BHID_DataObject) }
}


// ---------------------------------------------------------------- what was done (for undo)

/// One item an operation handled: where it was and where it is now (the new name, the moved or
/// copied file, the file in the Recycle Bin; "" when deleted for good or not known).
#[derive(Clone, Debug, PartialEq)]
pub struct Done {
    pub from: String,
    pub to: String,
}

fn path_of(i: &IShellItem) -> String {
    unsafe {
        i.GetDisplayName(SIGDN_FILESYSPATH)
            .map(|p| {
                let s = p.to_string().unwrap_or_default();
                CoTaskMemFree(Some(p.0 as _));
                s
            })
            .unwrap_or_default()
    }
}

/// Listens to Windows' copy engine: every item that went through, and where it ended up.
#[windows::core::implement(IFileOperationProgressSink)]
struct Sink {
    done: std::rc::Rc<std::cell::RefCell<Vec<Done>>>,
}

impl Sink {
    fn note(&self, item: windows::core::Ref<IShellItem>, hr: windows::core::HRESULT, new: windows::core::Ref<IShellItem>) {
        if hr.is_err() {
            return;
        }
        let from = item.as_ref().map(path_of).unwrap_or_default();
        let to = new.as_ref().map(path_of).unwrap_or_default();
        if !from.is_empty() {
            self.done.borrow_mut().push(Done { from, to });
        }
    }
}

#[allow(non_snake_case)]
impl IFileOperationProgressSink_Impl for Sink_Impl {
    fn StartOperations(&self) -> windows::core::Result<()> {
        Ok(())
    }
    fn FinishOperations(&self, _: windows::core::HRESULT) -> windows::core::Result<()> {
        Ok(())
    }
    fn PreRenameItem(&self, _: u32, _: windows::core::Ref<IShellItem>, _: &windows::core::PCWSTR) -> windows::core::Result<()> {
        Ok(())
    }
    fn PostRenameItem(&self, _: u32, i: windows::core::Ref<IShellItem>, _: &windows::core::PCWSTR, hr: windows::core::HRESULT, n: windows::core::Ref<IShellItem>) -> windows::core::Result<()> {
        self.note(i, hr, n);
        Ok(())
    }
    fn PreMoveItem(&self, _: u32, _: windows::core::Ref<IShellItem>, _: windows::core::Ref<IShellItem>, _: &windows::core::PCWSTR) -> windows::core::Result<()> {
        Ok(())
    }
    fn PostMoveItem(&self, _: u32, i: windows::core::Ref<IShellItem>, _: windows::core::Ref<IShellItem>, _: &windows::core::PCWSTR, hr: windows::core::HRESULT, n: windows::core::Ref<IShellItem>) -> windows::core::Result<()> {
        self.note(i, hr, n);
        Ok(())
    }
    fn PreCopyItem(&self, _: u32, _: windows::core::Ref<IShellItem>, _: windows::core::Ref<IShellItem>, _: &windows::core::PCWSTR) -> windows::core::Result<()> {
        Ok(())
    }
    fn PostCopyItem(&self, _: u32, i: windows::core::Ref<IShellItem>, _: windows::core::Ref<IShellItem>, _: &windows::core::PCWSTR, hr: windows::core::HRESULT, n: windows::core::Ref<IShellItem>) -> windows::core::Result<()> {
        self.note(i, hr, n);
        Ok(())
    }
    fn PreDeleteItem(&self, _: u32, _: windows::core::Ref<IShellItem>) -> windows::core::Result<()> {
        Ok(())
    }
    fn PostDeleteItem(&self, _: u32, i: windows::core::Ref<IShellItem>, hr: windows::core::HRESULT, n: windows::core::Ref<IShellItem>) -> windows::core::Result<()> {
        self.note(i, hr, n);
        Ok(())
    }
    fn PreNewItem(&self, _: u32, _: windows::core::Ref<IShellItem>, _: &windows::core::PCWSTR) -> windows::core::Result<()> {
        Ok(())
    }
    fn PostNewItem(&self, _: u32, _: windows::core::Ref<IShellItem>, _: &windows::core::PCWSTR, _: &windows::core::PCWSTR, _: u32, _: windows::core::HRESULT, _: windows::core::Ref<IShellItem>) -> windows::core::Result<()> {
        Ok(())
    }
    fn UpdateProgress(&self, _: u32, _: u32) -> windows::core::Result<()> {
        Ok(())
    }
    fn ResetTimer(&self) -> windows::core::Result<()> {
        Ok(())
    }
    fn PauseTimer(&self) -> windows::core::Result<()> {
        Ok(())
    }
    fn ResumeTimer(&self) -> windows::core::Result<()> {
        Ok(())
    }
}

/// Run `fill` (adding operations to `fo`) and perform them, listening: what went through.
fn run_logged(fo: &IFileOperation, fill: impl FnOnce(&IFileOperation) -> windows::core::Result<()>) -> windows::core::Result<Vec<Done>> {
    unsafe {
        let done = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let sink: IFileOperationProgressSink = Sink { done: done.clone() }.into();
        let cookie = fo.Advise(&sink)?;
        let r = fill(fo).and_then(|_| fo.PerformOperations());
        let _ = fo.Unadvise(cookie);
        let v = done.borrow().clone();
        match r {
            Ok(()) => Ok(v),
            // Stopped part way (cancelled, a file in use): what did go through still counts, so
            // it can be undone.
            Err(e) if !v.is_empty() => {
                log::warn!("file operation stopped after {} item(s): {e}", v.len());
                Ok(v)
            }
            Err(e) => Err(e),
        }
    }
}

/// The other file or folder that has the name `new_name` already, where `parsing` is. (Its own
/// name in other capitals, or ending in dots Windows leaves out, is not another's.)
pub fn name_taken(parsing: &str, new_name: &str) -> Option<String> {
    use windows::Win32::Storage::FileSystem::{FindClose, FindFirstFileW, WIN32_FIND_DATAW};
    let (dir, own) = parsing.rsplit_once('\\')?;
    let mut fd = WIN32_FIND_DATAW::default();
    unsafe {
        let h = FindFirstFileW(pcw(&wide(&format!("{dir}\\{new_name}"))), &mut fd).ok()?;
        let _ = FindClose(h);
    }
    let there = String::from_utf16_lossy(&fd.cFileName[..fd.cFileName.iter().position(|&c| c == 0).unwrap_or(fd.cFileName.len())]);
    (there.to_lowercase() != own.to_lowercase()).then_some(there)
}

/// `new_name` with the first free number, as Explorer offers it: "name (2).txt".
pub fn free_name(parsing: &str, new_name: &str) -> String {
    let (stem, ext) = match new_name.rfind('.') {
        Some(i) if i > 0 && !std::path::Path::new(parsing).is_dir() => new_name.split_at(i),
        _ => (new_name, ""),
    };
    (2..).map(|n| format!("{stem} ({n}){ext}")).find(|n| name_taken(parsing, n).is_none()).unwrap_or_default()
}

/// `rename`, telling what was renamed to what. Not onto a name another file has: Windows says only
/// "The parameter is incorrect" then, or (`no_ui`) writes over that file.
pub fn rename_logged(parsing: &str, new_name: &str, owner: isize, no_ui: bool) -> windows::core::Result<Vec<Done>> {
    if name_taken(parsing, new_name).is_some() {
        return Err(windows::Win32::Foundation::ERROR_ALREADY_EXISTS.into());
    }
    let fo = op(owner, no_ui, true)?;
    let n = wide(new_name);
    run_logged(&fo, |fo| unsafe { fo.RenameItem(&item(parsing)?, pcw(&n), None) })
}

#[cfg(test)]
mod name_tests {
    use super::*;

    #[test]
    fn one_file_gone_does_not_stop_the_others() {
        crate::com_sta();
        let d = std::env::temp_dir().join(format!("dbx-gone-{}", std::process::id()));
        std::fs::create_dir_all(d.join("to")).unwrap();
        let p = |n: &str| d.join(n).display().to_string();
        for n in ["a.txt", "b.txt"] {
            std::fs::write(d.join(n), n).unwrap();
        }
        let v = transfer_logged(&[p("a.txt"), p("gone.txt"), p("b.txt")], &p("to"), false, 0, true).unwrap();
        assert_eq!(v.len(), 2);
        assert!(d.join("to/a.txt").is_file() && d.join("to/b.txt").is_file());
        assert!(delete_logged(&[p("gone.txt")], true, 0, true).is_err());
        assert!(is_in(&p("a.txt"), &p("")) && is_in(r"C:\a.txt", "c:") && !is_in(&p("to/a.txt"), &p("")));
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn a_taken_name_is_never_written_over() {
        crate::com_sta();
        let d = std::env::temp_dir().join(format!("dbx-name-{}", std::process::id()));
        std::fs::create_dir_all(d.join("Dir.old")).unwrap();
        for n in ["a.txt", "ą", "B.txt", "b (2).txt"] {
            std::fs::write(d.join(n), n).unwrap();
        }
        let a = d.join("a.txt").display().to_string();
        assert_eq!(name_taken(&a, "ą").as_deref(), Some("ą"));
        assert_eq!(name_taken(&a, "b.txt").as_deref(), Some("B.txt"));
        assert_eq!(name_taken(&a, "dir.old").as_deref(), Some("Dir.old"));
        for own in ["A.TXT", "a.txt.", "new.txt"] {
            assert_eq!(name_taken(&a, own), None, "{own}");
        }
        assert_eq!(free_name(&a, "b.txt"), "b (3).txt");
        assert_eq!(free_name(&a, "ą"), "ą (2)");
        // (A folder's dot is no extension.)
        assert_eq!(free_name(&d.join("Dir.old").display().to_string(), "B.txt"), "B.txt (2)");
        assert!(rename_logged(&a, "b.txt", 0, true).is_err());
        assert_eq!(std::fs::read(d.join("B.txt")).unwrap(), b"B.txt");
        assert!(rename_logged(&a, "A.txt", 0, true).is_ok());
        assert!(rename_logged(&a, "b (3).txt", 0, true).is_ok_and(|v| v.len() == 1));
        assert!(d.join("b (3).txt").is_file() && !d.join("a.txt").exists());
        std::fs::remove_dir_all(d).unwrap();
    }
}

/// `delete`, telling where each item went (its file in the Recycle Bin; "" when deleted for good).
pub fn delete_logged(parsing: &[String], recycle: bool, owner: isize, no_ui: bool) -> windows::core::Result<Vec<Done>> {
    let fo = op(owner, no_ui, recycle)?;
    unsafe {
        if recycle {
            fo.SetOperationFlags(FILEOPERATION_FLAGS(FOF_ALLOWUNDO.0 | FOFX_RECYCLEONDELETE.0 | if no_ui { FOF_NO_UI.0 } else { 0 }))?;
        }
    }
    run_logged(&fo, |fo| each(parsing, |i| unsafe { fo.DeleteItem(i, None) }))
}

/// `transfer`, telling where each item ended up (Windows may have named it "name (2)").
pub fn transfer_logged(parsing: &[String], dest_folder: &str, copy: bool, owner: isize, no_ui: bool) -> windows::core::Result<Vec<Done>> {
    let fo = op(owner, no_ui, true)?;
    let dest = item(dest_folder)?;
    run_logged(&fo, |fo| each(parsing, |i| unsafe { if copy { fo.CopyItem(i, &dest, None, None) } else { fo.MoveItem(i, &dest, None, None) } }))
}

/// Shortcuts to these items in `dir`, named as Explorer names them ("a.txt - Shortcut.lnk",
/// localized, unique: SHGetNewLinkInfo with the "- Shortcut" form); for a shortcut, a copy of it, as there. Works for
/// virtual items too (the target is its ID list). Returns the shortcuts made.
pub fn make_links(parsing: &[String], dir: &str) -> Vec<String> {
    use windows::core::{Interface, PCWSTR};
    let d = wide(dir);
    let mut out = vec![];
    for p in parsing {
        let made = unsafe {
            let mut pidl = std::ptr::null_mut();
            match SHParseDisplayName(pcw(&wide(p)), None, &mut pidl, 0, None) {
                Err(e) => Err(e),
                Ok(()) => {
                    let r = (|| -> windows::core::Result<String> {
                        let mut name = [0u16; 260];
                        let mut must_copy = windows::core::BOOL(0);
                        if !SHGetNewLinkInfoW(PCWSTR(pidl as *const u16), pcw(&d), &mut name, &mut must_copy, (SHGNLI_PIDL | SHGNLI_PREFIXNAME) as u32).as_bool() {
                            return Err(windows::core::Error::from_thread());
                        }
                        let n = String::from_utf16_lossy(&name[..name.iter().position(|&c| c == 0).unwrap_or(name.len())]);
                        if must_copy.as_bool() {
                            std::fs::copy(p, &n).map_err(|e| windows::core::Error::new(windows::core::HRESULT(0x80004005u32 as i32), e.to_string()))?;
                        } else {
                            let sl: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
                            sl.SetIDList(pidl)?;
                            let pf: IPersistFile = sl.cast()?;
                            pf.Save(pcw(&wide(&n)), true)?;
                        }
                        Ok(n)
                    })();
                    CoTaskMemFree(Some(pidl as _));
                    r
                }
            }
        };
        match made {
            Ok(n) => out.push(n),
            Err(e) => log::warn!("shortcut to {p} in {dir}: {e}"),
        }
    }
    out
}

/// Is the item at `path` in `folder` itself?
pub fn is_in(path: &str, folder: &str) -> bool {
    let norm = |s: &str| {
        let t = s.trim_end_matches(['\\', '/']);
        if t.len() == 2 && t.ends_with(':') { format!("{t}\\") } else { t.to_string() }.to_lowercase()
    };
    std::path::Path::new(path).parent().is_some_and(|f| norm(&f.to_string_lossy()) == norm(folder))
}

/// Copy into `dest_folder` as a right-drag's "Copy here" does: an item copied into its own
/// folder gets a new name ("a - Copy.txt", as Explorer names it) instead of the conflict dialog.
pub fn copy_here_logged(parsing: &[String], dest_folder: &str, owner: isize, no_ui: bool) -> windows::core::Result<Vec<Done>> {
    let fo = op(owner, no_ui, true)?;
    if parsing.iter().any(|p| is_in(p, dest_folder)) {
        let flags = FOF_ALLOWUNDO.0 | FOF_RENAMEONCOLLISION.0 | if no_ui { FOF_NO_UI.0 } else { 0 };
        unsafe { fo.SetOperationFlags(FILEOPERATION_FLAGS(flags))? };
    }
    let dest = item(dest_folder)?;
    run_logged(&fo, |fo| each(parsing, |i| unsafe { fo.CopyItem(i, &dest, None, None) }))
}

/// Move each `from` to the full path `to` (its folder and name): an undone move goes back.
pub fn move_back(pairs: &[(String, String)], owner: isize, no_ui: bool) -> windows::core::Result<Vec<Done>> {
    let fo = op(owner, no_ui, true)?;
    run_logged(&fo, |fo| {
        for (from, to) in pairs {
            let p = std::path::Path::new(to);
            let (Some(dir), Some(name)) = (p.parent(), p.file_name()) else { continue };
            let n = wide(&name.to_string_lossy());
            unsafe { fo.MoveItem(&item(from)?, &item(&dir.to_string_lossy())?, pcw(&n), None)? };
        }
        Ok(())
    })
}

/// Take items back out of the Recycle Bin to where they were, as its Restore does: the file goes
/// back and the bin's record of it goes. Only the very file that was deleted comes back: its
/// recorded bin file (gone from the bin: not restored), or when that was not known, the file the
/// bin has from that path with the same identity (`id`; with none known, the newest from there).
/// Returns what came back, with its identity now at its old place (`from`).
pub fn restore(items: &[deskboxes_core::layout::FileMove]) -> Vec<deskboxes_core::layout::FileMove> {
    let mut out = vec![];
    // The bin's records, read once per drive for all the items whose bin file is not known (not
    // once per item).
    let mut bins: BinIndex = std::collections::HashMap::new();
    for m in items {
        let orig = &m.from;
        let bin = if !m.to.is_empty() {
            let r = std::path::PathBuf::from(&m.to);
            if !r.exists() {
                log::warn!("restore: {} is no longer in the Recycle Bin", m.to);
                continue;
            }
            if m.id.is_some() && crate::items::file_id(&m.to) != m.id {
                log::warn!("restore: {} is another file now; left in the Recycle Bin", m.to);
                continue;
            }
            Some(r)
        } else {
            find_in_bin(&mut bins, orig, m.id)
        };
        let Some(r) = bin else {
            log::warn!("restore: {orig} is not in the Recycle Bin");
            continue;
        };
        // Canonicalize the parent only: the file itself may be a symlink.
        let api_path = |p: &std::path::Path| {
            let long = p.parent().zip(p.file_name()).and_then(|(d, name)| {
                std::fs::canonicalize(d).ok().map(|d| d.join(name))
            });
            windows::core::HSTRING::from(long.as_deref().unwrap_or(p).as_os_str())
        };
        let from = api_path(&r);
        let to = api_path(std::path::Path::new(orig));
        match unsafe { windows::Win32::Storage::FileSystem::MoveFileW(&from, &to) } {
            Ok(()) => {
                // Its record ($I…) next to it ($R…).
                if let (Some(dir), Some(name)) = (r.parent(), r.file_name().map(|n| n.to_string_lossy().into_owned())) {
                    if let Some(rest) = name.strip_prefix("$R") {
                        let _ = std::fs::remove_file(dir.join(format!("$I{rest}")));
                    }
                }
                notify(orig, &r);
                out.push(deskboxes_core::layout::FileMove::new(orig.clone(), String::new(), crate::items::file_id(orig)));
            }
            Err(e) => log::warn!("restore {orig}: {e}"),
        }
    }
    out
}

/// Tell Explorer (its windows, the Recycle Bin) that `gone` became `back`.
fn notify(back: &str, gone: &std::path::Path) {
    let a = wide(&gone.to_string_lossy());
    let b = wide(back);
    let dir = std::path::Path::new(back).is_dir();
    unsafe {
        SHChangeNotify(if dir { SHCNE_RMDIR } else { SHCNE_DELETE }, SHCNF_PATHW, Some(a.as_ptr() as _), None);
        SHChangeNotify(if dir { SHCNE_MKDIR } else { SHCNE_CREATE }, SHCNF_PATHW, Some(b.as_ptr() as _), None);
    }
}

/// Each drive's Recycle Bin records (by drive, then by original path in ASCII lower case): the
/// deletion time and the bin file of each.
type BinIndex = std::collections::HashMap<String, std::collections::HashMap<String, Vec<(u64, std::path::PathBuf)>>>;

/// The file in this user's Recycle Bin on `orig`'s drive deleted from `orig` that is file `id`
/// (unknown: the newest deleted from there, still there).
fn find_in_bin(bins: &mut BinIndex, orig: &str, id: Option<deskboxes_core::layout::FileId>) -> Option<std::path::PathBuf> {
    let drive: String = orig.chars().take(3).collect::<String>().to_ascii_lowercase();
    let recs = bins.entry(drive.clone()).or_insert_with(|| read_bin(&drive));
    recs.get(&orig.to_lowercase())?
        .iter()
        .filter(|(_, r)| r.exists() && id.map(|i| crate::items::file_id(&r.to_string_lossy()) == Some(i)).unwrap_or(true))
        .max_by_key(|(when, _)| *when)
        .map(|(_, r)| r.clone())
}

/// A Recycle Bin record: the original path, lowercase, and when it was deleted.
fn bin_record(b: &[u8]) -> Option<(String, u64)> {
    if b.len() < 28 {
        return None;
    }
    let ver = u64::from_le_bytes(b[0..8].try_into().unwrap_or_default());
    let when = u64::from_le_bytes(b[16..24].try_into().unwrap_or_default());
    let path: Vec<u16> = b[if ver >= 2 { 28 } else { 24 }..].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
    let end = path.iter().position(|c| *c == 0).unwrap_or(path.len());
    Some((String::from_utf16_lossy(&path[..end]).to_lowercase(), when))
}

/// A drive's Recycle Bin records ($I files: version, size, deletion time, then the original
/// path), each read once.
fn read_bin(drive: &str) -> std::collections::HashMap<String, Vec<(u64, std::path::PathBuf)>> {
    let mut out: std::collections::HashMap<String, Vec<(u64, std::path::PathBuf)>> = std::collections::HashMap::new();
    let root = std::path::Path::new(drive).join("$Recycle.Bin");
    let Ok(sids) = std::fs::read_dir(&root) else { return out };
    for sid in sids.flatten() {
        let Ok(files) = std::fs::read_dir(sid.path()) else { continue };
        for f in files.flatten() {
            let name = f.file_name().to_string_lossy().into_owned();
            let Some(rest) = name.strip_prefix("$I") else { continue };
            let Some((p, when)) = std::fs::read(f.path()).ok().and_then(|b| bin_record(&b)) else { continue };
            out.entry(p).or_default().push((when, sid.path().join(format!("$R{rest}"))));
        }
    }
    out
}

#[cfg(test)]
mod fuzz {
    use super::*;

    #[test]
    fn fuzz_recycle_bin_record() {
        let path: Vec<u8> = "C:\\Users\\x\\Desktop\\Ż.txt\0".encode_utf16().flat_map(|c| c.to_le_bytes()).collect();
        let v2: Vec<u8> = [&2u64.to_le_bytes()[..], &5u64.to_le_bytes(), &9u64.to_le_bytes(), &24u32.to_le_bytes(), &path].concat();
        assert_eq!(bin_record(&v2), Some((r"c:\users\x\desktop\ż.txt".into(), 9)));
        deskboxes_fuzz::Fuzz::bytes("recycle_bin_record").seed(v2).run(|b| {
            assert!(bin_record(b).is_none_or(|(p, _)| !p.contains('\0')));
        });
    }
}
