"""Icons of the widgets from Microsoft's Fluent System Icons (MIT license), as path data in Rust.

    python tools/art/fluent_icons.py

Writes crates/desktop/src/widgets/icons.rs, and shellhost/WeatherIcons.h for Settings (Windows' own
icon font has no rain, snow or fog). Add an icon here, never by hand there: its name in the code and its file (icons_regular.md and icons_filled.md in github.com/microsoft/fluentui-system-icons
list them). Outlined ("regular") for everything, "filled" only for what is on or plays."""
import concurrent.futures as cf, re, urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
FROM = "https://raw.githubusercontent.com/microsoft/fluentui-system-icons/main/"
ICONS = {
    "ADD": "add_20_regular", "ARROW_LEFT": "arrow_left_20_regular", "BLUETOOTH": "bluetooth_20_regular", "BRIGHTNESS": "brightness_high_20_regular",
    "CHART": "data_trending_20_regular", "CONTRAST": "dark_theme_20_filled", "CHEVRON_DOWN": "chevron_down_20_regular", "CHEVRON_LEFT": "chevron_left_20_regular",
    "CHEVRON_NEXT": "chevron_right_20_regular", "CHEVRON_RIGHT": "chevron_right_12_regular", "CHEVRON_UP": "chevron_up_20_regular", "CLIPBOARD": "clipboard_20_regular",
    "CLOCK": "clock_20_regular", "CLOCK_SMALL": "clock_16_regular", "CODE": "code_20_regular", "COPY": "copy_20_regular", "DELETE": "delete_20_regular", "DISMISS": "dismiss_16_regular", 
    "DOCUMENT": "document_20_regular", "EDIT": "edit_20_regular", "FILTER": "filter_20_regular", "IMAGE": "image_20_regular", "LINK": "link_20_regular", "LIST": "list_20_regular", "TEXT_T": "text_t_20_regular", "EJECT": "arrow_eject_20_regular", "EYE_OFF": "eye_off_20_regular", "GAMEPAD": "xbox_controller_20_regular", "HEADPHONES": "headphones_20_regular", 
    "IMAGES": "image_multiple_20_regular", "KEY": "key_20_regular", "KEYBOARD": "keyboard_20_regular", "LAPTOP": "laptop_20_regular", "LOCATION": "location_20_regular", "MOON": "weather_moon_20_regular", "MOON_ON": "weather_moon_20_filled",
    "MUSIC": "music_note_2_20_regular", "NEXT": "next_20_filled", "NOTE": "note_20_regular", "OPTIONS": "options_20_regular", "PAUSE": "pause_20_filled", "PEN": "pen_20_regular", "PHONE": "phone_20_regular",
    "PIN": "pin_20_regular", "PIN_ON": "pin_20_filled", "PLAY": "play_20_filled", "PREVIOUS": "previous_20_filled", "PULSE": "desktop_pulse_20_regular", "REFRESH": "arrow_clockwise_20_regular", "REPEAT": "arrow_repeat_all_16_regular",
    "SEARCH": "search_20_regular", "SPARKLE": "sparkle_20_regular", "SPEAKER_0": "speaker_0_20_regular", "SPEAKER_1": "speaker_1_20_regular", "SPEAKER_2": "speaker_2_20_regular", "SPEAKER_BOX": "speaker_box_20_regular",
    "SPEAKER_MUTE": "speaker_mute_20_regular", "TASKS": "task_list_ltr_20_regular", "USB_STICK": "usb_stick_20_regular", "WARNING": "warning_20_regular", "WATCH": "smartwatch_20_regular", "BATTERY_LOW": "battery_warning_20_regular",
}
# In the order of `Sky` in widgets/weather.rs.
WEATHER = [f"weather_{n}_20_regular" for n in ("sunny", "partly_cloudy_day", "cloudy", "fog", "drizzle", "rain", "snow", "thunderstorm")]
# Our own, 20 by 20: the arrows Windows' own calendar has are not in the list.
OWN = {
    # Two triangles beside each other: the next song and the one before, on glass.
    "BACKWARD": "M19 5.3C19 4.3 17.9 3.7 17.05 4.25L10.4 8.95C9.65 9.45 9.65 10.55 10.4 11.05L17.05 15.75C17.9 16.3 19 15.7 19 14.7V5.3ZM10 5.3C10 4.3 8.9 3.7 8.05 4.25L1.4 8.95C0.65 9.45 0.65 10.55 1.4 11.05L8.05 15.75C8.9 16.3 10 15.7 10 14.7V5.3Z",
    "CARET_DOWN": "M6.6 7H13.4C14 7 14.2 7.6 13.8 8.1L11.1 12.4C10.6 13.2 9.4 13.2 8.9 12.4L6.2 8.1C5.8 7.6 6 7 6.6 7Z",
    "CARET_LEFT": "M14 3.9C14 2.6 12.5 1.9 11.5 2.7L4.7 8.5C3.8 9.3 3.8 10.7 4.7 11.5L11.5 17.3C12.5 18.1 14 17.4 14 16.1Z",
    "CARET_RIGHT": "M6 3.9C6 2.6 7.5 1.9 8.5 2.7L15.3 8.5C16.2 9.3 16.2 10.7 15.3 11.5L8.5 17.3C7.5 18.1 6 17.4 6 16.1Z",
    "CARET_UP": "M6.6 13H13.4C14 13 14.2 12.4 13.8 11.9L11.1 7.6C10.6 6.8 9.4 6.8 8.9 7.6L6.2 11.9C5.8 12.4 6 13 6.6 13Z",
    "FORWARD": "M1 5.3C1 4.3 2.1 3.7 2.95 4.25L9.6 8.95C10.35 9.45 10.35 10.55 9.6 11.05L2.95 15.75C2.1 16.3 1 15.7 1 14.7V5.3ZM10 5.3C10 4.3 11.1 3.7 11.95 4.25L18.6 8.95C19.35 9.45 19.35 10.55 18.6 11.05L11.95 15.75C11.1 16.3 10 15.7 10 14.7V5.3Z",
}
BATTERY = [f"battery_{i}_20_regular" for i in range(11)]
HEAD = '''//! Icons from Microsoft's Fluent System Icons (github.com/microsoft/fluentui-system-icons, MIT
//! license), each at the size it was drawn for: the outlined ones, and the filled one of what is on.
//! Made by tools/art/fluent_icons.py: add one there.

use super::gfx;
use crate::app::App;
use deskboxes_render::{self as r, Color, Dc};

pub struct Icon {
    /// (Of the few that are not there: a glyph of Windows' own icon font.)
    d: &'static str,
    size: f32,
}

/// (Something else is drawn in its place.)
pub const NONE: Icon = Icon { size: 0.0, d: "" };
/// (Fluent System Icons have no mouse of its own.)
pub const MOUSE: Icon = Icon { size: 0.0, d: "\\u{E962}" };

impl App {
    /// `icon`, its square's middle at (`cx`, `cy`), on whole pixels (a line between two is a smudge).
    pub(crate) fn icon(&self, dc: &Dc, icon: &Icon, cx: f32, cy: f32, c: Color) -> r::R<()> {
        if c.a <= 0.0 {
            return Ok(());
        }
        if icon.size == 0.0 {
            return self.glyph(dc, icon.d, 16.0, cx, cy, c);
        }
        self.icon_sized(dc, icon, icon.size, cx, cy, c)
    }

    /// `icon` with its drawing starting in the pixel at `x`, whatever room its square has before it: never a
    /// faint one before that.
    pub(crate) fn icon_from(&self, dc: &Dc, icon: &Icon, x: f32, cy: f32, c: Color) -> r::R<()> {
        let (mut left, size) = (2.0, if icon.size > 0.0 { icon.size } else { 20.0 });
        if icon.size > 0.0 {
            left = unsafe { gfx::svg_path(&self.gpu.factory, icon.d, icon.size)?.g.GetBounds(None)? }.left;
        }
        let at = (x * self.scale).round() - (left * self.scale + 0.01).floor();
        self.icon(dc, icon, at / self.scale + size / 2.0, cy, c)
    }

    /// The same `size` large instead of as large as it was drawn.
    pub(crate) fn icon_sized(&self, dc: &Dc, icon: &Icon, size: f32, cx: f32, cy: f32, c: Color) -> r::R<()> {
        let g = gfx::svg_path(&self.gpu.factory, icon.d, icon.size)?;
        let whole = |v: f32| (v * self.scale).round() / self.scale;
        let k = whole(size) / icon.size;
        let at = windows_numerics::Matrix3x2 { M11: k, M12: 0.0, M21: 0.0, M22: k, M31: whole(cx - size / 2.0), M32: whole(cy - size / 2.0) };
        dc.moved(&at, || gfx::fill_c(dc, &g, c))
    }
}

/// How full a battery is (`percent`), in tenths.
pub fn battery(percent: u8) -> &'static Icon {
    &BATTERY[(usize::from(percent.min(100)) + 5) / 10]
}

'''
TAIL = '''
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_is_path_data_inside_its_square() {
        for (i, icon) in ALL.iter().chain(&BATTERY).enumerate() {
            let steps = gfx::svg_steps(icon.d).unwrap_or_else(|| panic!("icon {i}"));
            assert!(steps.len() > 3, "icon {i}");
            for s in steps {
                let (x, y) = match s {
                    gfx::Step::Move(x, y) | gfx::Step::Line(x, y) => (x, y),
                    gfx::Step::Quad([.., x, y]) => (x, y),
                    gfx::Step::Cubic([.., x, y]) => (x, y),
                    gfx::Step::Arc { to, .. } => to,
                    gfx::Step::Close => continue,
                };
                assert!((0.0..=icon.size).contains(&x) && (0.0..=icon.size).contains(&y), "icon {i}: {x}, {y}");
            }
        }
    }

    #[test]
    fn a_battery_has_an_icon_for_each_tenth() {
        let at = |p: u8| BATTERY.iter().position(|b| b.d == battery(p).d);
        assert_eq!([0, 4, 5, 50, 94, 95, 100, 255].map(at), [0, 0, 1, 5, 9, 10, 10, 10].map(Some));
    }
}
'''


def folder(f):
    """"arrow_eject_20_regular" is in "Arrow Eject"; a few names have capitals of their own."""
    words = re.sub(r"_\d+_(regular|filled)$", "", f).split("_")
    return " ".join(w.capitalize() if w != "ltr" else "LTR" for w in words)


def apart(d):
    """`d` with a space around every number, as XAML's reader wants it (an arc's two flags are one digit each)."""
    out = []
    for c, rest in re.findall(r"([a-zA-Z])([^a-zA-Z]*)", d):
        number = r"[-+]?(?:\d+\.?\d*|\.\d+)"
        if c in "aA":
            n = [x for arc in re.findall(rf"({number})[\s,]*({number})[\s,]*({number})[\s,]*([01])[\s,]*([01])[\s,]*({number})[\s,]*({number})", rest) for x in arc]
        else:
            n = re.findall(number, rest)
        out.append(" ".join([c, *n]))
    return " ".join(out)


def load(f, xaml=False):
    name = folder(f)
    for n in dict.fromkeys((name, name.replace("LTR", "Ltr"), name.replace(" LTR", ""))):
        try:
            s = urllib.request.urlopen(FROM + "assets/" + n.replace(" ", "%20") + f"/SVG/ic_fluent_{f}.svg").read().decode()
            break
        except urllib.error.HTTPError:
            continue
    else:
        raise SystemExit(f"not in the list: {f} ({name})")
    d, box = re.findall(r'<path d="([^"]+)"', s), re.search(r'viewBox="0 0 (\d+) (\d+)"', s)
    assert d and box[1] == box[2] and "evenodd" not in s, f
    if xaml:
        return "F1 " + " ".join(map(apart, d))
    return f'Icon {{ size: {box[1]}.0, d: "{" ".join(d)}" }}'


if __name__ == "__main__":
    with cf.ThreadPoolExecutor(8) as pool:
        made = dict(zip([*ICONS.values(), *BATTERY], pool.map(load, [*ICONS.values(), *BATTERY])))
    out = HEAD + "".join(f"/// `{f}`\npub const {n}: Icon = {made[f]};\n" for n, f in sorted(ICONS.items()))
    out += "".join(f'/// (Ours.)\npub const {n}: Icon = Icon {{ size: 20.0, d: "{d}" }};\n' for n, d in OWN.items())
    out += "/// `battery_0_20_regular` to `battery_10_20_regular`\nconst BATTERY: [Icon; 11] = [\n" + "".join(f"    {made[f]},\n" for f in BATTERY) + "];\n"
    out += f"#[cfg(test)]\nconst ALL: [Icon; {len(ICONS) + len(OWN)}] = [{', '.join(sorted([*ICONS, *OWN]))}];\n"
    (ROOT / "crates/desktop/src/widgets/icons.rs").write_bytes((out + TAIL).replace("\n", "\r\n").encode())
    head = "// The weathers' icons in Settings, from Microsoft's Fluent System Icons (MIT license), 20 by 20.\n// Made by tools/art/fluent_icons.py.\n#pragma once\n\nconstexpr const wchar_t* kWeatherIcons[] = {\n"
    rows = "".join(f'    L"{load(f, True)}", // {f}\n' for f in WEATHER)
    (ROOT / "shellhost/WeatherIcons.h").write_bytes((head + rows + "};\n").replace("\n", "\r\n").encode())
    print(len(made) + len(WEATHER), "icons")
