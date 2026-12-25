//! What Explorer shows for the files of a folder, asked of the folder itself as Explorer asks: its
//! name, its icon's index in the system's image list, and its overlay (a shortcut's arrow, a cloud
//! file's state). The folder is opened once and finds a child by its bare name. Asked file by file
//! with whole paths (`SHCreateItemFromParsingName`, `SHGetFileInfo`), each question opened every
//! folder of the path again and the overlay cost an icon made and thrown away: 5,000 files took
//! 6.8 s on eight threads.

use crate::{pcw, wide};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use windows::core::Interface;
use windows::Win32::System::Com::{CoTaskMemFree, IBindCtx};
use windows::Win32::UI::Shell::Common::{ITEMIDLIST, STRRET};
use windows::Win32::UI::Shell::*;

/// An open folder (for the thread that opened it).
pub struct Folder {
    sf: IShellFolder,
    overlay: Option<IShellIconOverlay>,
}

/// A child's ID list, freed with it.
struct Child(*mut ITEMIDLIST);
impl Drop for Child {
    fn drop(&mut self) {
        unsafe { CoTaskMemFree(Some(self.0 as _)) };
    }
}

impl Folder {
    pub fn open(dir: &Path) -> Option<Folder> {
        unsafe {
            let p = wide(&dir.to_string_lossy());
            let si: IShellItem = SHCreateItemFromParsingName(pcw(&p), None).ok()?;
            let sf: IShellFolder = si.BindToHandler(None::<&IBindCtx>, &BHID_SFObject).ok()?;
            Some(Folder { overlay: sf.cast().ok(), sf })
        }
    }

    /// The display name, and the icon's index and overlay (1-based, 0: none), of the file `name` in
    /// it. None: the folder does not know it (the caller asks by its path). Without `index` that is
    /// -1: for it Windows reads the icon of each shortcut and program from its file.
    pub fn ask(&self, name: &str, index: bool) -> Option<(String, (i32, u32))> {
        unsafe {
            let n = wide(name);
            let mut pidl = std::ptr::null_mut();
            self.sf.ParseDisplayName(Default::default(), None::<&IBindCtx>, pcw(&n), None, &mut pidl, std::ptr::null_mut()).ok()?;
            let child = Child(pidl);
            if child.0.is_null() {
                return None;
            }
            let mut ret = STRRET::default();
            self.sf.GetDisplayNameOf(child.0, SHGDN_NORMAL, &mut ret).ok()?;
            let mut text = windows::core::PWSTR::null();
            StrRetToStrW(&mut ret, Some(child.0), &mut text).ok()?;
            let shown = text.to_string().ok();
            CoTaskMemFree(Some(text.0 as _));
            let icon = if index { SHMapPIDLToSystemImageListIndex(&self.sf, child.0, None) } else { -1 };
            if index && icon < 0 {
                return None;
            }
            let mut over = 0i32;
            let ov = self.overlay.as_ref().and_then(|o| o.GetOverlayIndex(child.0, &mut over).ok()).map_or(0, |_| over.clamp(0, 15) as u32);
            Some((shown?, (icon, ov)))
        }
    }
}

/// The folders asked so far, each opened once.
#[derive(Default)]
pub struct Folders(HashMap<PathBuf, Option<Folder>>);

impl Folders {
    /// As `Folder::ask`, for a file by its whole path. None too for what is in no folder (the
    /// Recycle Bin and the like).
    pub fn ask(&mut self, path: &str, index: bool) -> Option<(String, (i32, u32))> {
        let p = Path::new(path);
        let (dir, name) = (p.parent().filter(|d| !d.as_os_str().is_empty())?, p.file_name()?.to_str()?);
        if !self.0.contains_key(dir) {
            self.0.insert(dir.into(), Folder::open(dir));
        }
        self.0.get(dir)?.as_ref()?.ask(name, index)
    }

    /// The icon's index and overlay of a file (or anything else the shell shows).
    pub fn icon(&mut self, path: &str, index: bool) -> (i32, u32) {
        self.ask(path, index).map_or_else(|| crate::icons::sys_index(path), |a| a.1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{icons, items};

    /// A made-up folder: names as Explorer shows them, one icon a type, the shortcut's arrow, and
    /// what is no file at all.
    #[test]
    fn a_folder_knows_its_files() {
        crate::com_sta();
        let dir = std::env::temp_dir().join(format!("dbx-children-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("A folder")).unwrap();
        for n in ["one.txt", "two.txt", "zażółć 🦋.txt", "name with   spaces.txt", "link.url"] {
            std::fs::write(dir.join(n), "[InternetShortcut]\nURL=https://example.com\n").unwrap();
        }
        let at = |n: &str| dir.join(n).to_string_lossy().into_owned();
        let mut f = Folders::default();
        for n in ["one.txt", "two.txt", "zażółć 🦋.txt", "name with   spaces.txt", "link.url", "A folder"] {
            let (shown, icon) = f.ask(&at(n), true).expect(n);
            assert_eq!(f.ask(&at(n), false), Some((shown.clone(), (-1, icon.1))), "{n}");
            assert_eq!((Some(shown), icon), (items::display_name(&at(n)), icons::sys_index(&at(n))), "{n}");
        }
        assert_eq!(f.icon(&at("one.txt"), true), f.icon(&at("two.txt"), true));
        assert!(f.ask(&at("gone.txt"), true).is_none() && f.ask("::{645FF040-5081-101B-9F08-00AA002F954E}", true).is_none() && f.ask("", true).is_none());
        assert!(f.icon("::{645FF040-5081-101B-9F08-00AA002F954E}", true).0 >= 0);
        assert_eq!(f.0.len(), 1);
        drop(f);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The same answers as file by file, for the folders in DBX_FOLDERS (separated by "|").
    #[test]
    #[ignore = "reads real folders"]
    fn as_asked_one_by_one() {
        crate::com_sta();
        for dir in std::env::var("DBX_FOLDERS").unwrap_or_default().split('|').filter(|d| !d.is_empty()) {
            let dirs = [items::DirSpec { path: dir.into(), source: deskboxes_core::Source::Folder }];
            let (entries, _) = items::scan(&dirs, items::filters());
            let t = std::time::Instant::now();
            let f = Folder::open(Path::new(dir)).expect("the folder");
            let new: Vec<_> = entries.iter().map(|e| f.ask(&e.name, true)).collect();
            let fast = t.elapsed().as_secs_f64() * 1000.0;
            let t = std::time::Instant::now();
            let old: Vec<_> = entries.iter().map(|e| (items::display_name(&e.path), icons::sys_index(&e.path))).collect();
            let slow = t.elapsed().as_secs_f64() * 1000.0;
            let mut differ = 0;
            for ((e, n), o) in entries.iter().zip(&new).zip(&old) {
                let same = n.as_ref().is_some_and(|n| Some(&n.0) == o.0.as_ref() && n.1 == o.1);
                if !same {
                    differ += 1;
                    if differ <= 6 {
                        println!("   {}: {n:?} was {o:?}", e.name);
                    }
                }
            }
            println!("{dir}: {} entries, one by one {slow:.0} ms, by the folder {fast:.0} ms ({:.0} times), {differ} differ", entries.len(), slow / fast);
        }
    }
}
