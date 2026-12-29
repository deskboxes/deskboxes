"""The symbols of menus on glass: a few of Lucide's (ISC license, tools/art/lucide/LICENSE), as a font, so that they
take the color of the row they are in.

    pip install fonttools
    python tools/art/symbols.py <lucide.ttf> <info.json>      (from the npm package lucide-static, folder font)

Writes res/fonts/DeskboxesSymbols.ttf and shellhost/MenuSymbols.h."""
import json, sys
from pathlib import Path
from fontTools import subset
from fontTools.ttLib import TTFont

ROOT = Path(__file__).resolve().parents[2]
# By the name of Explorer's own picture of an entry, or by an entry's name.
ENTRIES = {
    "open": "square-arrow-out-up-right", "explore": "folder-open", "delete": "trash-2", "windows.recycle": "trash-2", "windows.ribbondelete": "trash-2", "cut": "scissors", "windows.cut": "scissors",
    "copy": "copy", "windows.copy": "copy", "paste": "clipboard-paste", "windows.paste": "clipboard-paste", "pastelink": "link", "windows.pasteshortcut": "link", "link": "corner-up-right",
    "rename": "pencil", "windows.rename": "pencil", "windows.modernshare": "share", "sendto": "send", "windows.sendto": "send", "copyaspath": "link", "windows.copyaspath": "link",
    "windows.compressto": "archive", "windows.zip.action": "archive", "windows.compressedfile.extract": "package-open", "extract": "package-open", "pintohome": "star", "pintohomefile": "star", "windows.pintohome": "star", "windows.pintohomefile": "star",
    "unpinfromhome": "star-off", "windows.unpinfromhome": "star-off", "pintostartscreen": "pin", "unpinfromstartscreen": "pin-off", "windows.unpinfromstartscreen": "pin-off", "properties": "info", "windows.properties": "info",
    "windows.extensionsflyout": "puzzle", "windows.customizemenu": "sliders-horizontal", "rotate90": "rotate-cw", "windows.rotate90": "rotate-cw", "rotate270": "rotate-ccw", "windows.rotate270": "rotate-ccw",
    "setdesktopwallpaper": "image", "windows.setdesktopwallpaper": "image", "nextdesktopimage": "images", "windows.nextdesktopimage": "images", "windows.nextwallpaper": "images", "runas": "shield", "runasadmin": "shield", "edit": "square-pen",
    "print": "printer", "new": "plus", "windows.newitem": "plus", "newfolder": "folder-plus", "undo": "undo-2", "windows.undo": "undo-2", "redo": "redo-2", "windows.redo": "redo-2", "refresh": "refresh-cw", "windows.refresh": "refresh-cw",
    "personalize": "paintbrush", "displaysettings": "monitor", "view": "layout-grid", "sortby": "arrow-up-down", "opennewwindow": "app-window", "windows.opennewwindow": "app-window", "windows.openinnewwindow": "app-window", "opennewtab": "app-window",
    "windows.opennewtab": "app-window", "opencontaining": "folder-open", "windows.shortcut.opencontaining": "folder-open", "windows.openfolder": "folder", "empty": "trash", "windows.recyclebin.empty": "trash", "undelete": "undo-2",
    "windows.recyclebin.restoreall": "undo-2", "windows.recyclebin.restoreitems": "undo-2", "windows.mapnetworkdrive": "hard-drive", "windows.disconnectnetworkdrive": "unplug", "windows.mount": "disc", "mount": "disc", "windows.eject": "disc",
    "windows.diskformat": "hard-drive", "windows.cleanup": "sparkles", "windows.powershell.run": "play", "play": "play", "windows.install": "download", "windows.askchat": "sparkles", "windows.aiactions": "sparkles", "windows.sendtomyphone": "smartphone",
    "expandtoclassic": "ellipsis", "windows.showoptions": "ellipsis", "windows.folderoptions": "settings", "windows.preview": "eye", "preview": "eye", "windows.showhiddenfiles": "eye", "windows.selectall": "list-checks",
    "dbx.menu": "layout-dashboard", "dbx.viewmenu": "layout-grid", "dbx.sortbymenu": "arrow-up-down", "dbx.folderup": "arrow-left", "dbx.renamebox": "pencil", "dbx.opennewtab": "app-window", "dbx.asfolderbox": "folder-input",
}
# Deskboxes' own entries, by their glyph in Segoe Fluent Icons.
GLYPHS = {
    0xE710: "plus", 0xE74D: "trash-2", 0xE711: "x", 0xE8A7: "app-window", 0xE8B7: "folder", 0xE72E: "lock", 0xE785: "lock-open", 0xE721: "search", 0xE8A9: "layout-grid", 0xE73E: "check", 0xE72C: "refresh-cw",
    0xE72B: "arrow-left", 0xE718: "pin", 0xE712: "ellipsis", 0xED25: "folder-open", 0xECA5: "layout-dashboard", 0xE8C8: "copy", 0xE8AC: "pencil", 0xE893: "skip-forward", 0xE74B: "arrow-down", 0xE74A: "arrow-up", 0xE70F: "pencil",
    0xED1A: "eye-off", 0xEC50: "folder-open", 0xE8FD: "list", 0xE8E5: "folder-open", 0xE8DE: "folder-input", 0xE8CB: "arrow-up-down", 0xE8BB: "x", 0xE8B9: "image", 0xE8AB: "arrow-left-right", 0xE8A0: "panel-right",
    0xE894: "eraser", 0xE892: "skip-back", 0xE890: "layout-grid", 0xE823: "clock", 0xE7F4: "monitor", 0xE7E8: "power", 0xE7C3: "file", 0xE77A: "pin-off", 0xE769: "pause", 0xE768: "play", 0xE740: "maximize-2",
    0xE71C: "list-filter", 0xE71B: "link", 0xE713: "settings", 0xE707: "map-pin", 0xE702: "bluetooth", 0xE790: "palette", 0xE77F: "clipboard-paste", 0xE8C6: "scissors", 0xE7A7: "undo-2", 0xE7A6: "redo-2", 0xE946: "info",
    0xE771: "paintbrush", 0xE7C4: "square-stack", 0xE81E: "layers", 0xE8C1: "languages", 0xE787: "calendar", 0xE8F1: "library", 0xE74E: "save", 0xE777: "rotate-ccw",
}


def main(ttf, info):
    names = {n: int(v["encodedCode"].lstrip("\\"), 16) for n, v in json.loads(Path(info).read_text(encoding="utf8")).items()}
    used = sorted({*ENTRIES.values(), *GLYPHS.values()})
    missing = [n for n in used if n not in names]
    assert not missing, missing
    font = TTFont(ttf)
    # (Only for typing an icon by its name, and broken in 1.96.)
    if "GSUB" in font:
        del font["GSUB"]
    o = subset.Options()
    o.glyph_names, o.notdef_outline, o.name_IDs, o.layout_features = False, True, ["*"], []
    s = subset.Subsetter(o)
    s.populate(unicodes=[names[n] for n in used])
    s.subset(font)
    for r in font["name"].names:
        if r.nameID in (1, 3, 4, 6, 16):
            r.string = "DeskboxesSymbols" if r.nameID == 6 else "Deskboxes Symbols"
    out = ROOT / "res/fonts/DeskboxesSymbols.ttf"
    font.save(out)
    lines = ["// Made by tools/art/symbols.py: the symbols of menus on glass (Lucide, ISC license).", "#pragma once", "#include <cstdint>", "#include <map>", "#include <string_view>", "", "namespace dbx", "{",
             "    inline const std::map<std::wstring_view, wchar_t> kEntrySymbols = {"]
    lines += [f'        {{ L"{k}", 0x{names[v]:04X} }}, // {v}' for k, v in sorted(ENTRIES.items())]
    lines += ["    };", "    inline const std::map<wchar_t, wchar_t> kGlyphSymbols = {"]
    lines += [f"        {{ (wchar_t)0x{k:04X}, 0x{names[v]:04X} }}, // {v}" for k, v in sorted(GLYPHS.items())]
    lines += ["    };", "}", ""]
    (ROOT / "shellhost/MenuSymbols.h").write_text("\n".join(lines), encoding="utf8", newline="\r\n")
    print(len(used), "symbols,", out.stat().st_size, "bytes")


if __name__ == "__main__":
    main(*sys.argv[1:3])
