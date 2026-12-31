//! Data model (docs/ARCHITECTURE.md §7).

use crate::geom::{Cell, Rect};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Stable identity of a desktop item.
/// - `f:<volume serial hex>:<FileId hex>` for files and folders (survives renames and moves),
/// - `p:<lower-case parsing path>` when no FileId is available,
/// - `v:<::{CLSID}>` for virtual items (This PC, Recycle Bin, ...).
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
/// (Shared text: a key is cloned often, into every undo step's layout too.)
pub struct ItemKey(pub std::sync::Arc<str>);

impl ItemKey {
    pub fn file(volume: u64, file_id: u128) -> Self {
        ItemKey(format!("f:{volume:x}:{file_id:032x}").into())
    }
    pub fn path(p: &str) -> Self {
        ItemKey(format!("p:{}", p.to_lowercase()).into())
    }
    pub fn virtual_item(parsing: &str) -> Self {
        ItemKey(format!("v:{}", parsing.to_lowercase()).into())
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ItemKind {
    File,
    Folder,
    Shortcut,
    UrlFile,
    Virtual,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Source {
    User,
    Public,
    Virtual,
    Fixture,
    /// In a folder a folder box shows (not on the desktop).
    Folder,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Item {
    pub key: ItemKey,
    /// Full path, or `::{CLSID}` for virtual items. What the shell host and file ops receive.
    pub parsing_name: String,
    /// Explorer's name for it (SIGDN_NORMALDISPLAY: hides .lnk/.url and, by setting, extensions).
    pub display_name: String,
    pub kind: ItemKind,
    pub ext: String,
    pub size: u64,
    /// FILETIME (100 ns since 1601) of the last write.
    pub modified: u64,
    pub attrs: u32,
    pub source: Source,
    /// Index into the icon cache (shared by items with the same system icon).
    pub icon: u32,
    /// Where a shortcut leads: a .lnk's target (a path, or a shell item's parsing name) and its
    /// arguments after a space, or a .url's URL. Empty for other items, or when it could not be
    /// read (a file only in the cloud is not downloaded for it).
    #[serde(default)]
    pub link: String,
}

impl Item {
    pub fn is_folder(&self) -> bool {
        self.kind == ItemKind::Folder
    }

    /// The file's extension when its shown name leaves it out (".lnk" and ".url" always,
    /// others when Explorer hides known extensions), with its dot, as the file has it.
    pub fn hidden_ext(&self) -> Option<String> {
        if self.is_folder() || self.parsing_name.starts_with("::") {
            return None;
        }
        let file = self.parsing_name.rsplit(['\\', '/']).next().unwrap_or("");
        let dot = file.rfind('.').filter(|d| *d > 0 && *d + 1 < file.len())?;
        let ext = &file[dot..];
        let shown = self.display_name.to_lowercase();
        (!shown.ends_with(&ext.to_lowercase())).then(|| ext.to_string())
    }

    /// The file name a rename to `typed` means: Explorer keeps a hidden extension (a shortcut
    /// renamed "Game" stays "Game.lnk"), unless it was typed.
    pub fn name_for_rename(&self, typed: &str) -> String {
        match self.hidden_ext() {
            Some(ext) if !typed.to_lowercase().ends_with(&ext.to_lowercase()) => format!("{typed}{ext}"),
            _ => typed.to_string(),
        }
    }

    /// The file name for what was typed as its new name, as Windows would have it: no line breaks,
    /// tabs or spaces around it, no dots at its end. None: nothing left of it, or its own name.
    pub fn renamed_to(&self, typed: &str) -> Option<String> {
        let t: String = typed.chars().filter(|c| !c.is_control()).collect();
        let t = t.trim();
        let t = if self.hidden_ext().is_none() { t.trim_end_matches(['.', ' ']) } else { t };
        if t.trim_matches(['.', ' ']).is_empty() || t == self.display_name {
            return None;
        }
        Some(self.name_for_rename(t))
    }

    /// Whether the file `name` would be of another type than this one: another extension, or none.
    /// (Its app does not open it then.)
    pub fn another_type(&self, name: &str) -> bool {
        let ext = |n: &str| n.rfind('.').filter(|i| *i > 0).map(|i| n[i + 1..].to_lowercase()).unwrap_or_default();
        let was = ext(self.parsing_name.rsplit(['\\', '/']).next().unwrap_or(""));
        !self.is_folder() && !self.parsing_name.starts_with("::") && !was.is_empty() && ext(name) != was
    }
}

#[cfg(test)]
mod rename_tests {
    use super::*;

    fn item(path: &str, shown: &str) -> Item {
        Item {
            key: ItemKey::path(path),
            parsing_name: path.into(),
            display_name: shown.into(),
            kind: ItemKind::File,
            ext: String::new(),
            size: 0,
            modified: 0,
            attrs: 0,
            source: Source::User,
            icon: 0,
            link: String::new(),
        }
    }

    #[test]
    fn events_come_back_when_they_should() {
        use crate::cal::days;
        let e = |date: &str, repeat: &str, yearly| CalEvent { date: date.into(), repeat: repeat.into(), yearly, ..Default::default() };
        let on = |e: &CalEvent, y, m, d| e.on(days(y, m, d));
        let once = e("2026-12-24", "", false);
        assert!(on(&once, 2026, 12, 24) && !on(&once, 2027, 12, 24) && !on(&once, 2026, 12, 31));
        let week = e("2026-12-24", "week", false);
        assert!(on(&week, 2026, 12, 24) && on(&week, 2026, 12, 31) && on(&week, 2027, 1, 7) && !on(&week, 2026, 12, 17) && !on(&week, 2026, 12, 30));
        // The last day of a shorter month, and the 31st again after it.
        let month = e("2027-01-31", "month", false);
        assert!(on(&month, 2027, 2, 28) && !on(&month, 2027, 2, 27) && on(&month, 2027, 3, 31) && !on(&month, 2027, 3, 30) && on(&month, 2027, 4, 30) && !on(&month, 2026, 12, 31));
        assert!(on(&month, 2028, 2, 29) && !on(&month, 2028, 2, 28));
        let mid = e("2027-01-15", "month", false);
        assert!(on(&mid, 2027, 2, 15) && !on(&mid, 2027, 2, 28));
        let year = e("2020-05-02", "", true);
        assert!(on(&year, 2020, 5, 2) && on(&year, 2027, 5, 2) && !on(&year, 2019, 5, 2) && !on(&year, 2027, 6, 2));
        assert!(!e("soon", "week", false).on(20_000));
    }

    #[test]
    fn hidden_extensions_stay() {
        let lnk = item(r"C:\D\Game.lnk", "Game");
        assert_eq!(lnk.hidden_ext().as_deref(), Some(".lnk"));
        assert_eq!(lnk.name_for_rename("Play"), "Play.lnk");
        assert_eq!(lnk.name_for_rename("Play.LNK"), "Play.LNK");
        let shown = item(r"C:\D\a.txt", "a.txt");
        assert_eq!(shown.hidden_ext(), None);
        assert_eq!(shown.name_for_rename("b.txt"), "b.txt");
        let hidden = item(r"C:\D\my.notes.txt", "my.notes");
        assert_eq!(hidden.name_for_rename("other"), "other.txt");
        assert_eq!(item(r"C:\D\README", "README").hidden_ext(), None);
    }

    #[test]
    fn what_is_typed_becomes_a_name_windows_takes() {
        let shown = item(r"C:\D\a.txt", "a.txt");
        for (typed, name) in [("b.txt", "b.txt"), ("  b.txt \t", "b.txt"), ("a\tb\r\n.txt", "ab.txt"), ("b. .", "b"), (".env", ".env"), ("A.txt", "A.txt"), ("\u{105}.txt", "\u{105}.txt")] {
            assert_eq!(shown.renamed_to(typed).as_deref(), Some(name), "{typed:?}");
        }
        for nothing in ["", "   ", "\t", ".", "..", "...", ". .", "a.txt", " a.txt. "] {
            assert_eq!(shown.renamed_to(nothing), None, "{nothing:?}");
        }
        let lnk = item(r"C:\D\Game.lnk", "Game");
        assert_eq!(lnk.renamed_to("v1.").as_deref(), Some("v1..lnk"));
        assert_eq!(lnk.renamed_to(" Game "), None);
        assert_eq!(lnk.renamed_to("..."), None);
    }

    #[test]
    fn a_lost_or_changed_extension_is_another_type() {
        let pdf = item(r"C:\my.docs\a.b.pdf", "a.b.pdf");
        for other in ["\u{105}", "a", "a.b", "a.pd", "a.pdf.txt", ".pdf"] {
            assert!(pdf.another_type(other), "{other}");
        }
        for same in ["x.pdf", "a.PDF", "a.b.c.pdf"] {
            assert!(!pdf.another_type(same), "{same}");
        }
        assert!(!item(r"C:\my.docs\README", "README").another_type("a.txt"));
        assert!(!item(r"C:\d\.gitignore", ".gitignore").another_type("x"));
        let lnk = item(r"C:\D\Game.lnk", "Game");
        assert!(!lnk.another_type(&lnk.renamed_to("Play 2.0").unwrap()));
        assert!(!Item { kind: ItemKind::Folder, ..item(r"C:\d\v1.0", "v1.0") }.another_type("v2"));
    }
}

/// Box background material. `Mica` follows the system light/dark mode (user requirement).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Material {
    Mica,
    Plain,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Rgba {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

/// Per-box look: color, background transparency and blur are user-adjustable per box.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BoxStyle {
    #[serde(deserialize_with = "known_material")]
    pub material: Material,
    /// Tint color; `None` = the theme's Mica tint.
    pub color: Option<Rgba>,
    /// Background opacity 0..1 (tint strength over the blurred wallpaper).
    #[serde(deserialize_with = "opacity")]
    pub opacity: f32,
    /// Blur radius in DIPs (Mica uses a large blur).
    #[serde(deserialize_with = "blur")]
    pub blur: f32,
    /// These two are the user's own numbers, also where they are the ones a material was before it
    /// was Windows' own (`surface`).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub own_glass: bool,
    /// How much of the wallpaper Mica, Acrylic or Glass lets through (0 to 1). None: as much as
    /// each does.
    #[serde(skip_serializing_if = "Option::is_none", deserialize_with = "crate::tidy::share")]
    pub clear: Option<f32>,
    /// Title text color; `None` = theme.
    pub title_color: Option<Rgba>,
    /// Color for the selected tab when the tab has no explicit color.
    pub tab_accent: Option<Rgba>,
}

impl BoxStyle {
    /// What the box is made of. (A solid one is only its color.)
    pub fn surface(&self) -> Surface {
        if self.own_glass || self.material == Material::Plain { Surface::Custom } else { Surface::of_glass(self.opacity, self.blur) }
    }

    /// Made of `s` from now on.
    pub fn set_surface(&mut self, s: Surface) {
        (self.opacity, self.blur) = material(s.name()).unwrap_or(GLASS);
        (self.material, self.own_glass, self.clear) = (Material::Mica, false, None);
    }

    /// A transparency and blur of the user's own.
    pub fn set_glass(&mut self, opacity: f32, blur: f32) {
        (self.opacity, self.blur) = (opacity, blur);
        self.own_glass = !material_of(opacity, blur).is_empty();
    }
}

/// (One this version does not know, from a newer one: the usual. It cost the whole layout.)
fn known_material<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Material, D::Error> {
    let v = serde_json::Value::deserialize(d)?;
    Ok(if v == "Plain" { Material::Plain } else { Material::Mica })
}

fn opacity<'de, D: serde::Deserializer<'de>>(d: D) -> Result<f32, D::Error> {
    crate::tidy::number_or(d, 0.6)
}

fn blur<'de, D: serde::Deserializer<'de>>(d: D) -> Result<f32, D::Error> {
    crate::tidy::number_or(d, 60.0)
}

impl Default for BoxStyle {
    fn default() -> Self {
        BoxStyle {
            material: Material::Mica,
            color: None,
            opacity: MICA.0,
            blur: MICA.1,
            own_glass: false,
            clear: None,
            title_color: None,
            tab_accent: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Tab {
    pub id: u32,
    pub title: String,
    /// Items in display order.
    pub items: Vec<ItemKey>,
    /// The box this tab represents. Old layouts and standalone boxes use the
    /// enclosing box's defaults until the first independent edit or move.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settings: Option<BoxSettings>,
    /// Tab color (its pill / underline); `None` = neutral.
    #[serde(default)]
    pub color: Option<Rgba>,
    /// Old layouts used the tab accent as a fallback box color. Preserve that
    /// appearance until the user edits either color, then keep them independent.
    #[serde(default)]
    pub accent_only: bool,
    /// The box's background while this tab is open; `None` = the box's own color.
    #[serde(default)]
    pub box_color: Option<Rgba>,
    /// A folder box's tab: the folder it shows ("" = the box's `folder`, as before tabs).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub folder: String,
    /// The subfolder this tab is in now ("" = `folder` itself).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub folder_at: String,
}

impl Tab {
    pub fn background_override(&self) -> Option<Rgba> {
        self.box_color.or_else(|| if self.accent_only { None } else { self.color })
    }

    pub fn set_accent(&mut self, accent: Option<Rgba>) {
        self.box_color = self.background_override();
        self.accent_only = true;
        self.color = accent;
    }

    pub fn new(id: u32, title: &str) -> Tab {
        Tab {
            id,
            title: title.to_string(),
            settings: None,
            items: vec![],
            color: None,
            box_color: None,
            accent_only: true,
            folder: String::new(),
            folder_at: String::new(),
        }
    }
}

/// How a box shows its icons (Explorer's View menu).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum View {
    /// Icons in a grid, the name under each (at the box's icon size).
    Icons,
    /// Small icons with the name to the right, in columns.
    List,
    /// One row per item: name, date modified, type, size.
    Details,
    /// A bigger icon with the name, type and size to the right.
    Tiles,
    /// Games as their store covers (portrait, 2:3), the name under each; an icon on a
    /// cover-sized tile where there is no cover.
    Covers,
}

impl View {
    pub fn parse(s: &str) -> View {
        match s {
            "list" => View::List,
            "details" => View::Details,
            "tiles" => View::Tiles,
            "covers" => View::Covers,
            _ => View::Icons,
        }
    }
    pub fn id(self) -> &'static str {
        match self {
            View::Icons => "",
            View::List => "list",
            View::Details => "details",
            View::Tiles => "tiles",
            View::Covers => "covers",
        }
    }
}

/// Explorer's icon sizes for a box (DIPs), smallest first: small, medium, large, extra large.
pub const BOX_ICON_SIZES: [u32; 4] = [32, 48, 96, 256];
/// The steps Ctrl + mouse wheel goes through in a box, as in a File Explorer window.
pub const BOX_WHEEL_SIZES: [u32; 9] = [32, 40, 48, 64, 80, 96, 128, 192, 256];

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BoxModel {
    pub id: u32,
    /// Position and size in DIPs relative to the monitor's top-left.
    pub rect: Rect,
    /// Standalone settings, stored at the original JSON keys for compatibility.
    #[serde(flatten)]
    pub(crate) base: BoxSettings,
    /// One tab = a plain box (its title is the box title); two or more = a tab header.
    pub tabs: Vec<Tab>,
    pub active_tab: usize,
    /// A folder box: shows this folder's contents (its files stay where they are); "" = a
    /// normal box.
    #[serde(default)]
    pub folder: String,
    /// The subfolder it is showing now ("" = `folder` itself). Before folder boxes had tabs;
    /// each tab keeps its own now (`Tab::folder_at`).
    #[serde(default)]
    pub folder_at: String,
}

/// Presentation and behavior travel with a box. While grouped, the frame
/// respects every member's locks, visibility and roll-up preferences.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct BoxSettings {
    pub style: BoxStyle,
    #[serde(default)]
    pub(crate) rolled_up: bool,
    /// This box stays open even when automatic edge roll-up is enabled.
    #[serde(default)]
    pub(crate) edge_roll_disabled: bool,
    /// What the user cannot change by hand.
    #[serde(default)]
    pub(crate) locks: BoxLocks,
    /// Icons shown by name, with an A–Z index when they do not all fit.
    #[serde(default)]
    pub az: bool,
    /// Icon tint of this box: "" = as all boxes (Settings), "off", "box" (the box's color) or
    /// "#RRGGBB".
    #[serde(default)]
    pub tint: String,
    /// Icons blend into the wallpaper: "" = as all boxes (Settings), "on" or "off".
    #[serde(default)]
    pub blend: String,
    /// How far it blends in, 0..1 (None: as all boxes).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blend_strength: Option<f32>,
    /// Stays on the desktop when everything is hidden with a double-click.
    #[serde(default)]
    pub(crate) stay_visible: bool,
    /// How it shows its icons: "" = icons, "list", "details", "tiles" or "covers" (`View`).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub view: String,
    /// Icon size in DIPs for the icons view; 0 = the desktop's size.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub icon_size: u32,
    /// Its own outline, corners, title and tabs, where they are not as all boxes'.
    #[serde(default, skip_serializing_if = "BoxLook::is_none")]
    pub look: BoxLook,
}

/// What of a box's look is its own (`None`: as all boxes', `LookSettings` and `TabSettings::style`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct BoxLook {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title_bar: Option<TitleBarStyle>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub band: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub align: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title_size: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub compact: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title_font: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title_weight: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub radius: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub outline: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub outline_w: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title_buttons: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub buttons_always: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub titles_hover: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scroll_hover: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tab_style: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tab_fill: Option<bool>,
}

impl BoxLook {
    pub fn is_none(&self) -> bool {
        *self == BoxLook::default()
    }

    /// How high the box's title bar is: `all` boxes', or as its own text size or height make it.
    pub fn title_h(&self, all: f32, (size, compact): (f32, bool)) -> f32 {
        if self.title_size.is_none() && self.compact.is_none() {
            return all;
        }
        title_height(self.title_size.unwrap_or(size), self.compact.unwrap_or(compact))
    }

    /// All of a box's look: its own over all boxes' (`all`).
    pub fn over<'a>(&self, all: &'a LookSettings) -> std::borrow::Cow<'a, LookSettings> {
        if self.is_none() {
            return std::borrow::Cow::Borrowed(all);
        }
        let mut l = all.clone();
        fn put<T: Clone>(to: &mut T, own: &Option<T>) {
            if let Some(v) = own {
                *to = v.clone();
            }
        }
        put(&mut l.title_bar, &self.title_bar);
        put(&mut l.band, &self.band);
        put(&mut l.align, &self.align);
        put(&mut l.title_size, &self.title_size);
        put(&mut l.compact, &self.compact);
        put(&mut l.title_font, &self.title_font);
        put(&mut l.title_weight, &self.title_weight);
        put(&mut l.radius, &self.radius);
        put(&mut l.outline, &self.outline);
        put(&mut l.outline_w, &self.outline_w);
        put(&mut l.title_buttons, &self.title_buttons);
        put(&mut l.buttons_always, &self.buttons_always);
        put(&mut l.titles_on_hover, &self.titles_hover);
        put(&mut l.scroll_on_hover, &self.scroll_hover);
        std::borrow::Cow::Owned(l)
    }

    /// Option `key` as Settings sends it (its names in `LookSettings`' JSON); what all boxes have is
    /// no longer the box's own. False: there is no such option.
    pub fn set(&mut self, key: &str, v: &serde_json::Value, all: &LookSettings, tabs: &TabSettings) -> bool {
        let num = |lo: f32, hi: f32, all: f32| v.as_f64().map(|x| (x as f32).clamp(lo, hi)).filter(|x| (x - all).abs() > 1e-4);
        let word = |all: &str| v.as_str().filter(|x| *x != all).map(str::to_string);
        let on = |all: bool| v.as_bool().filter(|x| *x != all);
        match key {
            "titleBar" => {
                let named = match v.as_str() {
                    Some("page") => Some(TitleBarStyle::Page),
                    Some("band") => Some(TitleBarStyle::Band),
                    Some("solid") => Some(TitleBarStyle::Solid),
                    Some("clear") => Some(TitleBarStyle::Clear),
                    _ => None,
                };
                self.title_bar = named.filter(|x| *x != all.title_bar);
            }
            "band" => self.band = num(0.0, 1.0, all.band),
            "align" => self.align = word(&all.align),
            "titleSize" => self.title_size = num(9.0, 24.0, all.title_size),
            "compact" => self.compact = on(all.compact),
            "titleFont" => self.title_font = word(&all.title_font),
            "titleWeight" => self.title_weight = word(&all.title_weight),
            "radius" => self.radius = num(0.0, BOX_RADIUS_MAX, all.radius),
            "outline" => self.outline = word(&all.outline),
            "outlineW" => self.outline_w = num(0.5, 4.0, all.outline_w),
            "titleButtons" => self.title_buttons = on(all.title_buttons),
            "buttonsAlways" => self.buttons_always = on(all.buttons_always),
            "titlesHover" => self.titles_hover = on(all.titles_on_hover),
            "scrollHover" => self.scroll_hover = on(all.scroll_on_hover),
            "tabStyle" => self.tab_style = word(&tabs.style),
            "tabFill" => self.tab_fill = on(tabs.fills(self.tab_style.as_deref().unwrap_or(&tabs.style))),
            "reset" => *self = BoxLook::default(),
            _ => return false,
        }
        true
    }
}

/// How high the title bar is with titles of `size` (DIPs): Windows' 40 at its 12, or 32.
pub fn title_height(size: f32, compact: bool) -> f32 {
    (size.clamp(9.0, 24.0) + if compact { 20.0 } else { 28.0 }).round()
}

/// How much higher that is than titles were until 0.3.0 beta 4.
pub const TITLES_GREW: f32 = 10.0;

fn is_zero(v: &u32) -> bool {
    *v == 0
}

/// A box's locks: each stops one kind of change by hand (menus still work).
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BoxLocks {
    /// The box cannot be moved.
    pub position: bool,
    /// The box cannot be resized.
    pub size: bool,
    /// Icons cannot be dragged into, out of or around the box.
    pub icons: bool,
    /// Tabs cannot be added, dragged, torn off or combined.
    pub tabs: bool,
}

impl BoxSettings {
    pub fn icons_locked(&self) -> bool {
        self.locks.icons
    }
}

impl BoxLocks {
    pub const ALL: BoxLocks = BoxLocks { position: true, size: true, icons: true, tabs: true };
    pub fn any(&self) -> bool {
        self.position || self.size || self.icons || self.tabs
    }
}

// Existing box operations work on the visible box, including when a tab switch
// comes from search, keyboard navigation or undo. No settings are swapped on focus.
impl std::ops::Deref for BoxModel {
    type Target = BoxSettings;
    fn deref(&self) -> &BoxSettings {
        self.settings_for(self.active_tab)
    }
}

impl std::ops::DerefMut for BoxModel {
    fn deref_mut(&mut self) -> &mut BoxSettings {
        self.settings_for_mut(self.active_tab)
    }
}

impl BoxModel {
    pub fn settings_for(&self, index: usize) -> &BoxSettings {
        self.tabs.get(index).and_then(|t| t.settings.as_ref()).unwrap_or(&self.base)
    }

    pub fn settings_for_mut(&mut self, index: usize) -> &mut BoxSettings {
        let grouped = self.tabs.len() > 1;
        if let Some(tab) = self.tabs.get_mut(index) {
            if grouped || tab.settings.is_some() {
                return tab.settings.get_or_insert_with(|| self.base.clone());
            }
        }
        &mut self.base
    }

    pub fn background(&self, index: usize) -> Option<Rgba> {
        self.tabs.get(index).and_then(Tab::background_override).or(self.settings_for(index).style.color)
    }

    /// Resolve a legacy tab color when editing a box's look. Only the box
    /// color control owns the background from this point on.
    pub fn set_background(&mut self, index: usize, color: Option<Rgba>) {
        let Some(tab) = self.tabs.get_mut(index) else { return };
        tab.box_color = None;
        tab.accent_only = true;
        self.settings_for_mut(index).style.color = color;
    }

    pub fn apply_style_to_all(&mut self, style: &BoxStyle) {
        for s in self.all_settings_mut() {
            s.style = style.clone();
            s.look = BoxLook::default();
        }
        for t in &mut self.tabs {
            t.box_color = None;
            t.accent_only = true;
        }
    }

    /// Explicit bulk operations also reach inactive boxes and old groups.
    pub fn all_settings_mut(&mut self) -> impl Iterator<Item = &mut BoxSettings> {
        std::iter::once(&mut self.base).chain(self.tabs.iter_mut().filter_map(|t| t.settings.as_mut()))
    }

    /// When a tab loses the group that supplied its defaults, carry them with it.
    pub(crate) fn take_tab(&mut self, index: usize) -> Tab {
        let mut tab = self.tabs.remove(index);
        tab.settings.get_or_insert_with(|| self.base.clone());
        if self.active_tab > index || self.active_tab >= self.tabs.len() {
            self.active_tab = self.active_tab.saturating_sub(1);
        }
        if self.tabs.len() == 1 {
            if let Some(settings) = self.tabs[0].settings.take() {
                self.base = settings;
            }
        }
        tab
    }
}

impl BoxModel {
    // A group can contain a mix of inherited and independent settings. Once
    // every member has its own, the old base no longer gets a vote.
    fn members(&self) -> impl Iterator<Item = &BoxSettings> {
        (0..self.tabs.len().max(1)).map(|i| self.settings_for(i))
    }

    // Enabling a restriction attaches it to its owner so it travels on detach.
    // Turning it off from any tab must clear it for the whole frame.
    fn set_shared(&mut self, index: usize, field: fn(&mut BoxSettings) -> &mut bool, on: bool) {
        if on {
            *field(self.settings_for_mut(index)) = true;
        } else {
            for member in self.all_settings_mut() {
                *field(member) = false;
            }
        }
    }

    /// Older groups can contain a mix of choices. Honor explicit blending
    /// first, then an opt-out, then the desktop setting. Neither tab order
    /// nor selection changes the result. Joining alone preserves each box's
    /// own preference for when it leaves the group again.
    pub fn blending(&self) -> &'static str {
        let mut choice = "";
        for member in self.members() {
            match member.blend.as_str() {
                "on" => return "on",
                "off" => choice = "off",
                _ => {}
            }
        }
        choice
    }

    /// An explicit edit belongs to every box in the group, including after
    /// detaching. Reset also clears inherited overrides on older layouts.
    pub fn set_blending(&mut self, choice: &str) {
        let choice = match choice {
            "on" | "off" => choice,
            _ => "",
        };
        for s in self.all_settings_mut() {
            choice.clone_into(&mut s.blend);
        }
    }

    /// How far the box blends in when that is its own choice: one for all of a group, as `blending`.
    pub fn blend_strength(&self) -> Option<f32> {
        self.members().find_map(|m| m.blend_strength).map(|s| if s.is_finite() { s.clamp(0.0, 1.0) } else { 0.8 })
    }

    /// (None: as all boxes again.)
    pub fn set_blend_strength(&mut self, strength: Option<f32>) {
        for s in self.all_settings_mut() {
            s.blend_strength = strength.map(|v| v.clamp(0.0, 1.0));
        }
    }

    pub fn locks(&self) -> BoxLocks {
        let mut locks = self.locks;
        for member in self.members() {
            locks.position |= member.locks.position;
            locks.size |= member.locks.size;
            locks.tabs |= member.locks.tabs;
        }
        locks
    }

    pub fn set_locks(&mut self, locks: BoxLocks) {
        let before = self.locks();
        if before.position != locks.position {
            self.set_shared(self.active_tab, |s| &mut s.locks.position, locks.position);
        }
        if before.size != locks.size {
            self.set_shared(self.active_tab, |s| &mut s.locks.size, locks.size);
        }
        if before.tabs != locks.tabs {
            self.set_shared(self.active_tab, |s| &mut s.locks.tabs, locks.tabs);
        }
        if before.icons != locks.icons {
            self.locks.icons = locks.icons;
        }
    }

    pub fn stays_visible(&self) -> bool {
        self.members().any(|s| s.stay_visible)
    }

    pub fn set_stay_visible(&mut self, index: usize, on: bool) {
        self.set_shared(index, |s| &mut s.stay_visible, on);
    }

    pub fn rolled_up(&self) -> bool {
        self.members().any(|s| s.rolled_up)
    }

    pub fn set_rolled_up(&mut self, on: bool) {
        self.set_shared(self.active_tab, |s| &mut s.rolled_up, on);
    }

    pub fn keep_open(&self) -> bool {
        self.members().any(|s| s.edge_roll_disabled)
    }

    pub fn set_keep_open(&mut self, index: usize, on: bool) {
        if on {
            self.set_rolled_up(false);
        }
        self.set_shared(index, |s| &mut s.edge_roll_disabled, on);
    }

    pub fn rolls_up(&self, auto_edge: bool) -> bool {
        self.rolled_up() || (auto_edge && !self.keep_open())
    }

    /// Re-enabling at an edge restores automatic behavior, so undocking still works.
    pub fn toggle_roll_up(&mut self, auto_edge: bool) {
        let enable = !self.rolls_up(auto_edge);
        self.set_rolled_up(enable && !auto_edge);
        self.set_keep_open(self.active_tab, !enable && auto_edge);
    }

    pub fn is_folder(&self) -> bool {
        !self.folder.is_empty()
    }
    pub fn view(&self) -> View {
        View::parse(&self.view)
    }
    /// The folder tab `ti` of a folder box shows (its own, or the box's).
    pub fn tab_root(&self, ti: usize) -> &str {
        match self.tabs.get(ti) {
            Some(t) if !t.folder.is_empty() => &t.folder,
            _ => &self.folder,
        }
    }
    /// The folder tab `ti` is in now (a subfolder of `tab_root`, or it).
    pub fn tab_now(&self, ti: usize) -> &str {
        match self.tabs.get(ti) {
            Some(t) if !t.folder_at.is_empty() => &t.folder_at,
            Some(t) if ti == 0 && t.folder.is_empty() && !self.folder_at.is_empty() => &self.folder_at,
            _ => self.tab_root(ti),
        }
    }
    /// Whether tab `ti` is in a subfolder (its back arrow shows).
    pub fn tab_in_sub(&self, ti: usize) -> bool {
        let (r, n) = (self.tab_root(ti), self.tab_now(ti));
        !n.is_empty() && !n.trim_end_matches('\\').eq_ignore_ascii_case(r.trim_end_matches('\\'))
    }
    /// The folder the open tab of a folder box shows now.
    pub fn folder_now(&self) -> &str {
        self.tab_now(self.active_tab)
    }
    /// The open tab's own folder (where Back stops).
    pub fn folder_root(&self) -> &str {
        self.tab_root(self.active_tab)
    }
    /// Tab `ti` shows `root`, in its subfolder `at` ("" = root).
    pub fn set_tab_folder(&mut self, ti: usize, root: &str, at: &str) {
        if ti == 0 {
            self.folder_at.clear();
        }
        if let Some(t) = self.tabs.get_mut(ti) {
            t.folder = root.to_string();
            t.folder_at = at.to_string();
        }
    }
    /// Every tab of a folder box names its folder (older files kept it on the box).
    pub fn own_folders(&mut self) {
        if !self.is_folder() {
            return;
        }
        for ti in 0..self.tabs.len() {
            let (r, n) = (self.tab_root(ti).to_string(), self.tab_now(ti).to_string());
            let at = if n.eq_ignore_ascii_case(&r) { String::new() } else { n };
            self.set_tab_folder(ti, &r, &at);
        }
    }
    pub fn title(&self) -> &str {
        self.tabs.get(self.active_tab).map(|t| t.title.as_str()).unwrap_or("")
    }
    pub fn active(&self) -> Option<&Tab> {
        self.tabs.get(self.active_tab)
    }
    pub fn contains(&self, k: &ItemKey) -> Option<(usize, usize)> {
        for (ti, t) in self.tabs.iter().enumerate() {
            if let Some(i) = t.items.iter().position(|x| x == k) {
                return Some((ti, i));
            }
        }
        None
    }
}

/// Where an item lives.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Place {
    Grid(Cell),
    Box { box_id: u32, tab: u32 },
}

/// What decides which boxes roll up: the app's settings and the work area (not saved, and no
/// part of what makes two layouts the same). A box that rolls up keeps only its title bar clear
/// of loose icons: icons may sit where it rolls down, and it rolls down over them.
#[derive(Clone, Copy, Debug, Default)]
pub struct RollCtx {
    /// Boxes docked at the top or bottom of the work area roll up (Settings).
    pub edges: bool,
    pub work: Rect,
    /// A title bar's height; 0 = not set (every box keeps all of itself clear).
    pub header: f32,
    /// What it is made of (`title_height`), for a box that has one of these itself.
    pub title: (f32, bool),
    /// The always-visible sidebar on this screen (empty: none): loose icons keep clear of it.
    pub keep_out: Rect,
}

impl PartialEq for RollCtx {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl RollCtx {
    pub fn same(&self, o: &Self) -> bool {
        self.edges == o.edges && self.work == o.work && self.header == o.header && self.title == o.title && self.keep_out == o.keep_out
    }

    /// The part of box `b` loose icons keep clear of: all of it, or the title bar of a box that
    /// rolls up (at the bottom for one docked at the bottom edge, which opens upward).
    pub fn block(&self, b: &BoxModel) -> Rect {
        if self.header <= 0.0 {
            return b.rect;
        }
        let (w, e) = (self.work, 2.0);
        let top = w.h > 0.0 && b.rect.y <= w.y + e;
        let bottom = w.h > 0.0 && b.rect.bottom() >= w.bottom() - e;
        if !b.rolls_up(self.edges && (top || bottom)) {
            return b.rect;
        }
        let h = b.look.title_h(self.header, self.title).min(b.rect.h);
        if bottom && !top {
            Rect::new(b.rect.x, b.rect.bottom() - h, b.rect.w, h)
        } else {
            Rect::new(b.rect.x, b.rect.y, b.rect.w, h)
        }
    }
}

/// Layout of one monitor topology (docs/ARCHITECTURE.md §8: one file per topology signature).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct MonitorLayout {
    pub boxes: Vec<BoxModel>,
    /// Loose items and their grid cells (primary monitor in Phase 1).
    pub loose: BTreeMap<ItemKey, Cell>,
    #[serde(default)]
    pub next_id: u32,
    /// Sorting rules, in order (the first match wins).
    #[serde(default)]
    pub rules: Vec<Rule>,
    /// Keep every icon that matches a rule in its tab, also after it is moved out by hand.
    #[serde(default)]
    pub keep_sorted: bool,
    /// Tab id that new icons matching no rule go to (`None`: where they appear).
    #[serde(default)]
    pub new_items_to: Option<u32>,
    /// Loose icons a box pushed aside, and the cell each came from: they go back there once no
    /// box covers it (until the user moves them).
    #[serde(default)]
    pub homes: BTreeMap<ItemKey, Cell>,
    /// Folder boxes: the order icons were dragged into (or sorted by), per folder (lowercase
    /// path). A folder without one is shown folders first, then by name.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub folder_orders: BTreeMap<String, Vec<ItemKey>>,
    /// Desktop pages, in order (empty: one unnamed page). The page shown is `page`: its boxes and
    /// icons are `boxes` / `loose` / `homes` above, the other pages' wait in `parked` (see
    /// `pages.rs`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pages: Vec<PageMeta>,
    #[serde(default)]
    pub page: u32,
    /// (Shared: the undo history's copies of the layout share the pages they did not change.)
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub parked: BTreeMap<u32, std::sync::Arc<PageContent>>,
    /// Several screens (`screens.rs`): the page each screen shows, for every screen but the one
    /// whose page is `page` (that one is shown there).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub shown: BTreeMap<String, u32>,
    /// The screens this layout has been shown on, by id: their sizes (for moving a screen's
    /// pages to another one while it is gone, and back).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub screens: BTreeMap<String, ScreenInfo>,
    /// Which boxes roll up (`RollCtx`), set by the app.
    #[serde(skip)]
    pub roll: RollCtx,
    /// The page shown's widgets (a clock, a calendar ...), bottom first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub widgets: Vec<Widget>,
    /// The widget sidebar: the same on every page.
    #[serde(default)]
    pub sidebar: Sidebar,
    /// Saved by a version whose boxes have Windows' look (0: before that, `windows_look`).
    #[serde(default, serialize_with = "saved_now")]
    pub look_v: SavedLook,
    /// The boxes' titles grew by this since the layout was saved: they are to get as much more
    /// height where there is room (`make_room_for_titles`).
    #[serde(skip)]
    pub titles_grew: Grew,
}

/// `MonitorLayout::titles_grew`: no difference between two layouts (undo, saving).
#[derive(Clone, Copy, Debug, Default)]
pub struct Grew(pub f32);

impl PartialEq for Grew {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

/// `MonitorLayout::look_v`: about the file, so no difference between two layouts either.
#[derive(Clone, Copy, Debug, Default, Deserialize)]
#[serde(transparent)]
pub struct SavedLook(pub u32);

impl PartialEq for SavedLook {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

fn saved_now<S: serde::Serializer>(_: &SavedLook, s: S) -> Result<S::Ok, S::Error> {
    s.serialize_u32(1)
}

impl MonitorLayout {
    /// A layout saved before boxes had Windows' look: what they had of their own of the title,
    /// tabs, corners and border goes, their colors stay.
    pub fn windows_look(&mut self) {
        if self.look_v.0 == 0 {
            let look = |b: &mut BoxModel| {
                for s in b.all_settings_mut() {
                    s.look = BoxLook::default();
                    s.style.windows_look();
                }
            };
            self.boxes.iter_mut().for_each(look);
            for p in self.parked.values_mut() {
                std::sync::Arc::make_mut(p).boxes.iter_mut().for_each(look);
            }
            self.titles_grew = Grew(TITLES_GREW);
        }
        self.look_v = SavedLook(1);
    }

    /// Titles got higher: each box as much, downward or else upward, where that covers no other
    /// box, widget or icon and stays on the screen (`work`), so that as many rows still fit.
    pub fn make_room_for_titles(&mut self, grid: &crate::geom::Grid, work: Rect) {
        let by = std::mem::take(&mut self.titles_grew).0;
        if by <= 0.0 {
            return;
        }
        let grow = |boxes: &mut Vec<BoxModel>, widgets: &[Widget], loose: &BTreeMap<ItemKey, Cell>| {
            for i in 0..boxes.len() {
                let old = boxes[i].rect;
                let hits = |r: &Rect, o: &Rect| r.intersects(o) && !old.intersects(o);
                let free = |r: &Rect| {
                    r.y >= work.y.min(old.y)
                        && r.bottom() <= work.bottom().max(old.bottom())
                        && !boxes.iter().enumerate().any(|(j, o)| j != i && hits(r, &o.rect))
                        && !widgets.iter().any(|w| hits(r, &w.rect))
                        && !loose.values().any(|c| hits(r, &grid.cell_rect(*c).inflate(-4.0)))
                };
                let (down, up) = (Rect { h: old.h + by, ..old }, Rect { y: old.y - by, h: old.h + by, ..old });
                let tries = if old.bottom() >= work.bottom() - 2.0 { [up, down] } else { [down, up] };
                if let Some(r) = tries.into_iter().find(free) {
                    boxes[i].rect = r;
                }
            }
        };
        grow(&mut self.boxes, &self.widgets, &self.loose);
        for p in self.parked.values_mut() {
            let p = std::sync::Arc::make_mut(p);
            grow(&mut p.boxes, &p.widgets, &p.loose);
        }
    }

    /// Widget `id`, on the page shown or in the sidebar.
    pub fn widget_mut(&mut self, id: u32) -> Option<&mut Widget> {
        self.widgets.iter_mut().chain(self.sidebar.widgets.iter_mut()).find(|w| w.id == id)
    }

    /// Widget `id` gone, from the page shown or the sidebar.
    pub fn remove_widget(&mut self, id: u32) -> Option<Widget> {
        if let Some(i) = self.widgets.iter().position(|w| w.id == id) {
            return Some(self.widgets.remove(i));
        }
        let i = self.sidebar.widgets.iter().position(|w| w.id == id)?;
        Some(self.sidebar.widgets.remove(i))
    }
}

/// A strip of glass at a screen's edge holding widgets, the same on every desktop page. Always
/// visible (boxes and icons kept clear of it), or rolled up to a handle at the edge, sliding out
/// over everything on the desktop when pointed at or clicked.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Sidebar {
    pub on: bool,
    /// The screen it is on, by id ("" or one not connected now: the main screen).
    pub screen: String,
    /// At the left edge (else the right).
    pub left: bool,
    /// Always visible (else rolled up).
    pub pinned: bool,
    /// Rolled up, it opens with a click on its handle (else when the handle is pointed at).
    pub click: bool,
    /// Its widgets, top to bottom. Their rects are where the app last laid them out.
    pub widgets: Vec<Widget>,
    /// How it looks (Settings › Widgets), as a widget's options: "bg" ("" like the boxes,
    /// "glass" its own), "color", "opacity", "blur", "radius", "shadow" ("off"). Missing: the
    /// default.
    pub look: BTreeMap<String, String>,
}

/// A widget on the desktop: a clock, calendar, weather, photo frame or stock prices. It lies on
/// the wallpaper under the boxes, and icons keep clear of it as they do of boxes. The app's
/// `widgets` module draws it and keeps `rect`'s size to what `size` makes for its kind.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Widget {
    pub id: u32,
    /// "clock", "calendar", "weather", "photos", "stocks", "notes", "todo", "system" or "media".
    pub kind: String,
    /// Where it is, in DIPs (as a box's rect).
    pub rect: Rect,
    /// "s", "m" or "l" ("" = the kind's usual size).
    pub size: String,
    /// The kind's options, by name ("" or missing: the default).
    pub opts: BTreeMap<String, String>,
    /// Stays where it is (no dragging).
    pub locked: bool,
}

impl Widget {
    pub fn stays_visible(&self) -> bool {
        self.opt("stayVisible") == "1"
    }

    /// Option `k`, or "" when not set.
    pub fn opt(&self, k: &str) -> &str {
        self.opts.get(k).map(|s| s.as_str()).unwrap_or("")
    }
}

/// A screen (monitor) as last seen: its size and work area in DIPs (from its top-left), its icon
/// grid and its name.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ScreenInfo {
    #[serde(deserialize_with = "crate::tidy::number")]
    pub w: f32,
    #[serde(deserialize_with = "crate::tidy::number")]
    pub h: f32,
    pub work: Rect,
    pub cols: i32,
    pub rows: i32,
    /// The monitor's own name ("DELL U2720Q"), or "" when Windows gives none.
    pub name: String,
    /// Its number in Windows' display settings order (1 = the first), for "Screen 2".
    pub n: u32,
}

/// A desktop page: its id and the name it was given ("" = none: "Page N" is shown).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PageMeta {
    pub id: u32,
    #[serde(default)]
    pub name: String,
    /// The screen it is on ("": the only one; see `screens.rs`).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub screen: String,
    /// The screen it belongs to while that one is gone (unplugged): it is shown on `screen` (the
    /// main one) meanwhile and goes back when it returns. "" = none.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub home: String,
}

/// A page not shown now: its boxes and loose icons (as `MonitorLayout`'s own).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PageContent {
    #[serde(default)]
    pub boxes: Vec<BoxModel>,
    #[serde(default)]
    pub loose: BTreeMap<ItemKey, Cell>,
    #[serde(default)]
    pub homes: BTreeMap<ItemKey, Cell>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub widgets: Vec<Widget>,
}

impl PageContent {
    /// Holds one of `keys` (loose, pushed aside or in a box).
    pub fn holds_any(&self, keys: &std::collections::HashSet<&ItemKey>) -> bool {
        self.loose.keys().chain(self.homes.keys()).any(|k| keys.contains(k)) || self.boxes.iter().flat_map(|b| &b.tabs).flat_map(|t| &t.items).any(|k| keys.contains(k))
    }

    /// Holds an item not in `keys` (loose, pushed aside or in a box that is not a folder's).
    pub fn holds_other_than(&self, keys: &std::collections::HashSet<&ItemKey>) -> bool {
        self.loose.keys().chain(self.homes.keys()).any(|k| !keys.contains(k)) || self.boxes.iter().filter(|b| !b.is_folder()).flat_map(|b| &b.tabs).flat_map(|t| &t.items).any(|k| !keys.contains(k))
    }
}

/// A sorting rule: icons matching the condition go into tab `target` (a tab id).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Rule {
    pub id: u32,
    pub enabled: bool,
    /// "type", "name", "link" (a shortcut's target), "ext", "age" or "size".
    pub kind: String,
    /// type: category id; name, link: "contains" | "starts" | "ends" | "is"; age: "newer" |
    /// "older" (days); size: "larger" | "smaller" (MB).
    pub op: String,
    /// name, link: text; ext: list like "pdf, docx"; age: days; size: MB.
    pub value: String,
    pub target: u32,
}

impl Default for Rule {
    fn default() -> Self {
        Rule {
            id: 0,
            enabled: true,
            kind: "type".into(),
            op: "documents".into(),
            value: String::new(),
            target: 0,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Layout {
    pub schema: u32,
    pub topology: String,
    pub monitor: MonitorLayout,
}

pub const LAYOUT_SCHEMA: u32 = 1;

fn is_usual<T: Default + PartialEq>(v: &T) -> bool {
    *v == T::default()
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub schema: u32,
    /// "Disable Deskboxes": the core restores native icons and exits; the watchdog does not restart it.
    pub enabled: bool,
    /// "pl", "en", or "" = follow Windows.
    pub language: String,
    pub default_style: BoxStyle,
    pub rollup: RollupSettings,
    pub tabs: TabSettings,
    pub privacy: PrivacySettings,
    pub extras: ExtrasSettings,
    /// View > Show desktop icons (ours: Explorer's own flag is how its icons stay hidden).
    pub show_icons: bool,
    /// How box titles look (all boxes).
    pub look: LookSettings,
    /// "Lock everything": no box moves, resizes or changes its icons or tabs, and desktop icons
    /// stay where they are.
    pub lock_all: bool,
    /// The Welcome tour in Settings was seen (Settings opens on it until then).
    pub welcomed: bool,
    /// Setup (round 35) was run or offered: a new install runs it once, and Settings' Home offers
    /// it once to someone who had Deskboxes before.
    pub setup_offered: bool,
    /// A–Z boxes: the letter bar and the letter tags.
    pub az: AzSettings,
    /// The desktop search field.
    pub search: SearchSettings,
    /// Icon tint and wallpaper blending defaults. Groups share a blending choice.
    pub icons: IconSettings,
    /// How icons pointed at and selected are marked.
    pub select: crate::select::SelectSettings,
    /// The rectangle dragged to select icons.
    pub band: crate::select::BandSettings,
    /// How the context menu Deskboxes draws looks (not Windows' classic menu).
    pub menu: crate::menulook::MenuLook,
    /// What a double-click on the bare desktop hides.
    pub hide: HideSettings,
    /// Saved layouts.
    pub saved: SavedSettings,
    /// Boxes above windows.
    pub above: AboveSettings,
    /// Updates from GitHub.
    pub update: UpdateSettings,
    /// Desktop pages.
    pub pages: PagesSettings,
    /// Tint widget glass with the accent color and light its edges.
    pub widget_accent_glass: bool,
    pub widget_match_boxes: bool,
    /// The icon beside a widget's name: "" as its text, "accent" Windows' accent color, "bg" from the
    /// widget's background, or "#RRGGBB". One widget's own: its option "iconcolor" ("text" there: as its text).
    pub widget_icons: String,
    /// Snapshot of the former shared defaults, taken once when upgrading.
    pub widget_defaults: Option<WidgetDefaults>,
    /// The style of the widgets that have none of their own: "" as Windows' own, "glass".
    pub widget_theme: String,
    /// How widgets of the style Glass look: "" clear (white on the glass, without color), "dark" or "light" (in color, on
    /// a plain ground), "auto" (dark or light as Windows).
    pub widget_tone: String,
    /// How boxes, widgets, the search field and the menus looked before they became glass (`deskstyle.rs`).
    #[serde(default, skip_serializing_if = "is_usual")]
    pub before_glass: crate::deskstyle::BeforeGlass,
    /// The calendar widgets' events and holidays.
    pub calendar: CalendarSettings,
    /// Where the weather and stock widgets get what they show.
    pub sources: SourceSettings,
    /// GitHub personal access token, encrypted for this Windows user by DPAPI.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub github_token: String,
    /// 1: boxes have Windows' look (0: settings from before that, `windows_look`).
    #[serde(default)]
    pub look_v: u32,
    /// The desktop's and its icons' menus are Explorer's classic ones (so Nilesoft Shell, if
    /// installed, draws them).
    pub explorer_menus: bool,
    /// The shortcut that opens what was copied lately ("" none): "alt+v", "ctrl+alt+v", …
    pub quick_paste: String,
    /// How long what was copied is kept on disk: "" 30 days, "1" or "7" days, "all" for good, "0" not at all
    /// (in memory until Deskboxes ends).
    pub clip_keep: String,
    /// Asked about `explorer_menus` already (setup, the one-time Nilesoft dialog, or Settings).
    pub explorer_menus_asked: bool,
    /// The daily usage ping (docs/PRIVACY.md): off unless the user turns it on.
    pub telemetry: TelemetrySettings,
    /// How the Settings window itself looks.
    pub window: WindowLook,
}

/// The Settings window's look (Settings › General › Appearance), as PowerToys has its app
/// theme: Windows' own unless changed.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WindowLook {
    /// "" Windows' (light or dark), "light", "dark".
    pub theme: String,
    /// "" Mica, "micaAlt", "acrylic".
    pub backdrop: String,
    /// "" Windows' accent color, or "#RRGGBB".
    pub accent: String,
    /// Its colors: "" Windows', "menus" the menus' (Settings › Look › Menus), or a color preset
    /// (`menulook::COLOR_PRESETS`).
    pub palette: String,
    /// The preset's accent, by name ("" = its own).
    pub palette_accent: String,
    /// "ctp-auto" while dark: "frappe", "macchiato" or "mocha" ("" = mocha).
    pub dark_flavor: String,
    /// Colors set by hand over the preset, by role (`WINDOW_ROLES`): "#RRGGBB".
    pub colors: BTreeMap<String, String>,
    /// An outline around the window, DIPs (0 = Windows' own edge).
    pub outline: f32,
    /// Its color: "" from the scheme (its outline color, else its accent), or "#RRGGBB".
    pub outline_color: String,
}

/// The window colors that can be set by hand (menu roles, "check" the accent; "card" the
/// window's own).
pub const WINDOW_ROLES: &[&str] = &["bg", "text", "subtext", "hover", "separator", "card", "check"];

impl WindowLook {
    /// Resolve automatic palettes the same way in Settings and every surface linked to it.
    pub fn dark(&self, system_dark: bool) -> bool {
        self.theme == "dark" || (self.theme != "light" && system_dark)
    }

    /// A change from Settings. False: nothing known by that key.
    pub fn apply(&mut self, key: &str, val: &serde_json::Value) -> bool {
        let v = val.as_str().unwrap_or("");
        match key {
            "theme" => self.theme = if matches!(v, "light" | "dark") { v.into() } else { String::new() },
            "backdrop" => self.backdrop = if matches!(v, "micaAlt" | "acrylic") { v.into() } else { String::new() },
            "accent" => {
                let hex = v.len() == 7 && v.starts_with('#') && v[1..].chars().all(|c| c.is_ascii_hexdigit());
                self.accent = if hex { v.to_ascii_uppercase() } else { String::new() };
            }
            "palette" => {
                let known = v == "menus" || (v != "windows" && crate::menulook::COLOR_PRESETS.contains(&v));
                self.palette = if known { v.into() } else { String::new() };
                self.colors.clear();
            }
            k if WINDOW_ROLES.contains(&k) => {
                let hex = v.len() == 7 && v.starts_with('#') && v[1..].chars().all(|c| c.is_ascii_hexdigit());
                if hex {
                    self.colors.insert(k.into(), v.to_ascii_uppercase());
                } else {
                    self.colors.remove(k);
                }
            }
            "paletteAccent" => self.palette_accent = v.into(),
            "darkFlavor" => self.dark_flavor = if crate::menulook::DARK_FLAVORS.contains(&v) { v.into() } else { String::new() },
            "outline" => self.outline = (val.as_f64().or_else(|| v.parse().ok()).filter(|x| x.is_finite()).unwrap_or(0.0) as f32).clamp(0.0, 4.0).round(),
            "outlineColor" => {
                let hex = v.len() == 7 && v.starts_with('#') && v[1..].chars().all(|c| c.is_ascii_hexdigit());
                self.outline_color = if hex { v.to_ascii_uppercase() } else { String::new() };
            }
            _ => return false,
        }
        true
    }

    /// The outline's color: set by hand, else the scheme's (`colors`), else this window's accent;
    /// "" for Windows' accent color.
    pub fn outline_rgb(&self, colors: Option<&crate::menulook::WindowColors>) -> String {
        if !self.outline_color.is_empty() {
            return self.outline_color.clone();
        }
        match colors {
            Some(c) if !c.border.is_empty() => c.border.clone(),
            _ => self.accent.clone(),
        }
    }

    /// The color preset as a menu look (palette, accent, flavor), or the menus' own look; None:
    /// Windows' colors.
    pub fn palette_look(&self, menus: &crate::menulook::MenuLook) -> Option<crate::menulook::MenuLook> {
        match self.palette.as_str() {
            "" | "windows" => None,
            "menus" => {
                let mut l = menus.clone();
                l.colors.extend(self.colors.clone());
                Some(l)
            }
            id => {
                let mut l = crate::menulook::MenuLook::default();
                l.set_palette(id);
                l.accent = self.palette_accent.clone();
                if !self.dark_flavor.is_empty() {
                    l.dark_flavor = self.dark_flavor.clone();
                }
                l.colors = self.colors.clone();
                Some(l)
            }
        }
    }
}

/// Settings › General › Usage ping. Consent is only ever the user's own choice: in setup, in the
/// one-time question, or in Settings.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TelemetrySettings {
    pub on: bool,
    /// Asked already (setup, the one-time question, or the switch in Settings): never asked again.
    pub asked: bool,
    /// The random install ID; only there while the ping is on.
    pub id: String,
    /// On because beta versions are (Settings › Updates: their condition, agreed to there), not
    /// turned on by the user: off again with them.
    pub beta: bool,
}

impl TelemetrySettings {
    /// The user's answer. Turning it on takes `new_id`; turning it off deletes the ID, so turning
    /// it on again starts with a new one. Returns whether anything changed.
    pub fn set(&mut self, on: bool, new_id: impl FnOnce() -> String) -> bool {
        let was = self.clone();
        self.asked = true;
        self.beta = false;
        if !on {
            self.on = false;
            self.id.clear();
        } else if !self.on || self.id.is_empty() {
            self.id = new_id();
            self.on = !self.id.is_empty();
        }
        *self != was
    }

    /// No ID without consent, and no consent without an ID (an edited or damaged settings file).
    pub fn tidy(&mut self) {
        if !self.on || self.id.is_empty() {
            self.on = false;
            self.id.clear();
            self.beta = false;
        }
    }

    /// Beta versions on or off (agreed to with their warning): the ping comes with them, and goes
    /// with them unless the user had turned it on. Returns whether anything changed.
    pub fn for_beta(&mut self, beta: bool, new_id: impl FnOnce() -> String) -> bool {
        let was = self.clone();
        if beta && !self.on {
            self.set(true, new_id);
            self.beta = self.on;
        } else if !beta && self.beta {
            self.set(false, String::new);
        }
        *self != was
    }
}

/// Settings › Widgets › Data sources: where the weather and stock widgets get what they show.
/// Nothing is asked of a stock source until one is chosen.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SourceSettings {
    /// "" = MSN (what Windows' taskbar shows), "openmeteo", "metno" = MET Norway, "custom" = an
    /// Open-Meteo server at `weather_url`.
    pub weather: String,
    pub weather_url: String,
    /// "" = none chosen, "twelvedata", "finnhub" or "yahoo".
    pub stocks: String,
    /// The user's own keys for the sources that need one (never exported).
    pub twelvedata_key: String,
    pub finnhub_key: String,
}

impl SourceSettings {
    /// The key the chosen stock source needs ("" for one that needs none).
    pub fn stocks_key(&self) -> &str {
        match self.stocks.as_str() {
            "twelvedata" => &self.twelvedata_key,
            "finnhub" => &self.finnhub_key,
            _ => "",
        }
    }

    /// Without the keys (an export).
    pub fn without_keys(&self) -> SourceSettings {
        SourceSettings { twelvedata_key: String::new(), finnhub_key: String::new(), ..self.clone() }
    }
}

/// The calendar widgets' events and holidays: one list for all of them, kept with the settings
/// so it stays whatever the screens' layouts are.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CalendarSettings {
    /// Whose public holidays: "" = the Windows region's, "PL", "US", or "none".
    pub holidays: String,
    pub events: Vec<CalEvent>,
}

/// An event in the calendar.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CalEvent {
    /// "YYYY-MM-DD".
    pub date: String,
    /// "HH:MM", or "" for the whole day.
    pub time: String,
    pub title: String,
    /// Every year on that day (a birthday).
    pub yearly: bool,
    /// Every "week" or "month" from that day on ("": not so).
    pub repeat: String,
}

impl CalEvent {
    /// Whether it is on day `z` (days since 1970). On the 31st of each month: on the last day of shorter ones.
    pub fn on(&self, z: i64) -> bool {
        let Some((y, m, d)) = crate::cal::parse_date(&self.date) else { return false };
        let start = crate::cal::days(y, m, d);
        if z == start {
            return true;
        }
        if z < start {
            return false;
        }
        let (zy, zm, zd) = crate::cal::date(z);
        match self.repeat.as_str() {
            "week" => (z - start) % 7 == 0,
            "month" => zd == d || (zd < d && crate::cal::date(z + 1).1 != zm),
            _ => self.yearly && zy > y && (zm, zd) == (m, d),
        }
    }
}

/// Settings › Desktop pages.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PagesSettings {
    /// Pages at all (off: one desktop; turning it off with several pages puts everything on one).
    pub enabled: bool,
    /// Alt+Left / Alt+Right, and Alt+wheel, on the desktop.
    pub alt_keys: bool,
    /// A touchpad's two-finger swipe left or right (its horizontal wheel).
    pub swipe: bool,
    /// Dragging the desktop with the middle button.
    pub middle_drag: bool,
    /// Dragging the desktop with both buttons held.
    pub both_drag: bool,
    /// Pulling the desktop from its left or right screen edge.
    pub edge_pull: bool,
    /// Icons or a box dragged to the screen's left or right edge and held there go to the page
    /// beside (a new one past the last).
    pub edge_drag: bool,
    /// Pages slide (off: a quick fade).
    pub animate: bool,
    /// A light bounce as a page settles.
    pub bounce: bool,
    /// The page's name at the top of the screen for a moment after a switch.
    pub show_name: bool,
    /// Where new desktop files appear: "current" (the page shown) or "first".
    pub new_files: String,
    /// A dialog says where a disconnected screen's boxes went (`screens.rs`).
    pub screen_notice: bool,
}

impl Default for PagesSettings {
    fn default() -> Self {
        PagesSettings {
            enabled: true,
            alt_keys: true,
            swipe: true,
            middle_drag: true,
            both_drag: true,
            edge_pull: true,
            edge_drag: true,
            animate: true,
            bounce: true,
            show_name: true,
            new_files: "current".into(),
            screen_notice: true,
        }
    }
}

/// Settings › General › Updates.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct UpdateSettings {
    /// Look for a new version once a day, download it, install it on the next start.
    pub auto: bool,
    /// Also take beta versions (GitHub pre-releases such as `0.2.0-beta.1`).
    pub beta: bool,
}

impl Default for UpdateSettings {
    fn default() -> Self {
        UpdateSettings { auto: true, beta: false }
    }
}

/// Settings › Boxes above windows.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AboveSettings {
    /// The shortcut that brings the boxes above the windows ("" = none): "win+shift+d", ...
    pub hotkey: String,
    /// The screen corner that does it when the pointer rests there ("" = none): tl, tr, bl, br.
    pub corner: String,
    /// The windows behind are dimmed a little.
    pub dim: bool,
    /// The widget sidebar comes up too (rolled up).
    pub sidebar: bool,
}

impl Default for AboveSettings {
    fn default() -> Self {
        AboveSettings {
            hotkey: "win+shift+d".into(),
            corner: String::new(),
            dim: true,
            sidebar: true,
        }
    }
}

/// Settings › Saved layouts. (Its "In the desktop menu" went with saved layouts' place in that
/// menu; an older file's `in_menu` is ignored.)
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SavedSettings {
    /// Export everything takes notes, to-dos and calendar events along.
    pub export_personal: bool,
}

impl Default for SavedSettings {
    fn default() -> Self {
        SavedSettings { export_personal: true }
    }
}

/// Settings › Hide on double-click. Older profiles only stored the master switch.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct HideSettings {
    pub double_click: bool,
    pub icons: bool,
    pub boxes: bool,
    pub widgets: bool,
    pub sidebar: bool,
    pub search: bool,
}

impl Default for HideSettings {
    fn default() -> Self {
        Self { double_click: false, icons: true, boxes: true, widgets: true, sidebar: true, search: true }
    }
}

impl HideSettings {
    pub fn enabled(&self) -> bool {
        self.double_click && (self.icons || self.boxes || self.widgets || self.sidebar || self.search)
    }

    pub fn hides_box(&self, b: &BoxModel) -> bool {
        self.boxes && !b.stays_visible()
    }

    pub fn hides_widget(&self, w: &Widget) -> bool {
        self.widgets && !w.stays_visible()
    }
}

#[test]
fn double_click_defaults_and_exceptions_survive_reload() {
    let mut profile: Settings = serde_json::from_str(r#"{"hide":{"double_click":true}}"#).unwrap();
    let h = &mut profile.hide;
    assert_eq!(*h, HideSettings { double_click: true, ..Default::default() });
    assert!(!HideSettings::default().enabled());
    assert!(h.enabled() && h.icons && h.boxes && h.widgets && h.sidebar && h.search);
    let mut layout = MonitorLayout::default();
    crate::layout::create_box(&mut layout, Rect::new(0.0, 0.0, 200.0, 200.0), "Apps", BoxStyle::default());
    let b = &mut layout.boxes[0];
    assert!(h.hides_box(b));
    b.set_stay_visible(0, true);
    assert!(!h.hides_box(b));
    b.set_stay_visible(0, false);
    h.boxes = false;
    assert!(!h.hides_box(b));
    let mut w = Widget::default();
    assert!(h.hides_widget(&w));
    w.opts.insert("stayVisible".into(), "1".into());
    let saved: Widget = serde_json::from_str(&serde_json::to_string(&w).unwrap()).unwrap();
    assert!(!h.hides_widget(&saved));
    h.widgets = false;
    h.sidebar = false;
    assert!(!h.hides_widget(&Widget::default()));
    let mut restored: Settings = serde_json::from_str(&serde_json::to_string(&profile).unwrap()).unwrap();
    assert_eq!(restored.hide, profile.hide);
    restored.hide.icons = false;
    restored.hide.boxes = false;
    restored.hide.search = false;
    assert!(!restored.hide.enabled());
}

#[test]
fn widget_accent_glass_is_opt_in() {
    let mut settings: Settings = serde_json::from_str("{}").unwrap();
    assert!(!settings.widget_accent_glass);
    settings.widget_accent_glass = true;
    let saved = serde_json::to_string(&settings).unwrap();
    assert!(serde_json::from_str::<Settings>(&saved).unwrap().widget_accent_glass);
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            schema: 1,
            enabled: true,
            language: String::new(),
            default_style: BoxStyle::default(),
            rollup: RollupSettings::default(),
            tabs: TabSettings::default(),
            privacy: PrivacySettings::default(),
            extras: ExtrasSettings::default(),
            show_icons: true,
            look: LookSettings::default(),
            lock_all: false,
            welcomed: false,
            setup_offered: false,
            explorer_menus: false,
            quick_paste: String::new(),
            clip_keep: String::new(),
            explorer_menus_asked: false,
            telemetry: TelemetrySettings::default(),
            window: WindowLook::default(),
            az: AzSettings::default(),
            search: SearchSettings::default(),
            icons: IconSettings::default(),
            select: Default::default(),
            band: Default::default(),
            menu: Default::default(),
            hide: HideSettings::default(),
            saved: SavedSettings::default(),
            above: AboveSettings::default(),
            update: UpdateSettings::default(),
            pages: PagesSettings::default(),
            widget_accent_glass: false,
            widget_match_boxes: false,
            widget_icons: String::new(),
            widget_defaults: None,
            widget_theme: String::new(),
            widget_tone: String::new(),
            before_glass: Default::default(),
            calendar: CalendarSettings::default(),
            sources: SourceSettings::default(),
            github_token: String::new(),
            look_v: 1,
        }
    }
}

/// How an A–Z box shows its letters (Settings › A–Z index).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AzSettings {
    /// A row of the box's first letters under its title: the one you are at is marked; click
    /// one (or drag along the row) to jump there.
    pub letter_bar: bool,
    /// The first icon of each letter has the letter beside it.
    pub letter_tags: bool,
}

impl Default for AzSettings {
    fn default() -> Self {
        AzSettings { letter_bar: true, letter_tags: true }
    }
}

/// How icons are drawn (Settings › Look › Icons).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct IconSettings {
    /// Tint of the icons in boxes: "" = none, "box" = each box's color, or "#RRGGBB".
    pub tint: String,
    /// How strongly icons take the tint, 0..1.
    pub tint_strength: f32,
    /// Icons in boxes blend into the wallpaper: they take the colors under them and fade, and
    /// come back when the pointer is on the box.
    pub blend: bool,
    /// How far they blend in, 0..1.
    pub blend_strength: f32,
    /// The tint and the blending apply to desktop icons outside boxes too.
    pub desktop: bool,
    /// Blending boxes also fade their background and title.
    pub blend_boxes: bool,
    /// Pointing at a box brings it back in full color.
    pub full_on_hover: bool,
    /// Everything comes back in full color while the desktop is in use (it has the keyboard
    /// focus: after a click on it, until another window is used).
    pub full_when_active: bool,
    /// Version of the icon look: 2 = phone-style tint (an older file's strength is raised to
    /// full on load, the old 70% left the icons' own colors showing).
    #[serde(default)]
    pub fx_v: u32,
}

impl Default for IconSettings {
    fn default() -> Self {
        IconSettings {
            tint: String::new(),
            tint_strength: 1.0,
            blend: false,
            blend_strength: 0.8,
            desktop: false,
            blend_boxes: true,
            full_on_hover: true,
            full_when_active: false,
            fx_v: 2,
        }
    }
}

/// The desktop search field (Settings › Search).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SearchSettings {
    /// The field is always on the desktop (off: it shows only while searching, from Ctrl+F or
    /// typing).
    pub field: bool,
    /// Typing on the desktop starts a search.
    pub type_to_search: bool,
    /// The field opens into a list of what was found (with type filters and box actions).
    pub results: bool,
    /// The list offers "Hide the others" (icons that don't match vanish, the matches in each
    /// box close up).
    pub hide_toggle: bool,
    /// "Hide the others" is on (kept from one search to the next).
    pub hide: bool,
    /// Where the field is: "bottom" or "top" of the screen (until it is dragged elsewhere).
    pub position: String,
    /// Where the field was dragged to: its middle, as fractions of the screen's work area (None:
    /// `position`).
    pub at: Option<[f32; 2]>,
    /// Its width at rest, DIPs (0: the usual).
    pub width: f32,
    /// At rest it is only a round magnifier (it opens on a click or typing).
    pub collapsed: bool,
    /// Keep the field in place and at its current width.
    pub locked: bool,
    /// How the field and its list look and behave (Settings › Search › Look), as the widget
    /// sidebar's look: a value by key, none for the default (`SEARCH_LOOK_KEYS`).
    pub look: BTreeMap<String, String>,
}

/// The keys of `SearchSettings::look`:
/// - "style": "" as Windows' search boxes, "classic" as it was until 0.3.0 beta 4: round, the
///   magnifier in front; "glass": what is found on one sheet with the field;
/// - "scheme": "" Windows' colors, "window" the Settings window's, "menus" the menus', or a color
///   preset's id; "schemeAccent" its accent's name;
/// - "material": `Surface`'s name; without one Mica, or Custom where "opacity" or "blur" is set;
/// - of Mica, Acrylic and Glass: "clear" how much they let through (0–1);
/// - of Custom: "opacity" its background (0.3–1), "rest" how much it shows at rest (0.2–1), "blur" "off",
///   "radius" its corners in DIPs (4, as Windows' text boxes; 20 makes a pill), "shadow" "off";
/// - "outline": "" faint, "none", "accent", "white", "black", "custom" ("outlineColor"),
///   "outlineW" its width;
/// - "size": "s", "m" (default), "l";
///   "hint" "on" (Ctrl+F shown in it).
pub const SEARCH_LOOK_KEYS: &[&str] =
    &["style", "scheme", "schemeAccent", "material", "clear", "opacity", "rest", "blur", "radius", "shadow", "outline", "outlineColor", "outlineW", "size", "hint"];

/// The most its corners can be rounded: a pill at every size.
pub const SEARCH_RADIUS_MAX: f32 = 20.0;

impl SearchSettings {
    pub fn position_locked(&self, lock_all: bool) -> bool {
        self.locked || lock_all
    }

    /// What it is made of: Mica, as everything here is until it is changed, unless its
    /// transparency or blur was set before there was a choice (0.3.0 beta 4).
    pub fn surface(&self) -> Surface {
        Surface::named(self.look("material")).unwrap_or(if self.look("opacity").is_empty() && self.look("blur").is_empty() { Surface::Mica } else { Surface::Custom })
    }

    /// Its corners until 0.3.0 beta 4 were a part of its height ("round", 0 to 1): the same in DIPs.
    /// (Never set, it was a pill: it is a text box of Windows' now.)
    pub fn windows_look(&mut self) {
        let Some(part) = self.look.remove("round").and_then(|v| v.parse::<f32>().ok()).filter(|v| v.is_finite()) else { return };
        let half = match self.look("size") {
            "s" => 15.0,
            "l" => 21.0,
            _ => 17.0,
        };
        self.look.entry("radius".into()).or_insert_with(|| (half * part.clamp(0.12, 1.0)).round().min(SEARCH_RADIUS_MAX).to_string());
    }

    /// A look setting, or "" when it is the default.
    pub fn look(&self, k: &str) -> &str {
        self.look.get(k).map(|s| s.as_str()).unwrap_or("")
    }

    /// A number of the look, kept within `lo`–`hi`, or `def`.
    pub fn look_num(&self, k: &str, def: f32, lo: f32, hi: f32) -> f32 {
        self.look.get(k).and_then(|v| v.parse::<f32>().ok()).filter(|v| v.is_finite()).map(|v| v.clamp(lo, hi)).unwrap_or(def)
    }

    /// A change of the look from Settings: a value, or "" (null, false) for the default. False:
    /// no such key.
    pub fn set_look(&mut self, k: &str, v: &serde_json::Value) -> bool {
        if !SEARCH_LOOK_KEYS.contains(&k) {
            return false;
        }
        let v = match v {
            serde_json::Value::String(s) => s.clone(),
            serde_json::Value::Number(n) => n.to_string(),
            serde_json::Value::Bool(b) => match (k, *b) {
                ("hint", true) => "on".into(),
                (_, true) | ("hint", false) => String::new(),
                _ => "off".into(),
            },
            _ => String::new(),
        };
        // (A new scheme starts with its own accent.)
        if k == "scheme" {
            self.look.remove("schemeAccent");
        }
        // (Each material starts as clear as it is.)
        if k == "material" {
            self.look.remove("clear");
        }
        if v.is_empty() {
            self.look.remove(k);
        } else {
            self.look.insert(k.into(), v);
        }
        true
    }
}

impl Default for SearchSettings {
    fn default() -> Self {
        SearchSettings {
            field: true,
            type_to_search: true,
            results: true,
            hide_toggle: true,
            hide: false,
            position: "bottom".into(),
            at: None,
            width: 0.0,
            collapsed: false,
            locked: false,
            look: BTreeMap::new(),
        }
    }
}

#[cfg(test)]
mod search_settings_tests {
    use super::*;

    #[test]
    fn search_position_lock_defaults_off_and_combines_with_lock_all() {
        let mut search: SearchSettings = serde_json::from_str("{}").unwrap();
        assert!(!search.position_locked(false));
        assert!(search.position_locked(true));
        assert_eq!(search.surface(), Surface::Mica);

        search.locked = true;
        let restored: SearchSettings = serde_json::from_value(serde_json::to_value(search).unwrap()).unwrap();
        assert!(restored.position_locked(false));
        assert!(restored.position_locked(true));
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TitleBarStyle {
    /// As in Windows' own apps: the title on the box's material, what is in the box on a page a
    /// little lighter under it, and the open tab a part of that page.
    Page,
    Band,
    Solid,
    /// Older settings with a title divider keep their transparent background.
    #[serde(other)]
    Clear,
}

/// How box titles look.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LookSettings {
    /// Source of the original palette, even after the surface is fine-tuned.
    pub base_preset: String,
    pub title_bar: TitleBarStyle,
    /// How dark the band is, 0..1 ("band").
    pub band: f32,
    /// "center" or "left" (a box with one title; tabs always start at the left).
    pub align: String,
    /// Title text size in DIPs; the title bar's height follows it (`title_height`).
    pub title_size: f32,
    /// A lower title bar.
    pub compact: bool,
    /// Corner radius in DIPs.
    pub radius: f32,
    /// Box titles show only while the pointer is on the box (rolled-up boxes always show theirs).
    pub titles_on_hover: bool,
    /// Scroll bars show only while the pointer is on the box.
    pub scroll_on_hover: bool,
    /// Title font family ("" = Windows' icon font, as the desktop's labels).
    pub title_font: String,
    /// Weight of the box titles (and the open tab): "light", "normal", "semibold", "bold".
    pub title_weight: String,
    /// The box's outline: "" (a faint line, as before), "none", "accent", "box" (the box's color),
    /// "white", "black".
    pub outline: String,
    /// Outline width in DIPs.
    pub outline_w: f32,
    /// Roll-up and menu buttons in a box's title while the pointer is on it.
    pub title_buttons: bool,
    /// The title's buttons (+, search, and those above) stay in an open box's title, not only
    /// while the pointer is on it: its tabs never move to make room.
    pub buttons_always: bool,
}

impl Default for LookSettings {
    fn default() -> Self {
        LookSettings {
            base_preset: "mica".into(),
            title_bar: TitleBarStyle::Page,
            band: 0.22,
            align: "left".into(),
            title_size: 12.0,
            compact: false,
            radius: 8.0,
            titles_on_hover: false,
            scroll_on_hover: false,
            title_font: String::new(),
            title_weight: "semibold".into(),
            outline: String::new(),
            outline_w: 1.0,
            title_buttons: false,
            buttons_always: true,
        }
    }
}

/// What a box's or a widget's glass is made of: one of Windows' two materials, Glass,
/// or the user's own transparency and blur.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Surface {
    Mica,
    Acrylic,
    Liquid,
    Custom,
}

impl Surface {
    pub fn named(name: &str) -> Option<Surface> {
        [Surface::Mica, Surface::Acrylic, Surface::Liquid, Surface::Custom].into_iter().find(|s| s.name() == name)
    }

    pub fn name(self) -> &'static str {
        match self {
            Surface::Mica => "mica",
            Surface::Acrylic => "acrylic",
            Surface::Liquid => "liquid",
            Surface::Custom => "custom",
        }
    }

    /// How much of the wallpaper it lets through until that is chosen (`Material::usual` in render).
    pub fn usual_clear(self) -> f32 {
        match self {
            Surface::Mica | Surface::Liquid => 0.5,
            Surface::Acrylic => 0.65,
            Surface::Custom => 0.0,
        }
    }

    /// The material slider's explicit value, or None to reset. For Mica the automatic
    /// Windows recipe is distinct from every manual percentage (including 50%).
    pub fn chosen_clear(self, value: Option<f64>) -> Option<f32> {
        value.map(|v| v.clamp(0.0, 1.0) as f32).filter(|v| self == Surface::Mica || (v - self.usual_clear()).abs() > 0.004)
    }

    /// Of glass saved before 0.3.0 beta 3, which knew the materials only as an opacity and a blur.
    pub fn of_glass(opacity: f32, blur: f32) -> Surface {
        Surface::named(material_of(opacity, blur)).unwrap_or(Surface::Custom)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WidgetDefaults {
    pub style: BoxStyle,
    pub radius: f32,
    /// `Surface`'s name ("": not chosen yet).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub surface: String,
}

impl WidgetDefaults {
    /// (Not chosen, and the glass as it came: Mica, which it is on a new installation.)
    fn surface(&self) -> Surface {
        Surface::named(&self.surface).unwrap_or_else(|| {
            let st = &self.style;
            if (st.opacity, st.blur, st.material) == (GLASS.0, GLASS.1, Material::Mica) { Surface::Mica } else { Surface::of_glass(st.opacity, st.blur) }
        })
    }
}

impl BoxStyle {
    /// The glass boxes came with until 0.3.0 beta 4 becomes Windows' Mica. A glass or a color
    /// someone chose stays.
    fn windows_look(&mut self) {
        if !self.own_glass && self.color.is_none() && (self.opacity - GLASS.0).abs() < 0.005 && (self.blur - GLASS.1).abs() < 0.5 {
            (self.opacity, self.blur) = MICA;
        }
    }
}

impl Settings {
    /// Settings from before boxes had Windows' look: title, tabs, corners and border become
    /// Windows', colors and the title's font stay.
    pub fn windows_look(&mut self) {
        self.search.windows_look();
        if self.look_v >= 1 {
            return;
        }
        self.look_v = 1;
        let old = std::mem::take(&mut self.look);
        self.look = LookSettings {
            base_preset: if old.base_preset == "classic" { "mica".into() } else { old.base_preset },
            band: old.band,
            title_font: old.title_font,
            titles_on_hover: old.titles_on_hover,
            scroll_on_hover: old.scroll_on_hover,
            title_buttons: old.title_buttons,
            buttons_always: old.buttons_always,
            ..LookSettings::default()
        };
        self.tabs.style = if self.tabs.style == "underline" { "underline" } else { "windows" }.into();
        self.default_style.windows_look();
    }

    pub fn init_widget_defaults(&mut self) {
        if self.widget_defaults.is_none() {
            self.widget_defaults = Some(WidgetDefaults { style: self.default_style.clone(), radius: self.look.radius, surface: String::new() });
            // Recognize the original Paper and Night colors on existing installations.
            if self.default_style.title_color.is_none() {
                match self.default_style.color.map(|c| (c.r, c.g, c.b)) {
                    Some((0xF7, 0xF1, 0xE5)) => self.look.base_preset = "paper".into(),
                    Some((0x20, 0x25, 0x2D)) => self.look.base_preset = "night".into(),
                    _ => {}
                }
            }
        }
    }

    pub fn widget_style(&self) -> &BoxStyle {
        match &self.widget_defaults {
            Some(d) if !self.widget_match_boxes => &d.style,
            _ => &self.default_style,
        }
    }

    /// The shared widget material. Keep the saved choice intact for the default style.
    pub fn widget_surface(&self) -> Surface {
        if self.widget_theme == "glass" {
            return Surface::Liquid;
        }
        match &self.widget_defaults {
            Some(d) if !self.widget_match_boxes => d.surface(),
            _ => self.default_style.surface(),
        }
    }

    pub fn widget_radius(&self) -> f32 {
        match &self.widget_defaults {
            Some(d) if !self.widget_match_boxes => d.radius,
            _ => self.look.radius,
        }
    }

    pub fn use_original_palette(&mut self) {
        self.default_style.color = self.look.original_color();
        self.default_style.title_color = None;
        self.default_style.tab_accent = None;
    }

    /// A surface choice never changes tab style, font, alignment or a chosen palette.
    pub fn apply_box_preset(&mut self, p: &LookPreset) {
        let original = self.uses_original_palette();
        self.look.base_preset = p.id.into();
        self.look.title_bar = p.title_bar;
        self.look.band = p.band;
        self.look.radius = p.radius;
        self.look.outline = p.outline.into();
        self.look.outline_w = p.outline_w;
        self.default_style.material = if p.blur > 0.0 { Material::Mica } else { Material::Plain };
        self.default_style.opacity = p.opacity;
        self.default_style.blur = p.blur;
        self.default_style.own_glass = false;
        self.default_style.clear = None;
        if original {
            self.use_original_palette();
        }
    }

    pub fn uses_original_palette(&self) -> bool {
        self.default_style.color == self.look.original_color() && self.default_style.title_color.is_none()
    }
}

pub struct LookPreset {
    pub id: &'static str,
    pub title_bar: TitleBarStyle,
    pub band: f32,
    pub radius: f32,
    pub outline: &'static str,
    pub outline_w: f32,
    pub color: Option<(u8, u8, u8)>,
    pub opacity: f32,
    pub blur: f32,
}

/// The materials as they are saved, as an (opacity, blur) of our glass. Before 0.3.0 beta 3 Windows' two
/// were only that; it is still what older versions, and a box as it blends into the wallpaper, draw in
/// their place.
pub const MICA: (f32, f32) = (0.80, 80.0);
pub const ACRYLIC: (f32, f32) = (0.30, 30.0);
pub const LIQUID: (f32, f32) = (0.22, 18.0);
/// The glass boxes came with until 0.3.0 beta 4, and what "Custom" starts from.
pub const GLASS: (f32, f32) = (0.60, 60.0);

/// The material an opacity and a blur make ("" = the user's own mix).
pub fn material_of(opacity: f32, blur: f32) -> &'static str {
    let is = |m: (f32, f32)| (opacity - m.0).abs() < 0.005 && (blur - m.1).abs() < 0.5;
    if is(MICA) {
        "mica"
    } else if is(ACRYLIC) {
        "acrylic"
    } else if is(LIQUID) {
        "liquid"
    } else {
        ""
    }
}

/// A material's (opacity, blur) by its name.
pub fn material(name: &str) -> Option<(f32, f32)> {
    match name {
        "mica" => Some(MICA),
        "acrylic" => Some(ACRYLIC),
        "liquid" => Some(LIQUID),
        _ => None,
    }
}

// Even the denser tints need a blurred backdrop when a box blends into the wallpaper.
pub const LOOK_PRESETS: &[LookPreset] = &[
    LookPreset { id: "mica", title_bar: TitleBarStyle::Page, band: 0.22, radius: 8.0, outline: "", outline_w: 1.0, color: None, opacity: MICA.0, blur: MICA.1 },
    LookPreset { id: "acrylic", title_bar: TitleBarStyle::Page, band: 0.22, radius: 8.0, outline: "", outline_w: 1.0, color: None, opacity: ACRYLIC.0, blur: ACRYLIC.1 },
    LookPreset { id: "liquid", title_bar: TitleBarStyle::Page, band: 0.22, radius: crate::deskstyle::GLASS_RADIUS, outline: "", outline_w: 1.0, color: None, opacity: LIQUID.0, blur: LIQUID.1 },
    LookPreset { id: "classic", title_bar: TitleBarStyle::Page, band: 0.22, radius: 8.0, outline: "", outline_w: 1.0, color: None, opacity: 0.60, blur: 60.0 },
    LookPreset { id: "frosted", title_bar: TitleBarStyle::Page, band: 0.22, radius: 8.0, outline: "", outline_w: 1.0, color: None, opacity: 0.45, blur: 45.0 },
    LookPreset { id: "ink", title_bar: TitleBarStyle::Page, band: 0.22, radius: 8.0, outline: "", outline_w: 1.0, color: Some((0x15, 0x16, 0x1B)), opacity: 0.95, blur: 60.0 },
    LookPreset { id: "paper", title_bar: TitleBarStyle::Page, band: 0.22, radius: 8.0, outline: "", outline_w: 1.0, color: Some((0xF7, 0xF1, 0xE5)), opacity: 0.95, blur: 60.0 },
];

impl LookSettings {
    pub fn original_color(&self) -> Option<Rgba> {
        let color = if self.base_preset == "night" {
            Some((0x20, 0x25, 0x2D))
        } else {
            LOOK_PRESETS.iter().find(|p| p.id == self.base_preset).and_then(|p| p.color)
        };
        color.map(|(r, g, b)| Rgba { r, g, b, a: 255 })
    }

    pub fn preset(&self, style: &BoxStyle) -> Option<&'static str> {
        let near = |a: f32, b: f32| (a - b).abs() < 0.005;
        // (Two that differ only in their color: the one it was made from.)
        let base = LOOK_PRESETS.iter().filter(|p| p.id == self.base_preset);
        base.chain(LOOK_PRESETS).find(|p| {
            p.title_bar == self.title_bar
                && (p.title_bar != TitleBarStyle::Band || near(p.band, self.band))
                && near(p.radius, self.radius)
                && p.outline == self.outline
                && (p.outline == "none" || near(p.outline_w, self.outline_w))
                && near(p.opacity, style.opacity)
                && near(p.blur, style.blur)
                && !style.own_glass
                && style.clear.is_none()
        }).map(|p| p.id)
    }
}

/// Rolling boxes up to their title bar.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RollupSettings {
    /// Boxes docked at a screen edge roll up while the pointer is away.
    pub edges: bool,
    /// How a rolled-up box opens: "hover", "delay" (hover a moment) or "click" (its title).
    pub reveal: String,
    /// Double-clicking a title rolls the box up / down.
    pub double_click: bool,
}

impl Default for RollupSettings {
    fn default() -> Self {
        RollupSettings {
            edges: true,
            reveal: "hover".into(),
            double_click: true,
        }
    }
}

/// Privacy mode: icons drawn as blank outlines and names as dashes, for sharing the screen.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PrivacySettings {
    /// Its entry in the desktop menu (Deskboxes › Privacy mode). Before 0.2.0 beta 5 this was
    /// `allowed`, which also kept privacy mode off: off there, it stays off until turned on.
    #[serde(alias = "allowed")]
    pub in_menu: bool,
    /// Privacy mode is on (Settings › Privacy mode, Home, or the desktop menu).
    pub on: bool,
    /// What it hides: icons and their names (and the letter index, details, tooltips)...
    pub names: bool,
    /// ...box and tab titles...
    pub titles: bool,
    /// ...the weather widget's place...
    pub place: bool,
    /// ...and what widgets of these kinds show (of `PRIVATE_KINDS`).
    pub widgets: Vec<String>,
    /// It fades in and out quickly (and only when Windows animates).
    pub fade: bool,
}

/// The widget kinds privacy mode can hide, as Settings › Privacy mode lists them.
pub const PRIVATE_KINDS: [&str; 11] = ["notes", "todo", "calendar", "photos", "stocks", "ai", "github", "screentime", "clipboard", "media", "bluetooth"];

impl Default for PrivacySettings {
    fn default() -> Self {
        PrivacySettings {
            in_menu: true,
            on: false,
            names: true,
            titles: true,
            place: true,
            widgets: PRIVATE_KINDS.iter().filter(|k| **k != "media").map(|k| k.to_string()).collect(),
            fade: true,
        }
    }
}

impl PrivacySettings {
    /// Whether it hides what widgets of `kind` show.
    pub fn hides_kind(&self, kind: &str) -> bool {
        self.widgets.iter().any(|k| k == kind)
    }
}

/// When the desktop should open a context menu for a right click.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RightClick {
    Press,
    Release,
    #[default]
    #[serde(other)]
    Auto,
}

impl RightClick {
    pub fn opens_on_press(self, can_drag: bool) -> bool {
        match self {
            Self::Auto => !can_drag,
            Self::Press => true,
            Self::Release => false,
        }
    }
}

/// General mouse controls and appearance preferences.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ExtrasSettings {
    /// Boxes scroll smoothly (wheel, letter index, search) instead of a row at once.
    pub smooth_scroll: bool,
    /// What is moved snaps to lines, and sizes go by steps (Shift held: not then).
    pub snap: bool,
    /// Dragging several icons shows how many next to the pointer.
    pub drag_count: bool,
    /// Ctrl + mouse wheel makes the icons bigger or smaller (as on Explorer's desktop).
    pub ctrl_wheel_size: bool,
    /// Space shows a preview of the selected icon.
    pub peek: bool,
    pub right_click: RightClick,
}

impl Default for ExtrasSettings {
    fn default() -> Self {
        ExtrasSettings { smooth_scroll: true, snap: true, drag_count: true, ctrl_wheel_size: true, peek: true, right_click: RightClick::Auto }
    }
}

#[cfg(test)]
mod right_click_tests {
    use super::*;

    #[test]
    fn old_profiles_preserve_dragging_and_open_fixed_targets_on_press() {
        for json in ["{}", r#"{"extras":{"ctrl_wheel_size":false}}"#] {
            let mode = serde_json::from_str::<Settings>(json).unwrap().extras.right_click;
            assert_eq!(mode, RightClick::Auto);
            assert!(mode.opens_on_press(false));
            assert!(!mode.opens_on_press(true));
        }
    }

    #[test]
    fn explicit_choices_apply_to_every_target_and_round_trip() {
        for (mode, press) in [(RightClick::Press, true), (RightClick::Release, false)] {
            let extras = ExtrasSettings { right_click: mode, ..Default::default() };
            let saved = serde_json::to_value(extras).unwrap();
            assert_eq!(saved["right_click"], if press { "press" } else { "release" });
            let restored = serde_json::from_value::<ExtrasSettings>(saved).unwrap();
            for can_drag in [true, false] {
                assert_eq!(restored.right_click.opens_on_press(can_drag), press);
            }
        }
    }
}

/// How round a box's corners can be.
pub const BOX_RADIUS_MAX: f32 = 24.0;

/// Tabs in box titles.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TabSettings {
    /// "windows" (as WinUI's TabView: the open tab is a part of the page) or "underline" (as its
    /// SelectorBar: a short line under it) or "glass" (a pill in a channel).
    pub style: String,
    /// The tabs share the whole title, instead of being as wide as their names.
    pub fill: bool,
    /// As `fill`, for the style "glass": its channel goes from side to side, unless it is turned off.
    pub fill_glass: bool,
    /// Pointing at a tab for a moment opens it.
    pub hover_switch: bool,
    /// A box dropped by its title onto another box's title becomes a tab there.
    pub combine: bool,
}

impl TabSettings {
    /// Whether tabs in the style `style` share the whole title.
    pub fn fills(&self, style: &str) -> bool {
        if style == "glass" { self.fill_glass } else { self.fill }
    }
}

impl Default for TabSettings {
    fn default() -> Self {
        TabSettings {
            style: "windows".into(),
            fill: false,
            fill_glass: true,
            hover_switch: false,
            combine: true,
        }
    }
}

#[cfg(test)]
mod beta_ping_tests {
    use super::*;

    #[test]
    fn the_ping_comes_and_goes_with_betas_unless_the_user_turned_it_on() {
        let mut t = TelemetrySettings::default();
        assert!(t.for_beta(true, || "id1".into()));
        assert!(t.on && t.beta && t.asked && t.id == "id1");
        assert!(t.for_beta(false, || "x".into()));
        assert!(!t.on && !t.beta && t.id.is_empty());
        // The user's own: kept when betas go.
        t.set(true, || "id2".into());
        assert!(!t.for_beta(true, || "x".into()));
        assert!(!t.for_beta(false, || "x".into()));
        assert!(t.on && !t.beta && t.id == "id2");
    }
}

#[cfg(test)]
mod look_preset_tests {
    use super::*;

    #[test]
    fn blended_boxes_show_full_color_on_hover_by_default() {
        let old: Settings = serde_json::from_str(r#"{"icons":{"blend":true}}"#).unwrap();
        for icons in [Settings::default().icons, old.icons] {
            assert!(icons.full_on_hover);
            assert!(!icons.full_when_active);
        }
        let saved: Settings = serde_json::from_str(r#"{"icons":{"full_when_active":true}}"#).unwrap();
        assert!(saved.icons.full_when_active);
    }

    #[test]
    fn box_styles_keep_tabs_typography_and_palette_independent() {
        let mut s = Settings::default();
        assert_eq!(s.look.preset(&s.default_style), Some("mica"));
        s.tabs.style = "underline".into();
        s.look.title_font = "Georgia".into();
        s.look.align = "center".into();
        let tint = Some(Rgba { r: 30, g: 30, b: 46, a: 255 });
        s.default_style.color = tint;
        s.default_style.title_color = tint;
        s.default_style.tab_accent = tint;
        for p in LOOK_PRESETS {
            s.apply_box_preset(p);
            assert_eq!(s.look.preset(&s.default_style), Some(p.id));
            assert_eq!(s.tabs.style, "underline");
            assert_eq!(s.look.title_font, "Georgia");
            assert_eq!(s.look.align, "center");
            assert_eq!(s.default_style.color, tint);
            assert_eq!(s.default_style.title_color, tint);
            assert_eq!(s.default_style.tab_accent, tint);
        }
        assert_eq!(material_of(MICA.0, MICA.1), "mica");
        assert_eq!(material(material_of(ACRYLIC.0, ACRYLIC.1)), Some(ACRYLIC));
        assert_eq!(material(material_of(LIQUID.0, LIQUID.1)), Some(LIQUID));
        assert_eq!(material_of(GLASS.0, GLASS.1), "");
        assert_eq!(material_of(BoxStyle::default().opacity, BoxStyle::default().blur), "mica");
        s.use_original_palette();
        assert_eq!(s.default_style.color.unwrap().r, 0xF7);
        s.apply_box_preset(&LOOK_PRESETS[0]);
        assert_eq!(s.default_style, BoxStyle::default());
        s.look.radius += 3.0;
        assert_eq!(s.look.preset(&s.default_style), None);
    }

    #[test]
    fn widgets_are_mica_until_their_glass_is_changed() {
        let mut s = Settings::default();
        s.init_widget_defaults();
        assert_eq!(s.widget_surface(), Surface::Mica);
        let d = |s: &mut Settings, f: &dyn Fn(&mut WidgetDefaults)| f(s.widget_defaults.as_mut().unwrap());
        // Glass of one's own from before stays; the two that were only numbers are real now.
        d(&mut s, &|d| d.style.opacity = 0.75);
        assert_eq!(s.widget_surface(), Surface::Custom);
        d(&mut s, &|d| (d.style.opacity, d.style.blur) = ACRYLIC);
        assert_eq!(s.widget_surface(), Surface::Acrylic);
        s.widget_theme = "glass".into();
        assert_eq!(s.widget_surface(), Surface::Liquid);
        s.widget_theme.clear();
        assert_eq!(s.widget_surface(), Surface::Acrylic);
        // Chosen: that, whatever the numbers.
        d(&mut s, &|d| (d.surface, d.style.opacity, d.style.blur) = ("custom".into(), 0.6, 60.0));
        assert_eq!(s.widget_surface(), Surface::Custom);
        let kept: Settings = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        assert_eq!(kept.widget_surface(), Surface::Custom);
        s.widget_match_boxes = true;
        d(&mut s, &|d| d.surface = "custom".into());
        assert_eq!(s.widget_surface(), Surface::Mica);
        // As the boxes: also where those are one of the two.
        s.default_style.set_surface(Surface::Acrylic);
        assert_eq!(s.widget_surface(), Surface::Acrylic);
    }

    #[test]
    fn a_box_is_mica_by_its_name_but_never_by_a_slider() {
        let mut st = BoxStyle::default();
        assert_eq!(st.surface(), Surface::Mica);
        st.set_surface(Surface::Mica);
        assert_eq!((st.surface(), st.opacity, st.blur), (Surface::Mica, MICA.0, MICA.1));
        let old: BoxStyle = serde_json::from_str(r#"{"material":"Mica","opacity":0.8,"blur":80.0}"#).unwrap();
        assert_eq!(old, st, "a box that was Mica is the real one");
        st.set_glass(ACRYLIC.0, ACRYLIC.1);
        assert_eq!(st.surface(), Surface::Custom);
        let kept: BoxStyle = serde_json::from_str(&serde_json::to_string(&st).unwrap()).unwrap();
        assert_eq!(kept.surface(), Surface::Custom);
        st.set_glass(0.5, 40.0);
        assert_eq!((st.surface(), st.own_glass), (Surface::Custom, false));
        st.set_surface(Surface::Custom);
        assert_eq!((st.opacity, st.blur, st.surface()), (GLASS.0, GLASS.1, Surface::Custom));
        st.set_surface(Surface::Mica);
        st.material = Material::Plain;
        assert_eq!(st.surface(), Surface::Custom, "a solid box");
    }

    #[test]
    fn widgets_keep_the_installed_look_until_explicitly_linked() {
        let mut s: Settings = serde_json::from_str(r#"{"default_style":{"opacity":0.8},"look":{"radius":12}}"#).unwrap();
        s.init_widget_defaults();
        s.apply_box_preset(LOOK_PRESETS.iter().find(|p| p.id == "frosted").unwrap());
        let mut s: Settings = serde_json::from_value(serde_json::to_value(s).unwrap()).unwrap();
        s.init_widget_defaults();
        assert_eq!((s.widget_style().opacity, s.widget_radius()), (0.8, 12.0));
        s.widget_match_boxes = true;
        assert_eq!((s.widget_style().opacity, s.widget_radius()), (0.45, 8.0));
        s.widget_match_boxes = false;
        assert_eq!((s.widget_style().opacity, s.widget_radius()), (0.8, 12.0));
    }

    #[test]
    fn retired_title_divider_loads_as_clear_without_resetting_the_look() {
        let saved = serde_json::json!({"title_bar": "line", "radius": 17.0, "title_weight": "bold"});
        let look: LookSettings = serde_json::from_value(saved).unwrap();
        assert_eq!(look.title_bar, TitleBarStyle::Clear);
        assert_eq!(look.radius, 17.0);
        assert_eq!(look.title_weight, "bold");
        assert_eq!(serde_json::to_value(look).unwrap()["title_bar"], "clear");
    }
}

#[cfg(test)]
mod box_look_tests {
    use super::*;

    #[test]
    fn a_box_has_its_own_look_only_where_it_differs() {
        let (all, tabs, mut own) = (LookSettings::default(), TabSettings::default(), BoxLook::default());
        assert!(matches!(own.over(&all), std::borrow::Cow::Borrowed(_)));
        assert!(own.set("radius", &serde_json::json!(16), &all, &tabs) && own.set("outline", &serde_json::json!("accent"), &all, &tabs));
        assert!(own.set("tabStyle", &serde_json::json!("underline"), &all, &tabs) && !own.set("nothing", &serde_json::json!(1), &all, &tabs));
        let l = own.over(&all);
        assert_eq!((l.radius, l.outline.as_str(), l.band), (16.0, "accent", all.band));
        // Put back to what all boxes have: it follows them again.
        own.set("radius", &serde_json::json!(8), &all, &tabs);
        assert_eq!(own.over(&LookSettings { radius: 3.0, ..all.clone() }).radius, 3.0);
        own.set("reset", &serde_json::json!(true), &all, &tabs);
        assert!(own.is_none());
        // Out of range, and of the wrong kind.
        own.set("titleSize", &serde_json::json!(900), &all, &tabs);
        own.set("titleBar", &serde_json::json!("sideways"), &all, &tabs);
        assert_eq!((own.title_size, own.title_bar), (Some(24.0), None));
    }

    #[test]
    fn a_box_without_its_own_look_is_saved_as_before() {
        let mut s = BoxSettings::default();
        assert!(serde_json::to_value(&s).unwrap().get("look").is_none());
        s.look.outline_w = Some(2.0);
        let v = serde_json::to_value(&s).unwrap();
        assert_eq!(v["look"], serde_json::json!({ "outlineW": 2.0 }));
        assert_eq!(serde_json::from_value::<BoxSettings>(v).unwrap(), s);
    }
}

#[cfg(test)]
mod windows_look_tests {
    use super::*;

    #[test]
    fn older_settings_get_windows_look_and_keep_their_colors() {
        let old = r##"{"schema":1,"default_style":{"material":"mica","color":{"r":9,"g":8,"b":7,"a":255},"opacity":0.6,"blur":60.0},
            "tabs":{"style":"segments","hover_switch":true},"look":{"title_bar":"band","band":0.4,"align":"center","title_size":17.0,"radius":14.0,"title_font":"Georgia","outline":"accent","outline_w":3.0,"title_buttons":true}}"##;
        let mut s: Settings = serde_json::from_str(old).unwrap();
        s.windows_look();
        assert_eq!((s.look.title_bar, s.look.align.as_str(), s.look.title_size, s.look.radius, s.look.outline.as_str()), (TitleBarStyle::Page, "left", 12.0, 8.0, ""));
        assert_eq!((s.look.title_font.as_str(), s.look.title_buttons, s.tabs.style.as_str(), s.tabs.hover_switch), ("Georgia", true, "windows", true));
        assert_eq!((s.default_style.color.map(|c| c.r), s.default_style.opacity), (Some(9), 0.6));
        // The search field's rounding is in DIPs now; one never touched is a text box of Windows'.
        for (look, radius) in [(r#"{"round":"0.75"}"#, "13"), (r#"{"round":"1","size":"l"}"#, "20"), (r#"{"round":"0"}"#, "2"), ("{}", ""), (r#"{"radius":"9"}"#, "9")] {
            let mut s: Settings = serde_json::from_str(&format!(r#"{{"look_v":1,"search":{{"look":{look}}}}}"#)).unwrap();
            s.windows_look();
            assert_eq!((s.search.look("radius"), s.search.look("round")), (radius, ""));
        }
        // Only once: what is chosen from then on stays.
        s.look.radius = 3.0;
        let mut again: Settings = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        again.windows_look();
        assert_eq!(again, s);
        let mut stock: Settings = serde_json::from_str(r#"{"default_style":{"opacity":0.6,"blur":60.0}}"#).unwrap();
        stock.windows_look();
        assert_eq!(stock.look.preset(&stock.default_style), Some("mica"));
    }

    #[test]
    fn boxes_grow_with_their_titles_only_where_there_is_room() {
        let work = Rect::new(0.0, 0.0, 1000.0, 600.0);
        let grid = crate::geom::Grid { origin: crate::geom::Pt { x: 0.0, y: 0.0 }, cell_w: 100.0, cell_h: 100.0, cols: 10, rows: 6 };
        let mut l = MonitorLayout { titles_grew: Grew(10.0), ..Default::default() };
        for r in [Rect::new(0.0, 0.0, 200.0, 200.0), Rect::new(0.0, 204.0, 200.0, 100.0), Rect::new(300.0, 400.0, 200.0, 200.0), Rect::new(600.0, 100.0, 200.0, 100.0)] {
            crate::layout::create_box(&mut l, r, "B", BoxStyle::default());
        }
        l.loose.insert(ItemKey("a".into()), Cell { col: 6, row: 2 });
        l.make_room_for_titles(&grid, work);
        let at = |i: usize| (l.boxes[i].rect.y, l.boxes[i].rect.h);
        // A box right under it; room below; at the bottom of the screen; an icon below, so upward.
        assert_eq!([at(0), at(1), at(2), at(3)], [(0.0, 200.0), (204.0, 110.0), (390.0, 210.0), (90.0, 110.0)]);
        assert_eq!(l.titles_grew.0, 0.0);
    }
}
