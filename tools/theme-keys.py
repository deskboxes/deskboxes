# Makes shellhost/NeutralKeys.h from WinUI's generic.xaml: every theme brush whose color is a
# gray (Windows' neutral fills, strokes and text; acrylic ones by their tint) with its dark and
# light values. The Settings window recolors them for a color preset (Settings.cpp
# ApplyWindowLook): a brush built in generic.xaml keeps its color, so each key that reaches one is
# put again in the window's own resources.
#
#   python tools/theme-keys.py
import re
from pathlib import Path

root = Path(__file__).resolve().parent.parent
src = root / 'shellhost/packages/Microsoft.WindowsAppSDK.WinUI.2.7.0/lib/native/Microsoft.UI/Themes/generic.xaml'
lines = src.read_text(encoding='utf-8').splitlines()

def theme(name):
    """The lines of a top-level theme dictionary."""
    start = next(i for i, l in enumerate(lines) if l == f'        <ResourceDictionary x:Key="{name}">')
    end = next(i for i in range(start + 1, len(lines)) if lines[i] == '        </ResourceDictionary>')
    return lines[start + 1:end]

COLOR = re.compile(r'<Color x:Key="(\w+)">#([0-9A-Fa-f]{6,8})</Color>')
BRUSH = re.compile(r'<SolidColorBrush x:Key="(\w+)" Color="(?:\{(?:Static|Theme)Resource (\w+)\}|#([0-9A-Fa-f]{6,8}))"\s*(?:Opacity="([\d.]+)")?\s*/>')
# An acrylic brush (flyouts, menus): recolored as a solid one of its tint.
ACRYLIC = re.compile(r'<AcrylicBrush x:Key="(\w+)" TintColor="(?:\{(?:Static|Theme)Resource (\w+)\}|#([0-9A-Fa-f]{6,8}))"')
ALIAS = re.compile(r'<StaticResource x:Key="(\w+)" ResourceKey="(\w+)"\s*/>')

def argb(h):
    h = h.upper()
    return int(h if len(h) == 8 else 'FF' + h, 16)

def gray(c):
    r, g, b = (c >> 16) & 255, (c >> 8) & 255, c & 255
    return r == g == b

def keys(name):
    colors, brushes, aliases = {}, {}, {}
    for l in theme(name):
        if m := COLOR.search(l):
            colors[m[1]] = argb(m[2])
        elif m := BRUSH.search(l):
            c = colors.get(m[2]) if m[2] else argb(m[3])
            if c is not None and m[4]:
                c = (round(((c >> 24) & 255) * float(m[4])) << 24) | (c & 0xFFFFFF)
            brushes[m[1]] = c
        elif m := ACRYLIC.search(l):
            c = colors.get(m[2]) if m[2] else argb(m[3])
            brushes[m[1]] = None if c is None else c | 0xFF000000
        elif m := ALIAS.search(l):
            aliases[m[1]] = m[2]
    # Each key: its color and the brush it comes to (itself, or an alias's last target).
    out = {k: (c, k) for k, c in brushes.items() if c is not None and gray(c)}
    for k in aliases:
        t, n = k, 0
        while t in aliases and n < 8:
            t, n = aliases[t], n + 1
        if out.get(t) is not None:
            out[k] = out[t]
    return out

dark, light = keys('Default'), keys('Light')
names = sorted(set(dark) | set(light))
def row(k):
    base = (dark.get(k) or light.get(k))[1]
    return f'    {{ L"{k}", L"{base}", 0x{dark.get(k, (0,))[0]:08X}u, 0x{light.get(k, (0,))[0]:08X}u }},'
body = '\n'.join(row(k) for k in names)
out = root / 'shellhost/NeutralKeys.h'
out.write_text(f'''// Made by tools/theme-keys.py from WinUI 2.7.0 generic.xaml: the theme brushes whose color is a
// gray, the brush each comes to (itself, or an alias's target), and their dark and light colors
// (0: not a gray in that theme). Settings.cpp ApplyWindowLook gives each a color preset's tone of
// it, or a color set by hand for its brush.
#pragma once
struct NeutralKey {{ const wchar_t* key; const wchar_t* base; unsigned dark, light; }};
static const NeutralKey kNeutralKeys[] = {{
{body}
}};
''', encoding='utf-8', newline='\n')
print(f'{len(names)} keys -> {out}')
