//! Narrator and other screen readers: a UI Automation tree for the desktop's window. The boxes
//! are groups named by their titles, the icons in them and on the desktop are list items named
//! as their files, and the keyboard focus is the icon with the focus rectangle.
//!
//! UI Automation asks from threads of its own: the UI thread keeps a copy of what is shown
//! (`update`, only while a screen reader is listening) and the providers read that copy, never
//! the App.

#![allow(non_upper_case_globals)]

use crate::app::App;
use deskboxes_core::geom::Rect;
use std::collections::HashMap;
use std::sync::Mutex;
use windows::core::{implement, BSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::System::Com::SAFEARRAY;
use windows::Win32::System::Ole::{SafeArrayCreateVector, SafeArrayDestroy, SafeArrayPutElement};
use windows::Win32::System::Variant::{VARIANT, VT_I4};
use windows::Win32::UI::Accessibility::*;

#[derive(Clone, Debug, PartialEq)]
struct Node {
    /// "b<id>" for a box, the item key for an icon.
    key: String,
    /// The box an icon is in.
    parent: Option<String>,
    name: String,
    group: bool,
    /// On the screen, in pixels: left, top, width, height.
    rect: [f64; 4],
}

#[derive(Default, Clone)]
struct Tree {
    name: String,
    nodes: Vec<Node>,
    focus: Option<String>,
    /// Each node by its key.
    index: HashMap<String, usize>,
    /// The children of each parent (None: the window's: boxes, then desktop icons), in order.
    kids: HashMap<Option<String>, Vec<usize>>,
    /// Each node's place among its parent's children.
    pos: Vec<usize>,
}

impl Tree {
    fn new(name: String, nodes: Vec<Node>) -> Tree {
        let mut index = HashMap::with_capacity(nodes.len());
        let mut kids: HashMap<Option<String>, Vec<usize>> = HashMap::new();
        let mut pos = Vec::with_capacity(nodes.len());
        for (i, n) in nodes.iter().enumerate() {
            index.entry(n.key.clone()).or_insert(i);
            let list = kids.entry(Self::parent_key(n)).or_default();
            pos.push(list.len());
            list.push(i);
        }
        Tree { name, nodes, focus: None, index, kids, pos }
    }

    /// The parent a node is listed under: a box's is the window, an icon's its box (or the window).
    fn parent_key(n: &Node) -> Option<String> {
        if n.group {
            None
        } else {
            n.parent.clone()
        }
    }

    // Groups are in paint order. An icon behind another box cannot be hit
    // through that box, including through its title or an empty row.
    fn at(&self, x: f64, y: f64) -> Option<&Node> {
        let inside = |r: &[f64; 4]| x >= r[0] && y >= r[1] && x < r[0] + r[2] && y < r[1] + r[3];
        let group = self.nodes.iter().rev().find(|n| n.group && inside(&n.rect));
        let parent = group.map(|n| n.key.as_str());
        self.nodes.iter().rev().find(|n| !n.group && n.parent.as_deref() == parent && inside(&n.rect)).or(group)
    }

    fn node(&self, key: &str) -> Option<&Node> {
        self.index.get(key).map(|&i| &self.nodes[i])
    }
}

/// Each surface window's tree.
static TREES: Mutex<Option<HashMap<isize, Tree>>> = Mutex::new(None);

fn with_tree<T>(hwnd: isize, f: impl FnOnce(&Tree) -> T) -> Option<T> {
    let g = TREES.lock().unwrap_or_else(|p| p.into_inner());
    g.as_ref()?.get(&hwnd).map(f)
}

thread_local! {
    /// What each window's tree was last made from (`update`): the same, nothing is made again.
    static MADE_FROM: std::cell::RefCell<HashMap<isize, u64>> = std::cell::RefCell::new(HashMap::new());
}

// A scrolled item remains in reading order. Report only the part that
// can be pointed at, and an empty rectangle when the whole item is clipped.
fn clipped(r: Rect, clip: Rect) -> Rect {
    let (x, y) = (r.x.max(clip.x), r.y.max(clip.y));
    let (w, h) = (r.right().min(clip.right()) - x, r.bottom().min(clip.bottom()) - y);
    if w > 0.0 && h > 0.0 { Rect::new(x, y, w, h) } else { Rect::default() }
}

/// Keep the copy of what the screen in use shows; tell a screen reader where the focus went.
pub fn update(app: &App) {
    if !unsafe { UiaClientsAreListening() }.as_bool() {
        return;
    }
    let mut o = POINT::default();
    unsafe {
        let _ = ClientToScreen(app.hwnd, &mut o);
    }
    let s = app.scale as f64;
    let h = app.hwnd.0 as isize;
    let show = app.settings.show_icons;
    let boxes: Vec<_> = app.boxes_in_z_order()
        .filter(|b| show && !app.is_tucked(Some(b)) && app.search_box_gone(b) <= 0.5)
        .map(|b| (b, app.shown_rect(b)))
        .collect();
    let clips: HashMap<_, _> = boxes.iter().map(|(b, rect)| (b.id, clipped(App::content_rect(b), *rect))).collect();
    let loose = !app.is_above() && !app.is_tucked(None);
    let mut cells = if show { app.visible_cells() } else { Vec::new() };
    cells.retain_mut(|(k, r, bx)| {
        if let Some(id) = bx {
            let Some(clip) = clips.get(id) else { return false };
            *r = clipped(*r, *clip);
            true
        } else {
            loose && app.search_alpha(k) > 0.0
        }
    });
    // What the tree is made from (where the window is, its scale, the boxes' places and titles,
    // the icons in view and where, their names' generation, the focus): every frame of a fade or
    // a hover is the same, and nothing is made or compared then.
    // Privacy mode hides them here too: a screen reader would say them out loud.
    let privacy = &app.settings.privacy;
    let hidden = (privacy.on && privacy.names, privacy.on && privacy.titles);
    let private = || deskboxes_i18n::t(app.lang, deskboxes_i18n::S::PrivacyMode).to_string();
    let from = {
        use std::hash::{Hash, Hasher};
        let mut x = deskboxes_core::fast::Fast::default();
        (o.x, o.y, app.scale.to_bits(), app.items_gen, hidden).hash(&mut x);
        for (b, r) in &boxes {
            (b.id, r.x.to_bits(), r.y.to_bits(), r.w.to_bits(), r.h.to_bits(), b.title()).hash(&mut x);
        }
        for (k, r, bx) in &cells {
            (k, r.x.to_bits(), r.y.to_bits(), r.w.to_bits(), r.h.to_bits(), bx).hash(&mut x);
        }
        app.sel.focus.hash(&mut x);
        x.finish()
    };
    if MADE_FROM.with(|m| m.borrow_mut().insert(h, from) == Some(from)) && with_tree(h, |_| ()).is_some() {
        return;
    }
    let px = |r: Rect| [o.x as f64 + r.x as f64 * s, o.y as f64 + r.y as f64 * s, r.w as f64 * s, r.h as f64 * s];
    let mut nodes: Vec<Node> = Vec::with_capacity(boxes.len() + cells.len());
    nodes.extend(boxes.into_iter().map(|(b, r)| Node { key: format!("b{}", b.id), parent: None, name: if hidden.1 { private() } else { b.title().to_string() }, group: true, rect: px(r) }));
    for (k, r, bx) in cells {
        let Some(it) = app.items.get(&k) else { continue };
        nodes.push(Node { key: k.0.to_string(), parent: bx.map(|id| format!("b{id}")), name: if hidden.0 { private() } else { it.display_name.clone() }, group: false, rect: px(r) });
    }
    let mut tree = Tree::new("Deskboxes".into(), nodes);
    let focus = app.sel.focus.as_ref().map(|k| k.0.to_string()).filter(|f| tree.index.contains_key(f));
    tree.focus = focus.clone();
    let moved = {
        let mut g = TREES.lock().unwrap_or_else(|p| p.into_inner());
        let m = g.get_or_insert_with(HashMap::new);
        let was = m.get(&h).and_then(|t| t.focus.clone());
        m.insert(h, tree);
        was != focus
    };
    if let (true, Some(f)) = (moved, focus) {
        let p: IRawElementProviderSimple = Elem { hwnd: h, key: Some(f) }.into();
        unsafe {
            let _ = UiaRaiseAutomationEvent(&p, UIA_AutomationFocusChangedEventId);
        }
    }
}

/// The window is gone: its tree too.
pub fn forget(hwnd: HWND) {
    MADE_FROM.with(|m| m.borrow_mut().remove(&(hwnd.0 as isize)));
    let mut g = TREES.lock().unwrap_or_else(|p| p.into_inner());
    if let Some(m) = g.as_mut() {
        m.remove(&(hwnd.0 as isize));
    }
}

/// WM_GETOBJECT for a surface window: its tree's root.
pub fn get_object(hwnd: HWND, w: WPARAM, l: LPARAM) -> Option<LRESULT> {
    if l.0 as i32 != UiaRootObjectId {
        return None;
    }
    let p: IRawElementProviderSimple = Elem { hwnd: hwnd.0 as isize, key: None }.into();
    Some(unsafe { UiaReturnRawElementProvider(hwnd, w, l, &p) })
}

/// The window (`key` None) or a box or icon in it.
#[implement(IRawElementProviderSimple, IRawElementProviderFragment, IRawElementProviderFragmentRoot)]
struct Elem {
    hwnd: isize,
    key: Option<String>,
}

fn none<T>() -> windows::core::Result<T> {
    Err(windows::core::Error::empty())
}

impl Elem {
    /// What `f` reads of this element's node (None: the window, or a node gone since).
    fn with_node<T>(&self, f: impl FnOnce(&Tree, &Node) -> T) -> Option<T> {
        let k = self.key.as_ref()?;
        with_tree(self.hwnd, |t| t.node(k).map(|n| f(t, n))).flatten()
    }
    fn make(&self, key: Option<String>) -> IRawElementProviderFragment {
        Elem { hwnd: self.hwnd, key }.into()
    }
}

impl IRawElementProviderSimple_Impl for Elem_Impl {
    fn ProviderOptions(&self) -> windows::core::Result<ProviderOptions> {
        // Called on UI Automation's threads: everything read is behind the TREES lock.
        Ok(ProviderOptions_ServerSideProvider)
    }

    fn GetPatternProvider(&self, _pattern: UIA_PATTERN_ID) -> windows::core::Result<windows::core::IUnknown> {
        none()
    }

    fn GetPropertyValue(&self, id: UIA_PROPERTY_ID) -> windows::core::Result<VARIANT> {
        if self.key.is_none() {
            // The window itself (the rest comes from its host provider).
            return Ok(match id {
                UIA_NamePropertyId => VARIANT::from(BSTR::from(with_tree(self.hwnd, |t| t.name.clone()).unwrap_or_else(|| "Deskboxes".into()))),
                UIA_ControlTypePropertyId => VARIANT::from(UIA_PaneControlTypeId.0),
                _ => VARIANT::default(),
            });
        }
        let Some((n, focused)) = self.with_node(|t, n| (n.clone(), t.focus.as_deref() == Some(n.key.as_str()))) else {
            return Err(windows::core::Error::from(windows::core::HRESULT(UIA_E_ELEMENTNOTAVAILABLE as i32)));
        };
        Ok(match id {
            UIA_NamePropertyId => VARIANT::from(BSTR::from(n.name.as_str())),
            UIA_ControlTypePropertyId => VARIANT::from(if n.group { UIA_GroupControlTypeId.0 } else { UIA_ListItemControlTypeId.0 }),
            UIA_AutomationIdPropertyId => VARIANT::from(BSTR::from(n.key.as_str())),
            UIA_IsOffscreenPropertyId => VARIANT::from(n.rect[2] <= 0.0 || n.rect[3] <= 0.0),
            UIA_IsKeyboardFocusablePropertyId => VARIANT::from(!n.group),
            UIA_HasKeyboardFocusPropertyId => VARIANT::from(focused),
            UIA_IsControlElementPropertyId | UIA_IsContentElementPropertyId | UIA_IsEnabledPropertyId => VARIANT::from(true),
            _ => VARIANT::default(),
        })
    }

    fn HostRawElementProvider(&self) -> windows::core::Result<IRawElementProviderSimple> {
        if self.key.is_none() {
            unsafe { UiaHostProviderFromHwnd(HWND(self.hwnd as _)) }
        } else {
            none()
        }
    }
}

impl IRawElementProviderFragment_Impl for Elem_Impl {
    fn Navigate(&self, dir: NavigateDirection) -> windows::core::Result<IRawElementProviderFragment> {
        // (Each step is a look-up in the tree's indexes: walking all of a large box is linear.)
        // Some(None): the window; Some(Some(k)): that node.
        let to: Option<Option<String>> = with_tree(self.hwnd, |t| {
            let me = match &self.key {
                None => None,
                Some(k) => Some(*t.index.get(k)?),
            };
            match dir {
                NavigateDirection_Parent => me.map(|i| t.nodes[i].parent.clone()),
                NavigateDirection_FirstChild | NavigateDirection_LastChild => {
                    if me.is_some_and(|i| !t.nodes[i].group) {
                        return None;
                    }
                    let kids = t.kids.get(&self.key)?;
                    let k = if dir == NavigateDirection_FirstChild { kids.first() } else { kids.last() };
                    k.map(|&k| Some(t.nodes[k].key.clone()))
                }
                NavigateDirection_NextSibling | NavigateDirection_PreviousSibling => {
                    let i = me?;
                    let sibs = t.kids.get(&Tree::parent_key(&t.nodes[i]))?;
                    let at = t.pos[i];
                    let j = if dir == NavigateDirection_NextSibling { at.checked_add(1) } else { at.checked_sub(1) };
                    j.and_then(|j| sibs.get(j)).map(|&k| Some(t.nodes[k].key.clone()))
                }
                _ => None,
            }
        })
        .flatten();
        match to {
            Some(k) => Ok(self.make(k)),
            None => none(),
        }
    }

    fn GetRuntimeId(&self) -> windows::core::Result<*mut SAFEARRAY> {
        let Some(k) = &self.key else { return Ok(std::ptr::null_mut()) };
        // A key's hash: the same box or icon is the same element from update to update.
        let mut h: u64 = 0xcbf29ce484222325;
        for b in k.bytes() {
            h = (h ^ b as u64).wrapping_mul(0x100000001b3);
        }
        unsafe {
            let sa = SafeArrayCreateVector(VT_I4, 0, 3);
            if sa.is_null() {
                return Err(E_OUTOFMEMORY.into());
            }
            for (i, v) in [UiaAppendRuntimeId as i32, h as i32, (h >> 32) as i32].iter().enumerate() {
                let idx = i as i32;
                if let Err(e) = SafeArrayPutElement(sa, &idx, v as *const i32 as *const _) {
                    let _ = SafeArrayDestroy(sa);
                    return Err(e);
                }
            }
            Ok(sa)
        }
    }

    fn BoundingRectangle(&self) -> windows::core::Result<UiaRect> {
        if self.key.is_none() {
            return Ok(UiaRect::default());
        }
        match self.with_node(|_, n| n.rect) {
            Some(r) => Ok(UiaRect { left: r[0], top: r[1], width: r[2], height: r[3] }),
            None => Err(windows::core::Error::from(windows::core::HRESULT(UIA_E_ELEMENTNOTAVAILABLE as i32))),
        }
    }

    fn GetEmbeddedFragmentRoots(&self) -> windows::core::Result<*mut SAFEARRAY> {
        Ok(std::ptr::null_mut())
    }

    fn SetFocus(&self) -> windows::core::Result<()> {
        // (The window itself: UI Automation has focused it already. A box takes no focus.)
        match (&self.key, self.with_node(|_, n| n.group)) {
            (None, _) => Ok(()),
            (Some(k), Some(false)) => {
                crate::events::post(crate::events::Ev::FocusIcon(self.hwnd, k.clone()));
                Ok(())
            }
            (_, Some(true)) => Err(windows::core::Error::from(windows::core::HRESULT(UIA_E_INVALIDOPERATION as i32))),
            (_, None) => Err(windows::core::Error::from(windows::core::HRESULT(UIA_E_ELEMENTNOTAVAILABLE as i32))),
        }
    }

    fn FragmentRoot(&self) -> windows::core::Result<IRawElementProviderFragmentRoot> {
        Ok(Elem { hwnd: self.hwnd, key: None }.into())
    }
}

impl IRawElementProviderFragmentRoot_Impl for Elem_Impl {
    fn ElementProviderFromPoint(&self, x: f64, y: f64) -> windows::core::Result<IRawElementProviderFragment> {
        let hit = with_tree(self.hwnd, |t| t.at(x, y).map(|n| n.key.clone())).flatten();
        Ok(self.make(hit))
    }

    fn GetFocus(&self) -> windows::core::Result<IRawElementProviderFragment> {
        match with_tree(self.hwnd, |t| t.focus.clone()).flatten() {
            Some(f) => Ok(self.make(Some(f))),
            None => none(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clipped_items_cannot_cover_the_header_or_the_next_box() {
        let viewport = Rect::new(0.0, 30.0, 100.0, 80.0);
        assert_eq!(clipped(Rect::new(0.0, -20.0, 80.0, 70.0), viewport), Rect::new(0.0, 30.0, 80.0, 20.0));
        assert_eq!(clipped(Rect::new(0.0, 120.0, 80.0, 70.0), viewport), Rect::default());
    }

    #[test]
    fn pointer_finds_only_children_of_the_front_box() {
        let node = |key: &str, parent: Option<&str>, group, x| Node {
            key: key.into(), parent: parent.map(str::to_string), name: key.into(), group, rect: [x, 0.0, 100.0, 100.0],
        };
        let tree = Tree::new(String::new(), vec![
            node("back", None, true, 0.0), node("front", None, true, 40.0),
            node("top", Some("front"), false, 70.0), node("bottom", Some("back"), false, 0.0),
            node("loose", None, false, 100.0),
        ]);
        for (x, name) in [(25.0, "bottom"), (50.0, "front"), (80.0, "top"), (150.0, "loose")] {
            assert_eq!(tree.at(x, 10.0).unwrap().key, name);
        }
    }
}
