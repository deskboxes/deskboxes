//! How the context menu Deskboxes draws looks (Settings › Look › Menus). Windows' classic menus
//! (Settings › General) are drawn by Windows or Nilesoft Shell and are not changed here.
//!
//! A look is a color preset (a palette, with its accent), a design preset (the shape), and any
//! single value changed by hand on top. Everything left as Windows has it is sent to the menu
//! host as nothing at all, so the default menu is exactly the one there was before this.

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU32, Ordering};

/// The colors a menu has, in the order Settings lists them.
pub const ROLES: &[&str] = &["bg", "text", "subtext", "icon", "hover", "hoverText", "pressed", "border", "separator", "check", "disabled"];

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MenuLook {
    /// The color preset: a palette's id (`PALETTES`, or "ctp-auto"); "windows" = Windows' own.
    pub palette: String,
    /// The accent: "" the palette's own (with Windows' palette Windows'), "windows" Windows' accent
    /// color, one of the palette's by name, or any other color ("#RRGGBB").
    pub accent: String,
    /// "ctp-auto" while Windows is dark: "frappe", "macchiato" or "mocha".
    pub dark_flavor: String,
    /// Colors set by hand, by role (`ROLES`): "#RRGGBB".
    pub colors: BTreeMap<String, String>,
    /// The menu's corner radius, DIPs.
    pub radius: f32,
    /// An entry's highlight's corner radius, DIPs.
    pub item_radius: f32,
    /// The menu's outline width, DIPs (0 = none).
    pub border: f32,
    /// A list entry's height, DIPs.
    pub item_height: f32,
    /// Room around the list's entries, DIPs.
    pub padding: f32,
    /// The entries' font ("" = Windows').
    pub font: String,
    /// The entries' text size, DIPs.
    pub font_size: f32,
    /// How opaque the background tint is over the blur, 0..1.
    pub opacity: f32,
    /// The desktop blurred behind the menu (Windows' acrylic); off: a solid background.
    pub blur: bool,
    /// Made of the desktop's glass, and how clear that is (0..1).
    pub glass: bool,
    pub clear: f32,
    /// Skip the opening animation on Deskboxes menus.
    pub instant_open: bool,
    /// A shadow around the list.
    pub shadow: bool,
    /// Icons beside the entries.
    pub icons: bool,
    /// The same for the design Glass, whose entries have none until they are asked for.
    pub glass_icons: bool,
    /// The accent in Windows' own menu icons (the blue plus of New): "" follows the accent
    /// (the palette's, else Windows' accent color), "windows" keeps Windows' blue, "#RRGGBB".
    pub icon_accent: String,
}

/// A color preset's colors for a window: "#RRGGBB" each ("" when the preset has none).
#[derive(Clone, Debug, PartialEq)]
pub struct WindowColors {
    pub dark: bool,
    pub bg: String,
    pub text: String,
    pub subtext: String,
    pub hover: String,
    pub pressed: String,
    pub line: String,
    pub disabled: String,
    pub accent: String,
    /// The outline (the menus' "border" role: in Catppuccin, the accent).
    pub border: String,
    /// The cards' background, set by hand ("" = the window's grays in its tone).
    pub card: String,
}

/// A design preset: the shape of the menu, never its colors.
pub struct Design {
    pub id: &'static str,
    pub radius: f32,
    pub item_radius: f32,
    pub border: f32,
    pub item_height: f32,
    pub padding: f32,
    pub font_size: f32,
    pub opacity: f32,
    pub blur: bool,
    pub shadow: bool,
    pub glass: bool,
}

/// In the order Settings shows them. "windows" is the menu as Windows draws its own.
pub const DESIGNS: &[Design] = &[
    Design { id: "windows", radius: 8.0, item_radius: 4.0, border: 1.0, item_height: 32.0, padding: 0.0, font_size: 14.0, opacity: 0.9, blur: true, shadow: true, glass: false },
    Design { id: "liquid", radius: 13.0, item_radius: 8.0, border: 1.0, item_height: 24.0, padding: 4.0, font_size: 13.0, opacity: 0.9, blur: true, shadow: true, glass: true },
    Design { id: "square", radius: 0.0, item_radius: 0.0, border: 1.0, item_height: 30.0, padding: 0.0, font_size: 14.0, opacity: 0.9, blur: true, shadow: true, glass: false },
    Design { id: "rounded", radius: 14.0, item_radius: 8.0, border: 1.0, item_height: 34.0, padding: 4.0, font_size: 14.0, opacity: 0.9, blur: true, shadow: true, glass: false },
    Design { id: "compact", radius: 6.0, item_radius: 3.0, border: 1.0, item_height: 26.0, padding: 0.0, font_size: 13.0, opacity: 0.9, blur: true, shadow: true, glass: false },
    Design { id: "spacious", radius: 10.0, item_radius: 6.0, border: 1.0, item_height: 40.0, padding: 6.0, font_size: 15.0, opacity: 0.9, blur: true, shadow: true, glass: false },
    Design { id: "outlined", radius: 8.0, item_radius: 4.0, border: 2.0, item_height: 32.0, padding: 2.0, font_size: 14.0, opacity: 0.9, blur: true, shadow: false, glass: false },
    Design { id: "solid", radius: 8.0, item_radius: 4.0, border: 1.0, item_height: 32.0, padding: 0.0, font_size: 14.0, opacity: 1.0, blur: false, shadow: true, glass: false },
    Design { id: "glass", radius: 12.0, item_radius: 6.0, border: 1.0, item_height: 32.0, padding: 2.0, font_size: 14.0, opacity: 0.6, blur: true, shadow: true, glass: false },
];

/// A color preset: named colors, and which of them each role takes.
pub struct Palette {
    pub id: &'static str,
    /// A dark palette (the menu's icons and scroll bars follow).
    pub dark: bool,
    /// The palette's colors, by their own names, in its own order.
    pub colors: &'static [(&'static str, &'static str)],
    /// The colors that can be the accent; the first is the palette's own.
    pub accents: &'static [&'static str],
    /// For each of `ROLES`: a color's name, "accent", a "#RRGGBB", or "" (Windows' own; for
    /// "icon": as the text).
    pub roles: [&'static str; 11],
}

const CTP_ACCENTS: &[&str] = &["mauve", "rosewater", "flamingo", "pink", "red", "maroon", "peach", "yellow", "green", "teal", "sky", "sapphire", "blue", "lavender"];
const CTP_ROLES: [&str; 11] = ["base", "text", "subtext0", "", "surface0", "text", "surface1", "accent", "surface1", "accent", "overlay0"];

macro_rules! ctp {
    ($($n:literal),* $(,)?) => {
        {
            const NAMES: [&str; 26] = ["rosewater", "flamingo", "pink", "mauve", "red", "maroon", "peach", "yellow", "green", "teal", "sky", "sapphire", "blue", "lavender",
                "text", "subtext1", "subtext0", "overlay2", "overlay1", "overlay0", "surface2", "surface1", "surface0", "base", "mantle", "crust"];
            const HEX: [&str; 26] = [$($n),*];
            let mut out = [("", ""); 26];
            let mut i = 0;
            while i < 26 {
                out[i] = (NAMES[i], HEX[i]);
                i += 1;
            }
            out
        }
    };
}

const LATTE: [(&str, &str); 26] = ctp!["#DC8A78", "#DD7878", "#EA76CB", "#8839EF", "#D20F39", "#E64553", "#FE640B", "#DF8E1D", "#40A02B", "#179299", "#04A5E5", "#209FB5", "#1E66F5", "#7287FD",
    "#4C4F69", "#5C5F77", "#6C6F85", "#7C7F93", "#8C8FA1", "#9CA0B0", "#ACB0BE", "#BCC0CC", "#CCD0DA", "#EFF1F5", "#E6E9EF", "#DCE0E8"];
const FRAPPE: [(&str, &str); 26] = ctp!["#F2D5CF", "#EEBEBE", "#F4B8E4", "#CA9EE6", "#E78284", "#EA999C", "#EF9F76", "#E5C890", "#A6D189", "#81C8BE", "#99D1DB", "#85C1DC", "#8CAAEE", "#BABBF1",
    "#C6D0F5", "#B5BFE2", "#A5ADCE", "#949CBB", "#838BA7", "#737994", "#626880", "#51576D", "#414559", "#303446", "#292C3C", "#232634"];
const MACCHIATO: [(&str, &str); 26] = ctp!["#F4DBD6", "#F0C6C6", "#F5BDE6", "#C6A0F6", "#ED8796", "#EE99A0", "#F5A97F", "#EED49F", "#A6DA95", "#8BD5CA", "#91D7E3", "#7DC4E4", "#8AADF4", "#B7BDF8",
    "#CAD3F5", "#B8C0E0", "#A5ADCB", "#939AB7", "#8087A2", "#6E738D", "#5B6078", "#494D64", "#363A4F", "#24273A", "#1E2030", "#181926"];
const MOCHA: [(&str, &str); 26] = ctp!["#F5E0DC", "#F2CDCD", "#F5C2E7", "#CBA6F7", "#F38BA8", "#EBA0AC", "#FAB387", "#F9E2AF", "#A6E3A1", "#94E2D5", "#89DCEB", "#74C7EC", "#89B4FA", "#B4BEFE",
    "#CDD6F4", "#BAC2DE", "#A6ADC8", "#9399B2", "#7F849C", "#6C7086", "#585B70", "#45475A", "#313244", "#1E1E2E", "#181825", "#11111B"];

/// The palettes, in the order Settings shows them ("ctp-auto" comes after "windows").
pub const PALETTES: &[Palette] = &[
    Palette { id: "windows", dark: false, colors: &[], accents: &[], roles: ["", "", "", "", "", "", "", "", "", "", ""] },
    Palette { id: "ctp-latte", dark: false, colors: &LATTE, accents: CTP_ACCENTS, roles: CTP_ROLES },
    Palette { id: "ctp-frappe", dark: true, colors: &FRAPPE, accents: CTP_ACCENTS, roles: CTP_ROLES },
    Palette { id: "ctp-macchiato", dark: true, colors: &MACCHIATO, accents: CTP_ACCENTS, roles: CTP_ROLES },
    Palette { id: "ctp-mocha", dark: true, colors: &MOCHA, accents: CTP_ACCENTS, roles: CTP_ROLES },
    Palette {
        id: "nord",
        dark: true,
        colors: &[
            ("nord0", "#2E3440"), ("nord1", "#3B4252"), ("nord2", "#434C5E"), ("nord3", "#4C566A"), ("nord4", "#D8DEE9"), ("nord5", "#E5E9F0"), ("nord6", "#ECEFF4"), ("nord7", "#8FBCBB"),
            ("nord8", "#88C0D0"), ("nord9", "#81A1C1"), ("nord10", "#5E81AC"), ("nord11", "#BF616A"), ("nord12", "#D08770"), ("nord13", "#EBCB8B"), ("nord14", "#A3BE8C"), ("nord15", "#B48EAD"),
        ],
        accents: &["nord8", "nord7", "nord9", "nord10", "nord11", "nord12", "nord13", "nord14", "nord15"],
        roles: ["nord0", "nord4", "#A5ADBA", "", "nord1", "nord6", "nord2", "accent", "nord2", "accent", "nord3"],
    },
    Palette {
        id: "dracula",
        dark: true,
        colors: &[
            ("background", "#282A36"), ("current line", "#44475A"), ("foreground", "#F8F8F2"), ("comment", "#6272A4"), ("cyan", "#8BE9FD"), ("green", "#50FA7B"),
            ("orange", "#FFB86C"), ("pink", "#FF79C6"), ("purple", "#BD93F9"), ("red", "#FF5555"), ("yellow", "#F1FA8C"),
        ],
        accents: &["purple", "pink", "cyan", "green", "orange", "red", "yellow"],
        roles: ["background", "foreground", "#A3ACCF", "", "current line", "foreground", "#565A70", "accent", "current line", "accent", "comment"],
    },
    Palette {
        id: "gruvbox",
        dark: true,
        colors: &[
            ("bg0", "#282828"), ("bg1", "#3C3836"), ("bg2", "#504945"), ("bg3", "#665C54"), ("gray", "#A89984"), ("fg", "#EBDBB2"), ("red", "#FB4934"), ("green", "#B8BB26"),
            ("yellow", "#FABD2F"), ("blue", "#83A598"), ("purple", "#D3869B"), ("aqua", "#8EC07C"), ("orange", "#FE8019"),
        ],
        accents: &["orange", "yellow", "red", "green", "blue", "purple", "aqua"],
        roles: ["bg0", "fg", "gray", "", "bg1", "fg", "bg2", "accent", "bg2", "accent", "bg3"],
    },
    Palette {
        id: "tokyonight",
        dark: true,
        colors: &[
            ("bg", "#1A1B26"), ("bg highlight", "#292E42"), ("terminal black", "#414868"), ("comment", "#565F89"), ("fg dark", "#A9B1D6"), ("fg", "#C0CAF5"), ("blue", "#7AA2F7"),
            ("cyan", "#7DCFFF"), ("magenta", "#BB9AF7"), ("orange", "#FF9E64"), ("yellow", "#E0AF68"), ("green", "#9ECE6A"), ("red", "#F7768E"),
        ],
        accents: &["blue", "cyan", "magenta", "orange", "yellow", "green", "red"],
        roles: ["bg", "fg", "fg dark", "", "bg highlight", "fg", "terminal black", "accent", "bg highlight", "accent", "comment"],
    },
    Palette {
        id: "rosepine",
        dark: true,
        colors: &[
            ("base", "#191724"), ("surface", "#1F1D2E"), ("overlay", "#26233A"), ("highlight med", "#403D52"), ("muted", "#6E6A86"), ("subtle", "#908CAA"), ("text", "#E0DEF4"),
            ("love", "#EB6F92"), ("gold", "#F6C177"), ("rose", "#EBBCBA"), ("pine", "#31748F"), ("foam", "#9CCFD8"), ("iris", "#C4A7E7"),
        ],
        accents: &["iris", "rose", "love", "gold", "pine", "foam"],
        roles: ["base", "text", "subtle", "", "overlay", "text", "highlight med", "accent", "overlay", "accent", "muted"],
    },
    Palette {
        id: "onedark",
        dark: true,
        colors: &[
            ("background", "#282C34"), ("highlight", "#2C313C"), ("selection", "#3E4451"), ("comment", "#5C6370"), ("gutter", "#7F848E"), ("foreground", "#ABB2BF"), ("blue", "#61AFEF"),
            ("purple", "#C678DD"), ("green", "#98C379"), ("red", "#E06C75"), ("yellow", "#E5C07B"), ("cyan", "#56B6C2"), ("orange", "#D19A66"),
        ],
        accents: &["blue", "purple", "green", "red", "yellow", "cyan", "orange"],
        roles: ["background", "foreground", "gutter", "", "selection", "#D7DAE0", "#4B5263", "accent", "selection", "accent", "comment"],
    },
    Palette {
        id: "solarized-dark",
        dark: true,
        colors: &SOLARIZED,
        accents: SOLARIZED_ACCENTS,
        roles: ["base03", "base0", "base01", "", "base02", "base1", "#0E4655", "accent", "base02", "accent", "base01"],
    },
    Palette {
        id: "solarized-light",
        dark: false,
        colors: &SOLARIZED,
        accents: SOLARIZED_ACCENTS,
        roles: ["base3", "base00", "base1", "", "base2", "base01", "#E4DCC4", "accent", "base2", "accent", "base1"],
    },
    // Plain colors ("plain-pink" takes its -dark or -light with Windows): one hue, a deep tint on
    // dark and a pastel one on light, the hue as the accent (any other plain hue can be).
    Palette { id: "plain-red-dark", dark: true, colors: &[("bg", "#281515"), ("hover", "#3E2323"), ("pressed", "#4D2D2D"), ("separator", "#442C2C"), ("text", "#F7E9E9"), ("subtext", "#CBAEAE"), ("disabled", "#7B6565"), ("red", "#F07575"), ("orange", "#F0A675"), ("yellow", "#ECC751"), ("green", "#75F08A"), ("teal", "#75F0E3"), ("blue", "#75AEF0"), ("purple", "#AE75F0"), ("pink", "#F075B7"), ("gray", "#BFBFBF")], accents: &["red", "orange", "yellow", "green", "teal", "blue", "purple", "pink", "gray"], roles: PLAIN_ROLES },
    Palette { id: "plain-red-light", dark: false, colors: &[("bg", "#F9E6E6"), ("hover", "#EECDCD"), ("pressed", "#E6BCBC"), ("separator", "#E4C8C8"), ("text", "#2E1414"), ("subtext", "#704848"), ("disabled", "#A89494"), ("red", "#D31717"), ("orange", "#D36317"), ("yellow", "#B89214"), ("green", "#17D337"), ("teal", "#17D3C0"), ("blue", "#176FD3"), ("purple", "#6F17D3"), ("pink", "#D3177C"), ("gray", "#666666")], accents: &["red", "orange", "yellow", "green", "teal", "blue", "purple", "pink", "gray"], roles: PLAIN_ROLES },
    Palette { id: "plain-orange-dark", dark: true, colors: &[("bg", "#281D15"), ("hover", "#3E2E23"), ("pressed", "#4D3A2D"), ("separator", "#44362C"), ("text", "#F7EEE9"), ("subtext", "#CBBAAE"), ("disabled", "#7B6E65"), ("red", "#F07575"), ("orange", "#F0A675"), ("yellow", "#ECC751"), ("green", "#75F08A"), ("teal", "#75F0E3"), ("blue", "#75AEF0"), ("purple", "#AE75F0"), ("pink", "#F075B7"), ("gray", "#BFBFBF")], accents: &["orange", "red", "yellow", "green", "teal", "blue", "purple", "pink", "gray"], roles: PLAIN_ROLES },
    Palette { id: "plain-orange-light", dark: false, colors: &[("bg", "#F9EEE6"), ("hover", "#EEDBCD"), ("pressed", "#E6CDBC"), ("separator", "#E4D3C8"), ("text", "#2E1E14"), ("subtext", "#705848"), ("disabled", "#A89C94"), ("red", "#D31717"), ("orange", "#D36317"), ("yellow", "#B89214"), ("green", "#17D337"), ("teal", "#17D3C0"), ("blue", "#176FD3"), ("purple", "#6F17D3"), ("pink", "#D3177C"), ("gray", "#666666")], accents: &["orange", "red", "yellow", "green", "teal", "blue", "purple", "pink", "gray"], roles: PLAIN_ROLES },
    Palette { id: "plain-yellow-dark", dark: true, colors: &[("bg", "#282415"), ("hover", "#3E3823"), ("pressed", "#4D462D"), ("separator", "#443F2C"), ("text", "#F7F3E9"), ("subtext", "#CBC4AE"), ("disabled", "#7B7665"), ("red", "#F07575"), ("orange", "#F0A675"), ("yellow", "#ECC751"), ("green", "#75F08A"), ("teal", "#75F0E3"), ("blue", "#75AEF0"), ("purple", "#AE75F0"), ("pink", "#F075B7"), ("gray", "#BFBFBF")], accents: &["yellow", "red", "orange", "green", "teal", "blue", "purple", "pink", "gray"], roles: PLAIN_ROLES },
    Palette { id: "plain-yellow-light", dark: false, colors: &[("bg", "#F9F5E6"), ("hover", "#EEE7CD"), ("pressed", "#E6DCBC"), ("separator", "#E4DEC8"), ("text", "#2E2814"), ("subtext", "#706748"), ("disabled", "#A8A394"), ("red", "#D31717"), ("orange", "#D36317"), ("yellow", "#B89214"), ("green", "#17D337"), ("teal", "#17D3C0"), ("blue", "#176FD3"), ("purple", "#6F17D3"), ("pink", "#D3177C"), ("gray", "#666666")], accents: &["yellow", "red", "orange", "green", "teal", "blue", "purple", "pink", "gray"], roles: PLAIN_ROLES },
    Palette { id: "plain-green-dark", dark: true, colors: &[("bg", "#152818"), ("hover", "#233E27"), ("pressed", "#2D4D33"), ("separator", "#2C4430"), ("text", "#E9F7EB"), ("subtext", "#AECBB3"), ("disabled", "#657B69"), ("red", "#F07575"), ("orange", "#F0A675"), ("yellow", "#ECC751"), ("green", "#75F08A"), ("teal", "#75F0E3"), ("blue", "#75AEF0"), ("purple", "#AE75F0"), ("pink", "#F075B7"), ("gray", "#BFBFBF")], accents: &["green", "red", "orange", "yellow", "teal", "blue", "purple", "pink", "gray"], roles: PLAIN_ROLES },
    Palette { id: "plain-green-light", dark: false, colors: &[("bg", "#E6F9E9"), ("hover", "#CDEED3"), ("pressed", "#BCE6C3"), ("separator", "#C8E4CD"), ("text", "#142E18"), ("subtext", "#48704E"), ("disabled", "#94A898"), ("red", "#D31717"), ("orange", "#D36317"), ("yellow", "#B89214"), ("green", "#17D337"), ("teal", "#17D3C0"), ("blue", "#176FD3"), ("purple", "#6F17D3"), ("pink", "#D3177C"), ("gray", "#666666")], accents: &["green", "red", "orange", "yellow", "teal", "blue", "purple", "pink", "gray"], roles: PLAIN_ROLES },
    Palette { id: "plain-teal-dark", dark: true, colors: &[("bg", "#152826"), ("hover", "#233E3B"), ("pressed", "#2D4D4A"), ("separator", "#2C4442"), ("text", "#E9F7F5"), ("subtext", "#AECBC8"), ("disabled", "#657B79"), ("red", "#F07575"), ("orange", "#F0A675"), ("yellow", "#ECC751"), ("green", "#75F08A"), ("teal", "#75F0E3"), ("blue", "#75AEF0"), ("purple", "#AE75F0"), ("pink", "#F075B7"), ("gray", "#BFBFBF")], accents: &["teal", "red", "orange", "yellow", "green", "blue", "purple", "pink", "gray"], roles: PLAIN_ROLES },
    Palette { id: "plain-teal-light", dark: false, colors: &[("bg", "#E6F9F7"), ("hover", "#CDEEEB"), ("pressed", "#BCE6E2"), ("separator", "#C8E4E2"), ("text", "#142E2C"), ("subtext", "#48706C"), ("disabled", "#94A8A6"), ("red", "#D31717"), ("orange", "#D36317"), ("yellow", "#B89214"), ("green", "#17D337"), ("teal", "#17D3C0"), ("blue", "#176FD3"), ("purple", "#6F17D3"), ("pink", "#D3177C"), ("gray", "#666666")], accents: &["teal", "red", "orange", "yellow", "green", "blue", "purple", "pink", "gray"], roles: PLAIN_ROLES },
    Palette { id: "plain-blue-dark", dark: true, colors: &[("bg", "#151E28"), ("hover", "#23303E"), ("pressed", "#2D3C4D"), ("separator", "#2C3744"), ("text", "#E9EFF7"), ("subtext", "#AEBCCB"), ("disabled", "#656F7B"), ("red", "#F07575"), ("orange", "#F0A675"), ("yellow", "#ECC751"), ("green", "#75F08A"), ("teal", "#75F0E3"), ("blue", "#75AEF0"), ("purple", "#AE75F0"), ("pink", "#F075B7"), ("gray", "#BFBFBF")], accents: &["blue", "red", "orange", "yellow", "green", "teal", "purple", "pink", "gray"], roles: PLAIN_ROLES },
    Palette { id: "plain-blue-light", dark: false, colors: &[("bg", "#E6EFF9"), ("hover", "#CDDDEE"), ("pressed", "#BCD0E6"), ("separator", "#C8D5E4"), ("text", "#14202E"), ("subtext", "#485A70"), ("disabled", "#949DA8"), ("red", "#D31717"), ("orange", "#D36317"), ("yellow", "#B89214"), ("green", "#17D337"), ("teal", "#17D3C0"), ("blue", "#176FD3"), ("purple", "#6F17D3"), ("pink", "#D3177C"), ("gray", "#666666")], accents: &["blue", "red", "orange", "yellow", "green", "teal", "purple", "pink", "gray"], roles: PLAIN_ROLES },
    Palette { id: "plain-purple-dark", dark: true, colors: &[("bg", "#1E1528"), ("hover", "#30233E"), ("pressed", "#3C2D4D"), ("separator", "#372C44"), ("text", "#EFE9F7"), ("subtext", "#BCAECB"), ("disabled", "#6F657B"), ("red", "#F07575"), ("orange", "#F0A675"), ("yellow", "#ECC751"), ("green", "#75F08A"), ("teal", "#75F0E3"), ("blue", "#75AEF0"), ("purple", "#AE75F0"), ("pink", "#F075B7"), ("gray", "#BFBFBF")], accents: &["purple", "red", "orange", "yellow", "green", "teal", "blue", "pink", "gray"], roles: PLAIN_ROLES },
    Palette { id: "plain-purple-light", dark: false, colors: &[("bg", "#EFE6F9"), ("hover", "#DDCDEE"), ("pressed", "#D0BCE6"), ("separator", "#D5C8E4"), ("text", "#20142E"), ("subtext", "#5A4870"), ("disabled", "#9D94A8"), ("red", "#D31717"), ("orange", "#D36317"), ("yellow", "#B89214"), ("green", "#17D337"), ("teal", "#17D3C0"), ("blue", "#176FD3"), ("purple", "#6F17D3"), ("pink", "#D3177C"), ("gray", "#666666")], accents: &["purple", "red", "orange", "yellow", "green", "teal", "blue", "pink", "gray"], roles: PLAIN_ROLES },
    Palette { id: "plain-pink-dark", dark: true, colors: &[("bg", "#28151F"), ("hover", "#3E2331"), ("pressed", "#4D2D3E"), ("separator", "#442C39"), ("text", "#F7E9F0"), ("subtext", "#CBAEBE"), ("disabled", "#7B6571"), ("red", "#F07575"), ("orange", "#F0A675"), ("yellow", "#ECC751"), ("green", "#75F08A"), ("teal", "#75F0E3"), ("blue", "#75AEF0"), ("purple", "#AE75F0"), ("pink", "#F075B7"), ("gray", "#BFBFBF")], accents: &["pink", "red", "orange", "yellow", "green", "teal", "blue", "purple", "gray"], roles: PLAIN_ROLES },
    Palette { id: "plain-pink-light", dark: false, colors: &[("bg", "#F9E6F0"), ("hover", "#EECDDF"), ("pressed", "#E6BCD2"), ("separator", "#E4C8D7"), ("text", "#2E1422"), ("subtext", "#70485D"), ("disabled", "#A8949F"), ("red", "#D31717"), ("orange", "#D36317"), ("yellow", "#B89214"), ("green", "#17D337"), ("teal", "#17D3C0"), ("blue", "#176FD3"), ("purple", "#6F17D3"), ("pink", "#D3177C"), ("gray", "#666666")], accents: &["pink", "red", "orange", "yellow", "green", "teal", "blue", "purple", "gray"], roles: PLAIN_ROLES },
];

const PLAIN_ROLES: [&str; 11] = ["bg", "text", "subtext", "", "hover", "text", "pressed", "accent", "separator", "accent", "disabled"];
/// The plain colors' hues, in the order Settings shows them.
pub const PLAIN: &[&str] = &["red", "orange", "yellow", "green", "teal", "blue", "purple", "pink"];

const SOLARIZED: [(&str, &str); 16] = [
    ("base03", "#002B36"), ("base02", "#073642"), ("base01", "#586E75"), ("base00", "#657B83"), ("base0", "#839496"), ("base1", "#93A1A1"), ("base2", "#EEE8D5"), ("base3", "#FDF6E3"),
    ("yellow", "#B58900"), ("orange", "#CB4B16"), ("red", "#DC322F"), ("magenta", "#D33682"), ("violet", "#6C71C4"), ("blue", "#268BD2"), ("cyan", "#2AA198"), ("green", "#859900"),
];
const SOLARIZED_ACCENTS: &[&str] = &["blue", "cyan", "green", "yellow", "orange", "red", "magenta", "violet"];

/// The color presets, in the order Settings shows them.
pub const COLOR_PRESETS: &[&str] = &[
    "windows", "ctp-auto", "ctp-latte", "ctp-frappe", "ctp-macchiato", "ctp-mocha", "nord", "dracula", "gruvbox", "tokyonight", "rosepine", "onedark", "solarized-dark", "solarized-light",
    "plain-red", "plain-orange", "plain-yellow", "plain-green", "plain-teal", "plain-blue", "plain-purple", "plain-pink",
];

/// "ctp-auto"'s dark flavors.
pub const DARK_FLAVORS: &[&str] = &["frappe", "macchiato", "mocha"];

fn palette(id: &str) -> Option<&'static Palette> {
    PALETTES.iter().find(|p| p.id == id)
}

impl Default for MenuLook {
    fn default() -> Self {
        let mut l = MenuLook {
            palette: "windows".into(),
            accent: String::new(),
            dark_flavor: "mocha".into(),
            colors: BTreeMap::new(),
            radius: 0.0,
            item_radius: 0.0,
            border: 0.0,
            item_height: 0.0,
            padding: 0.0,
            font: String::new(),
            font_size: 0.0,
            opacity: 0.0,
            blur: true,
            glass: false,
            clear: 0.5,
            instant_open: true,
            shadow: true,
            icons: true,
            glass_icons: false,
            icon_accent: String::new(),
        };
        l.set_design(&DESIGNS[0]);
        l
    }
}

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < 0.005
}

/// Windows' accent color for dark and for light surfaces, as 0x01RRGGBB (0: not said yet).
static WINDOWS_ACCENT: [AtomicU32; 2] = [AtomicU32::new(0), AtomicU32::new(0)];

/// Tell the looks Windows' accent color (at the start, and when it changes).
pub fn set_windows_accent(on_dark: (u8, u8, u8), on_light: (u8, u8, u8)) {
    for (at, (r, g, b)) in WINDOWS_ACCENT.iter().zip([on_dark, on_light]) {
        at.store(u32::from_be_bytes([1, r, g, b]), Ordering::Relaxed);
    }
}

fn windows_accent(dark: bool) -> Option<String> {
    let v = WINDOWS_ACCENT[usize::from(!dark)].load(Ordering::Relaxed);
    (v != 0).then(|| format!("#{:06X}", v & 0xFF_FFFF))
}

/// `accent` on `p` as a color; `windows`: Windows' accent color there, where that is known.
fn accent_or(p: &Palette, accent: &str, windows: Option<String>) -> String {
    if is_hex(accent) {
        return accent.to_ascii_uppercase();
    }
    if let (true, Some(w)) = (accent == "windows", windows) {
        return w;
    }
    let name = p.accents.iter().find(|a| **a == accent).or(p.accents.first());
    name.map(|n| color_of(p, n)).unwrap_or_default()
}

impl MenuLook {
    /// The palette in use with Windows light or dark ("ctp-auto" and the plain colors resolved).
    pub fn palette_for(&self, dark: bool) -> &'static Palette {
        if self.palette.starts_with("plain-") {
            let id = format!("{}-{}", self.palette, if dark { "dark" } else { "light" });
            return PALETTES.iter().find(|p| p.id == id).unwrap_or(&PALETTES[0]);
        }
        let id = if self.palette == "ctp-auto" {
            if dark {
                match self.dark_flavor.as_str() {
                    "frappe" => "ctp-frappe",
                    "macchiato" => "ctp-macchiato",
                    _ => "ctp-mocha",
                }
            } else {
                "ctp-latte"
            }
        } else {
            self.palette.as_str()
        };
        palette(id).unwrap_or(&PALETTES[0])
    }

    /// The accent chosen for `p` ("": its own).
    pub fn accent_in(&self, p: &Palette) -> &str {
        let known = p.accents.contains(&self.accent.as_str()) || self.accent == "windows" && !p.accents.is_empty() || is_hex(&self.accent);
        if known { &self.accent } else { "" }
    }

    /// The accent on `p`: "#RRGGBB" ("": Windows' own, with its palette).
    fn accent_color(&self, p: &Palette) -> String {
        accent_or(p, self.accent_in(p), windows_accent(p.dark))
    }

    /// Each role's color with Windows light or dark: "#RRGGBB", or "" for Windows' own.
    pub fn resolve(&self, dark: bool) -> Vec<(&'static str, String)> {
        let p = self.palette_for(dark);
        let accent = self.accent_color(p);
        let mut v: Vec<(&'static str, String)> = ROLES
            .iter()
            .zip(p.roles.iter())
            .map(|(role, pick)| {
                if let Some(c) = self.colors.get(*role).filter(|c| is_hex(c)) {
                    return (*role, c.to_ascii_uppercase());
                }
                // (Windows' palette leaves the check mark to Windows, unless a color was chosen.)
                let accented = *pick == "accent" || p.accents.is_empty() && *role == "check" && !accent.is_empty();
                (*role, if accented { accent.clone() } else { color_of(p, pick) })
            })
            .collect();
        // The highlight and the dividers kept visible: several schemes give them a color hardly
        // apart from their background (Rosé Pine's overlay on its base is 1.13:1), gone on a
        // see-through menu over a busy wallpaper. A preset's color is moved toward the text, as
        // little as needed for a floor of contrast; one set by hand is the user's and stays.
        let get = |v: &[(&str, String)], k: &str| v.iter().find(|(r, _)| *r == k).map(|(_, c)| c.clone()).unwrap_or_default();
        let (bg, text) = (get(&v, "bg"), get(&v, "text"));
        if is_hex(&bg) && is_hex(&text) {
            for (role, c) in v.iter_mut() {
                let Some(floor) = VISIBLE_FLOOR.iter().find(|(r, _)| r == role).map(|(_, f)| *f) else { continue };
                if is_hex(c) && !self.colors.contains_key(*role) {
                    *c = apart_from(c, &bg, &text, floor);
                }
            }
        }
        v
    }

    /// The design preset these values are, if any.
    pub fn design(&self) -> Option<&'static str> {
        DESIGNS
            .iter()
            .find(|d| {
                near(d.radius, self.radius)
                    && near(d.item_radius, self.item_radius)
                    && near(d.border, self.border)
                    && near(d.item_height, self.item_height)
                    && near(d.padding, self.padding)
                    && near(d.font_size, self.font_size)
                    && near(d.opacity, self.opacity)
                    && d.blur == self.blur
                    && d.shadow == self.shadow
                    && d.glass == self.glass
            })
            .map(|d| d.id)
    }

    /// Whether entries have icons in the design there is.
    pub fn shows_icons(&self) -> bool {
        if self.glass() { self.glass_icons } else { self.icons }
    }

    /// A design preset's shape (the font and the icons stay as they are).
    pub fn set_design(&mut self, d: &Design) {
        self.radius = d.radius;
        self.item_radius = d.item_radius;
        self.border = d.border;
        self.item_height = d.item_height;
        self.padding = d.padding;
        self.font_size = d.font_size;
        self.opacity = d.opacity;
        self.blur = d.blur;
        self.shadow = d.shadow;
        self.glass = d.glass;
    }

    /// A color preset: its colors, none by hand. A Catppuccin accent stays when the next
    /// palette has one of the same name.
    pub fn set_palette(&mut self, id: &str) {
        if !COLOR_PRESETS.contains(&id) {
            return;
        }
        self.palette = id.into();
        self.colors.clear();
        let p = self.palette_for(true);
        if !p.accents.contains(&self.accent.as_str()) {
            self.accent.clear();
        }
    }

    /// Whether it is made of glass. (Without a blur it is as solid as any.)
    pub fn glass(&self) -> bool {
        self.glass && self.blur
    }

    /// Apply the same foreground contrast adjustments to the preview and live popups.
    fn menu_colors(&self, dark: bool) -> Map<String, Value> {
        let mut o = Map::new();
        for (role, c) in self.resolve(dark) {
            if !c.is_empty() {
                o.insert(role.into(), json!(c));
            }
        }
        // On glass a plain color is that of the glass, all of it. (As dark as elsewhere it was gray there.)
        if self.glass() && self.palette.starts_with("plain-") {
            let p = self.palette_for(dark);
            let (hue, base) = (color_of(p, p.accents[0]), color_of(p, "bg"));
            let ink = if contrast("#000000", &hue) > contrast("#FFFFFF", &hue) { "#000000" } else { "#FFFFFF" };
            let bg = between(&base, &hue, if p.dark { 0.42 } else { 0.24 });
            for (role, c) in [("bg", bg.as_str()), ("hover", &hue), ("pressed", &hue), ("hoverText", ink)] {
                if !self.colors.contains_key(role) {
                    o.insert(role.into(), json!(c));
                }
            }
        }
        // On glass a row is marked in the accent color, all over. (A palette has its own way.)
        if self.glass() && !o.contains_key("hover") {
            let accent = accent_or(&PALETTES[0], if self.accent.is_empty() { "windows" } else { &self.accent }, windows_accent(dark));
            let accent = if is_hex(&accent) { accent } else { if dark { "#60CDFF" } else { "#005FB8" }.to_string() };
            let ink = if contrast("#000000", &accent) > contrast("#FFFFFF", &accent) { "#000000" } else { "#FFFFFF" };
            for (role, c) in [("hover", accent.as_str()), ("pressed", accent.as_str()), ("hoverText", ink)] {
                o.entry(role).or_insert_with(|| json!(c));
            }
        }
        // A palette's decorative accent may be too faint for a check mark, especially
        // on the hover fill. Keep the chosen accent and hand-picked roles unchanged.
        if let Some(bg) = o.get("bg").and_then(Value::as_str).map(str::to_owned) {
            let ink = if contrast("#000000", &bg) > contrast("#FFFFFF", &bg) { "#000000" } else { "#FFFFFF" };
            for (role, floor) in [("text", 4.5), ("subtext", 3.0), ("check", 3.0), ("hoverText", 4.5)] {
                if self.colors.contains_key(role) {
                    continue;
                }
                let Some(mut c) = o.get(role).and_then(Value::as_str).map(str::to_owned) else { continue };
                for surface in ["bg", "hover", "pressed"] {
                    if (role == "text" && surface != "bg") || (role == "hoverText" && surface == "bg") {
                        continue;
                    }
                    if let Some(fill) = o.get(surface).and_then(Value::as_str) {
                        c = apart_from(&c, fill, ink, floor);
                    }
                }
                o.insert(role.into(), json!(c));
            }
        }
        o
    }

    /// Only send overrides. Leave the default WinUI templates intact.
    pub fn wire(&self, dark: bool) -> Option<Value> {
        let mut o = self.menu_colors(dark);
        if self.colors.contains_key("separator") {
            o.insert("customSeparator".into(), json!(true));
        }
        // A palette of its own: the menu takes its light or dark theme (icons, scroll bars).
        if self.palette != "windows" {
            o.insert("dark".into(), json!(self.palette_for(dark).dark));
        }
        let w = &DESIGNS[0];
        let num = |o: &mut Map<String, Value>, k: &str, v: f32, d: f32| {
            if !near(v, d) {
                o.insert(k.into(), json!((v as f64 * 100.0).round() / 100.0));
            }
        };
        num(&mut o, "radius", self.radius, w.radius);
        num(&mut o, "itemRadius", self.item_radius, w.item_radius);
        num(&mut o, "borderW", self.border, w.border);
        num(&mut o, "itemHeight", self.item_height, w.item_height);
        num(&mut o, "padding", self.padding, w.padding);
        num(&mut o, "fontSize", self.font_size, w.font_size);
        // (The numbers of its glass come with it, from the desktop: `App::menu_look`.)
        if self.glass() {
            o.insert("glass".into(), json!({}));
        }
        if self.blur && (o.contains_key("bg") || !near(self.opacity, w.opacity)) {
            o.insert("opacity".into(), json!((self.opacity.clamp(0.0, 1.0) as f64 * 100.0).round() / 100.0));
        }
        if !self.font.is_empty() {
            o.insert("font".into(), json!(self.font));
        }
        if !self.blur {
            o.insert("blur".into(), json!(false));
        }
        if !self.instant_open {
            o.insert("instantOpen".into(), json!(false));
        }
        if !self.shadow {
            o.insert("shadow".into(), json!(false));
        }
        if !self.shows_icons() {
            o.insert("icons".into(), json!(false));
        }
        // (Nothing: the host gives the icons Windows' accent color.)
        let p = self.palette_for(dark);
        let icon_accent = match self.icon_accent.as_str() {
            "" => self.accent_color(p),
            a => a.to_string(),
        };
        if !icon_accent.is_empty() {
            o.insert("iconAccent".into(), json!(icon_accent));
        }
        (!o.is_empty()).then_some(Value::Object(o))
    }

    /// The colors a window takes from this look (Settings, the widget sidebar) with Windows light
    /// or dark. None when its background or text is Windows' own.
    pub fn window_roles(&self, dark: bool) -> Option<WindowColors> {
        let roles: BTreeMap<&str, String> = self.resolve(dark).into_iter().filter(|(_, c)| !c.is_empty()).collect();
        let (bg, text) = (roles.get("bg")?.clone(), roles.get("text")?.clone());
        let get = |k: &str| roles.get(k).cloned().unwrap_or_default();
        let p = self.palette_for(dark);
        let accent = match self.colors.get("check").filter(|c| is_hex(c)) {
            Some(c) => c.to_ascii_uppercase(),
            None if p.accents.is_empty() => get("check"),
            None => self.accent_color(p),
        };
        let dark = if p.accents.is_empty() || self.colors.contains_key("bg") { luminance(&bg) < 0.5 } else { p.dark };
        let border = Some(get("border")).filter(|b| !b.is_empty()).unwrap_or_else(|| accent.clone());
        let card = self.colors.get("card").filter(|c| is_hex(c)).map(|c| c.to_ascii_uppercase()).unwrap_or_default();
        Some(WindowColors { dark, bg, text, subtext: get("subtext"), hover: get("hover"), pressed: get("pressed"), line: get("separator"), disabled: get("disabled"), accent, border, card })
    }

    /// `window_roles` for the settings window.
    pub fn window_colors(&self, dark: bool) -> Option<Value> {
        let c = self.window_roles(dark)?;
        Some(json!({
            "dark": c.dark, "bg": c.bg, "text": c.text, "subtext": c.subtext, "hover": c.hover, "pressed": c.pressed,
            "line": c.line, "disabled": c.disabled, "accent": c.accent, "border": c.border, "card": c.card,
        }))
    }

    /// The colors of the palette in use, as [name, "#RRGGBB"].
    pub fn named_json(&self, dark: bool) -> Value {
        Value::Array(self.palette_for(dark).colors.iter().map(|(k, v)| json!([k, v])).collect())
    }

    /// The accents of the palette in use, as [name, "#RRGGBB"].
    pub fn accents_json(&self, dark: bool) -> Value {
        let p = self.palette_for(dark);
        Value::Array(p.accents.iter().map(|a| json!([a, color_of(p, a)])).collect())
    }

    /// For the settings window: the values, what they come to with Windows light or dark, the
    /// palette's colors to pick from, and the presets.
    pub fn settings_json(&self, dark: bool) -> Value {
        let n = |v: f32| (v as f64 * 100.0).round() / 100.0;
        let roles = |l: &MenuLook| Value::Object(l.resolve(dark).into_iter().map(|(k, v)| (k.to_string(), json!(v))).collect());
        let p = self.palette_for(dark);
        let named = self.named_json(dark);
        let accents = self.accents_json(dark);
        let palettes: Vec<Value> = COLOR_PRESETS
            .iter()
            .map(|id| {
                // Each preset's tile with this accent where it has one of that name.
                let mut l = MenuLook { palette: (*id).into(), colors: BTreeMap::new(), ..self.clone() };
                if !l.palette_for(dark).accents.contains(&self.accent.as_str()) {
                    l.accent.clear();
                }
                let preview_dark = if *id == "windows" { dark } else { l.palette_for(dark).dark };
                json!({ "id": id, "dark": preview_dark, "roles": roles(&l) })
            })
            .collect();
        let designs: Vec<Value> = DESIGNS
            .iter()
            .map(|d| {
                json!({ "id": d.id, "radius": n(d.radius), "itemRadius": n(d.item_radius), "borderW": n(d.border), "itemHeight": n(d.item_height),
                        "padding": n(d.padding), "fontSize": n(d.font_size), "opacity": n(d.opacity), "blur": d.blur, "shadow": d.shadow, "glass": d.glass })
            })
            .collect();
        json!({
            "palette": self.palette,
            "accent": self.accent_in(p),
            "darkFlavor": self.dark_flavor,
            "colors": self.colors,
            "radius": n(self.radius), "itemRadius": n(self.item_radius), "borderW": n(self.border), "itemHeight": n(self.item_height),
            "padding": n(self.padding), "font": self.font, "fontSize": n(self.font_size), "opacity": n(self.opacity),
            "blur": self.blur, "glass": self.glass, "clear": n(self.clear), "clearDef": 0.5, "shadow": self.shadow, "instantOpen": self.instant_open, "icons": self.shows_icons(), "iconAccent": self.icon_accent,
            "design": self.design().unwrap_or(""),
            "colorPreset": if self.colors.is_empty() { self.palette.as_str() } else { "" },
            "resolved": self.menu_colors(dark),
            "dark": if self.palette == "windows" { dark } else { p.dark },
            "named": named,
            "accents": accents,
            "palettes": palettes,
            "designs": designs,
        })
    }

    /// A change from the settings window. False: nothing known by that key.
    pub fn apply(&mut self, key: &str, val: &Value) -> bool {
        let num = |d: f32, lo: f32, hi: f32| val.as_f64().map(|v| v as f32).unwrap_or(d).clamp(lo, hi);
        let w = &DESIGNS[0];
        match key {
            "palette" => self.set_palette(val.as_str().unwrap_or("windows")),
            "design" => {
                if let Some(d) = DESIGNS.iter().find(|d| Some(d.id) == val.as_str()) {
                    self.set_design(d);
                }
            }
            "accent" => self.accent = val.as_str().unwrap_or("").into(),
            "darkFlavor" => {
                let f = val.as_str().unwrap_or("");
                if DARK_FLAVORS.contains(&f) {
                    self.dark_flavor = f.into();
                }
            }
            "radius" => self.radius = num(w.radius, 0.0, 24.0),
            "itemRadius" => self.item_radius = num(w.item_radius, 0.0, 20.0),
            "borderW" => self.border = num(w.border, 0.0, 4.0),
            "itemHeight" => self.item_height = num(w.item_height, 22.0, 48.0),
            "padding" => self.padding = num(w.padding, 0.0, 12.0),
            "fontSize" => self.font_size = num(w.font_size, 10.0, 22.0),
            "opacity" => self.opacity = num(w.opacity, 0.2, 1.0),
            "font" => self.font = val.as_str().unwrap_or("").into(),
            "blur" => self.blur = val.as_bool().unwrap_or(true),
            "glass" => self.glass = val.as_bool().unwrap_or(false),
            "clear" => self.clear = num(0.5, 0.0, 1.0),
            "instantOpen" => self.instant_open = val.as_bool().unwrap_or(true),
            "shadow" => self.shadow = val.as_bool().unwrap_or(true),
            "icons" if self.glass() => self.glass_icons = val.as_bool().unwrap_or(false),
            "icons" => self.icons = val.as_bool().unwrap_or(true),
            "iconAccent" => {
                let a = val.as_str().unwrap_or("");
                self.icon_accent = match a {
                    "windows" => a.into(),
                    a if is_hex(a) => a.to_ascii_uppercase(),
                    _ => String::new(),
                };
            }
            "reset" => *self = MenuLook::default(),
            k => {
                // A role's color: "#RRGGBB", or "" for the preset's.
                let Some(role) = ROLES.iter().find(|r| **r == k) else { return false };
                match val.as_str().filter(|c| is_hex(c)) {
                    Some(c) => {
                        self.colors.insert((*role).into(), c.to_ascii_uppercase());
                    }
                    None => {
                        self.colors.remove(*role);
                    }
                }
            }
        }
        true
    }
}

/// How light a "#RRGGBB" is, 0..1.
fn luminance(c: &str) -> f32 {
    let ch = |i: usize| u8::from_str_radix(c.get(i..i + 2).unwrap_or("00"), 16).unwrap_or(0) as f32 / 255.0;
    0.2126 * ch(1) + 0.7152 * ch(3) + 0.0722 * ch(5)
}

/// The least contrast with the background a scheme's highlight, pressed highlight and dividers
/// get (WCAG ratio; Windows' own dark menu has about 1.2 on an opaque background).
pub const VISIBLE_FLOOR: &[(&str, f32)] = &[("hover", 1.32), ("pressed", 1.5), ("separator", 1.4)];

fn rgb(c: &str) -> [f32; 3] {
    let ch = |i: usize| u8::from_str_radix(c.get(i..i + 2).unwrap_or("00"), 16).unwrap_or(0) as f32;
    [ch(1), ch(3), ch(5)]
}

/// WCAG's contrast of two "#RRGGBB" colors (1: none, 21: black on white).
pub fn contrast(a: &str, b: &str) -> f32 {
    let lum = |c: &str| {
        let l = rgb(c).map(|v| {
            let s = v / 255.0;
            if s <= 0.04045 { s / 12.92 } else { ((s + 0.055) / 1.055).powf(2.4) }
        });
        0.2126 * l[0] + 0.7152 * l[1] + 0.0722 * l[2]
    };
    let (x, y) = (lum(a), lum(b));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

/// The color `t` of the way from `a` to `b`.
fn between(a: &str, b: &str, t: f32) -> String {
    let part = |c: &str, i: usize| u8::from_str_radix(c.get(i..i + 2).unwrap_or("0"), 16).unwrap_or(0) as f32;
    let at = |i: usize| (part(a, i) + (part(b, i) - part(a, i)) * t).round() as u8;
    format!("#{:02X}{:02X}{:02X}", at(1), at(3), at(5))
}

/// `c` moved toward `toward` in small steps until its contrast with `bg` reaches `floor` (at most
/// 60% of the way: still the scheme's own color).
fn apart_from(c: &str, bg: &str, toward: &str, floor: f32) -> String {
    let (a, t) = (rgb(c), rgb(toward));
    let mut out = c.to_ascii_uppercase();
    let mut k = 0.0f32;
    while contrast(&out, bg) < floor && k < 0.6 {
        k += 0.04;
        let m: Vec<u8> = (0..3).map(|i| (a[i] + (t[i] - a[i]) * k).round().clamp(0.0, 255.0) as u8).collect();
        out = format!("#{:02X}{:02X}{:02X}", m[0], m[1], m[2]);
    }
    out
}

fn is_hex(c: &str) -> bool {
    c.len() == 7 && c.starts_with('#') && c[1..].chars().all(|x| x.is_ascii_hexdigit())
}

/// A palette's color by name, or a "#RRGGBB" as it is; "" for none.
fn color_of(p: &Palette, pick: &str) -> String {
    if is_hex(pick) {
        return pick.to_ascii_uppercase();
    }
    p.colors.iter().find(|(k, _)| *k == pick).map(|(_, v)| v.to_string()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menu_preset_matrix() {
        for dark in [false, true] {
            for id in COLOR_PRESETS {
                let mut look = MenuLook::default();
                look.set_palette(id);
                let preview = look.settings_json(dark);
                let tile = preview["palettes"].as_array().unwrap().iter().find(|p| p["id"] == *id).unwrap();
                assert_eq!(tile["roles"]["bg"].as_str().unwrap_or_default(), preview["resolved"]["bg"].as_str().unwrap_or_default());
                for d in DESIGNS {
                    look.set_design(d);
                    for flags in 0..16 {
                        look.blur = flags & 1 != 0;
                        look.shadow = flags & 2 != 0;
                        (look.icons, look.glass_icons) = (flags & 4 != 0, flags & 4 != 0);
                        look.instant_open = flags & 8 != 0;
                        let resolved = look.settings_json(dark)["resolved"].clone();
                        for percent in (20..=100).step_by(5) {
                            look.opacity = percent as f32 / 100.0;
                            let wire = look.wire(dark).unwrap_or_default();
                            let alpha = if wire["blur"] == false { 1.0 } else { wire["opacity"].as_f64().unwrap_or(0.9) };
                            assert_eq!(alpha, if look.blur { percent as f64 / 100.0 } else { 1.0 });
                            assert_eq!(wire["dark"].as_bool().unwrap_or(dark), preview["dark"]);
                            assert_eq!(wire["shadow"].as_bool().unwrap_or(true), look.shadow);
                            assert_eq!(wire["icons"].as_bool().unwrap_or(true), look.shows_icons());
                            assert_eq!(wire["instantOpen"].as_bool().unwrap_or(true), look.instant_open);
                            assert_eq!(wire["glass"].is_object(), d.glass && look.blur);
                            assert_eq!(wire["radius"].as_f64().unwrap_or(8.0), d.radius as f64);
                            for role in ROLES {
                                assert_eq!(wire[*role], resolved[*role], "{id} {role}");
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn default_is_windows_own_menu() {
        let l = MenuLook::default();
        assert_eq!(l.wire(false), None);
        assert_eq!(l.wire(true), None);
        assert_eq!(l.design(), Some("windows"));
        assert!(l.resolve(true).iter().all(|(_, c)| c.is_empty()));
        assert_eq!(l.settings_json(true)["palettes"][0]["dark"], json!(true));
        assert_eq!(l.settings_json(false)["palettes"][0]["dark"], json!(false));
    }

    #[test]
    fn instant_open_defaults_on_and_survives_style_changes() {
        let mut menu: MenuLook = serde_json::from_str("{}").unwrap();
        assert_eq!(menu.settings_json(false)["instantOpen"], true);
        assert!(menu.apply("instantOpen", &json!(false)));
        assert_eq!(menu.wire(true), Some(json!({"instantOpen": false})));
        menu.set_design(&DESIGNS[1]);
        let mut saved: MenuLook = serde_json::from_value(serde_json::to_value(menu).unwrap()).unwrap();
        assert_eq!(saved.wire(false).unwrap()["instantOpen"], false);
        assert_eq!(saved.settings_json(true)["instantOpen"], false);
        saved.apply("reset", &Value::Null);
        assert!(saved.instant_open);
        assert_eq!(saved.wire(true), None);
    }

    #[test]
    fn every_palette_role_resolves() {
        for p in PALETTES.iter().skip(1) {
            for (i, pick) in p.roles.iter().enumerate() {
                let pick = if *pick == "accent" { p.accents[0] } else { pick };
                if ROLES[i] == "icon" {
                    continue;
                }
                assert!(!color_of(p, pick).is_empty(), "{} {}", p.id, ROLES[i]);
            }
            for a in p.accents {
                assert!(!color_of(p, a).is_empty(), "{} accent {a}", p.id);
            }
        }
        for id in COLOR_PRESETS {
            if let Some(hue) = id.strip_prefix("plain-") {
                assert!(PLAIN.contains(&hue) && palette(&format!("{id}-dark")).is_some_and(|p| p.dark) && palette(&format!("{id}-light")).is_some_and(|p| !p.dark), "{id}");
            } else {
                assert!(*id == "ctp-auto" || palette(id).is_some(), "{id}");
            }
        }
    }

    #[test]
    fn catppuccin_auto_follows_the_theme() {
        let mut l = MenuLook::default();
        l.apply("palette", &json!("ctp-auto"));
        l.apply("accent", &json!("peach"));
        let get = |l: &MenuLook, dark: bool, role: &str| l.resolve(dark).into_iter().find(|(r, _)| *r == role).unwrap().1;
        assert_eq!(get(&l, false, "bg"), "#EFF1F5");
        assert_eq!(get(&l, true, "bg"), "#1E1E2E");
        assert_eq!(get(&l, true, "border"), "#FAB387");
        assert_eq!(get(&l, false, "check"), "#FE640B");
        l.apply("darkFlavor", &json!("frappe"));
        assert_eq!(get(&l, true, "bg"), "#303446");
        let w = l.wire(true).unwrap();
        assert_eq!(w["dark"], json!(true));
        assert_eq!(w["opacity"], json!(0.9));
        assert!(w.get("radius").is_none());
    }

    #[test]
    fn colors_by_hand_win_and_a_preset_clears_them() {
        let mut l = MenuLook::default();
        l.apply("hover", &json!("#123456"));
        let w = l.wire(false).unwrap();
        assert_eq!(w, json!({ "hover": "#123456" }));
        l.apply("palette", &json!("nord"));
        assert!(l.colors.is_empty());
        l.apply("hover", &json!(""));
        assert!(l.colors.is_empty());
    }

    #[test]
    fn designs_are_found_again() {
        let mut l = MenuLook::default();
        for d in DESIGNS {
            l.apply("design", &json!(d.id));
            assert_eq!(l.design(), Some(d.id));
        }
        l.apply("radius", &json!(3.0));
        assert_eq!(l.design(), None);
        assert_eq!(l.wire(false).unwrap()["radius"], json!(3.0));
        l.apply("reset", &Value::Null);
        assert_eq!(l, MenuLook::default());
    }

    #[test]
    fn plain_colors_are_seen_on_glass() {
        let mut l = MenuLook::default();
        l.set_design(DESIGNS.iter().find(|d| d.glass).unwrap());
        for id in COLOR_PRESETS.iter().filter(|p| p.starts_with("plain-")) {
            l.set_palette(id);
            for dark in [true, false] {
                let c = l.menu_colors(dark);
                let of = |k: &str| c[k].as_str().unwrap().to_string();
                let bg = of("bg");
                let ch: Vec<i32> = [1, 3, 5].map(|i| i32::from_str_radix(&bg[i..i + 2], 16).unwrap()).into();
                assert!(ch.iter().max().unwrap() - ch.iter().min().unwrap() >= 40, "{id} {dark}: {bg} is nearly gray");
                assert!(contrast(&of("text"), &bg) >= 4.4 && contrast(&of("hoverText"), &of("hover")) >= 4.4, "{id} {dark}");
            }
        }
    }

    #[test]
    fn an_accent_is_the_palettes_own_unless_chosen() {
        let mut l = MenuLook::default();
        l.set_palette("plain-red");
        let p = l.palette_for(true);
        let w = || Some("#123456".to_string());
        assert_eq!((l.accent_in(p), accent_or(p, "", w())), ("", color_of(p, p.accents[0])));
        assert_eq!(accent_or(p, p.accents[1], w()), color_of(p, p.accents[1]));
        assert_eq!(accent_or(p, "windows", w()), "#123456");
        assert_eq!(accent_or(p, "windows", None), color_of(p, p.accents[0]));
        assert_eq!(accent_or(p, "#abcdef", w()), "#ABCDEF");
        // Another palette starts with its own again.
        l.accent = "windows".into();
        l.set_palette("plain-blue");
        assert_eq!(l.accent, "");
        // Windows' has Windows', or any color: for the check mark and the icons too.
        l.set_palette("windows");
        assert_eq!(l.wire(true), None);
        l.accent = "#ff8800".into();
        let wire = l.wire(true).unwrap();
        assert_eq!((&wire["check"], &wire["iconAccent"]), (&json!("#FF8800"), &json!("#FF8800")));
    }

    #[test]
    fn an_accent_stays_between_catppuccin_flavors_only() {
        let mut l = MenuLook::default();
        l.apply("palette", &json!("ctp-mocha"));
        l.apply("accent", &json!("peach"));
        l.apply("palette", &json!("ctp-latte"));
        assert_eq!(l.accent, "peach");
        l.apply("palette", &json!("nord"));
        assert_eq!(l.accent, "");
    }

    #[test]
    fn icon_accents_follow_the_accent_unless_set() {
        let mut l = MenuLook::default();
        assert_eq!(l.wire(false), None);
        l.apply("iconAccent", &json!("windows"));
        assert_eq!(l.wire(false).unwrap()["iconAccent"], json!("windows"));
        l.apply("iconAccent", &json!("#12ab34"));
        assert_eq!(l.wire(false).unwrap()["iconAccent"], json!("#12AB34"));
        l.apply("iconAccent", &json!(""));
        l.apply("palette", &json!("ctp-mocha"));
        assert!(l.wire(true).unwrap()["iconAccent"].as_str().is_some_and(is_hex));
    }

    #[test]
    fn outline_color_and_width_are_apart() {
        let mut l = MenuLook::default();
        l.apply("border", &json!("#FF0000"));
        l.apply("borderW", &json!(2.0));
        let w = l.wire(false).unwrap();
        assert_eq!(w["border"], json!("#FF0000"));
        assert_eq!(w["borderW"], json!(2.0));
    }

    #[test]
    fn menu_glyphs_and_text_read_on_each_preset() {
        for &id in COLOR_PRESETS.iter().skip(1) {
            let mut l = MenuLook::default();
            l.set_palette(id);
            for dark in [false, true] {
                for &accent in l.palette_for(dark).accents.iter().chain([&""]) {
                    l.accent = accent.into();
                    let wire = l.wire(dark).unwrap();
                    for fill in ["bg", "hover", "pressed"] {
                        let text = if fill == "bg" { "text" } else { "hoverText" };
                        for (role, min) in [(text, 4.5), ("check", 3.0), ("subtext", 3.0)] {
                            let ratio = contrast(wire[role].as_str().unwrap(), wire[fill].as_str().unwrap());
                            assert!(ratio >= min, "{id} {accent} {role} on {fill}: {ratio}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn opacity_works_with_windows_colors_when_blur_is_on() {
        let mut look = MenuLook::default();
        look.apply("opacity", &json!(0.6));
        assert_eq!(look.wire(false), Some(json!({ "opacity": 0.6 })));
        look.apply("blur", &json!(false));
        assert_eq!(look.wire(false), Some(json!({ "blur": false })));
        look.apply("blur", &json!(true));
        assert_eq!(look.wire(false), Some(json!({ "opacity": 0.6 })));
    }

    #[test]
    fn old_settings_read_as_default() {
        let l: MenuLook = serde_json::from_str("{}").unwrap();
        assert_eq!(l, MenuLook::default());
    }

    #[test]
    fn a_window_outline_comes_from_the_scheme_unless_set() {
        let mut w = crate::model::WindowLook::default();
        w.apply("palette", &json!("ctp-mocha"));
        w.apply("paletteAccent", &json!("peach"));
        let c = w.palette_look(&MenuLook::default()).unwrap().window_roles(true).unwrap();
        assert_eq!(c.border, "#FAB387");
        assert_eq!(w.outline_rgb(Some(&c)), "#FAB387");
        w.apply("outlineColor", &json!("#00ff00"));
        assert_eq!(w.outline_rgb(Some(&c)), "#00FF00");
        // (Kept when the scheme changes: it is not one of the scheme's colors.)
        w.apply("palette", &json!("nord"));
        assert_eq!(w.outline_color, "#00FF00");
        w.apply("outline", &json!(9));
        assert_eq!(w.outline, 4.0);
        w.apply("card", &json!("#123456"));
        let c = w.palette_look(&MenuLook::default()).unwrap().window_roles(true).unwrap();
        assert_eq!(c.card, "#123456");
        // Windows' colors: its accent.
        let w = crate::model::WindowLook::default();
        assert_eq!(w.outline_rgb(None), "");
    }

    #[test]
    fn highlights_and_dividers_stand_apart_in_every_scheme() {
        for id in COLOR_PRESETS.iter().filter(|p| **p != "windows") {
            for dark in [false, true] {
                let mut l = MenuLook::default();
                l.set_palette(id);
                let r: BTreeMap<&str, String> = l.resolve(dark).into_iter().collect();
                for (role, floor) in VISIBLE_FLOOR {
                    let c = contrast(&r[role], &r["bg"]);
                    assert!(c >= *floor - 0.01, "{id} dark={dark} {role}: {} on {} is {c:.2}", r[role], r["bg"]);
                }
            }
        }
    }

    #[test]
    fn a_color_set_by_hand_stays() {
        let mut l = MenuLook::default();
        l.set_palette("rosepine");
        l.colors.insert("hover".into(), "#1A1825".into());
        let r: BTreeMap<&str, String> = l.resolve(true).into_iter().collect();
        assert_eq!(r["hover"], "#1A1825");
        l.apply("separator", &json!("#AA6553"));
        let wire = l.wire(true).unwrap();
        assert_eq!(wire["customSeparator"], true);
        assert_eq!(wire["separator"], "#AA6553");
        l.apply("separator", &json!(""));
        assert!(l.wire(true).unwrap().get("customSeparator").is_none());
        // Windows' own look: nothing to move.
        assert!(MenuLook::default().resolve(true).iter().all(|(_, c)| c.is_empty()));
    }
}
