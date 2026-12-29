# Third-party notices

Deskboxes is built from the components below. The versions are those in `Cargo.lock` and
`shellhost/packages.config` at the time of writing (2026-11-19). The full license texts ship
with each package. For Rust crates they are in the crate sources fetched by cargo; for NuGet
packages they are under `shellhost/packages/<package>/`. A release package must include those
texts next to the binaries.

No GPL/LGPL or other copyleft component is used.

## Weather artwork

The weather widget's Moon image is adapted from a waxing gibbous frame by
NASA Scientific Visualization Studio. [Moon Phase and Libration, 2026](https://svs.gsfc.nasa.gov/5587/)

The weather widget's forecast symbols are Meteocons (the "fill" style of
[@meteocons/svg-static](https://github.com/basmilius/meteocons)), drawn as PNG pictures
(`tools/art/meteocons.py`). MIT License, Copyright (c) 2020-present Bas Milius. The MIT
License's text is under Lucent below.

## Rust crates (core `deskboxes.exe`, `deskboxes-watchdog.exe`, `deskboxes-setup.exe`, tools)

| Crate | Version | License | Source |
|---|---|---|---|
| windows, windows-core, windows-result, windows-strings, windows-link, windows-implement, windows-interface, windows-collections, windows-future, windows-threading | 0.62.2 / 0.62.2 / 0.4.1 / 0.5.1 / 0.2.1 / 0.60.2 / 0.59.3 / 0.3.2 / 0.3.2 / 0.2.1 | MIT OR Apache-2.0 | https://github.com/microsoft/windows-rs |
| windows-numerics | 0.3.1 | MIT OR Apache-2.0 | https://github.com/microsoft/windows-rs |
| serde, serde_core, serde_derive | 1.0.229 | MIT OR Apache-2.0 | https://github.com/serde-rs/serde |
| serde_json | 1.0.154 | MIT OR Apache-2.0 | https://github.com/serde-rs/json |
| log | 0.4.35 | MIT OR Apache-2.0 | https://github.com/rust-lang/log |
| itoa | 1.0.19 | MIT OR Apache-2.0 | https://github.com/dtolnay/itoa |
| zmij | 1.0.23 | MIT | https://github.com/dtolnay/zmij |
| memchr | 2.8.3 | Unlicense OR MIT | https://github.com/BurntSushi/memchr |
| proc-macro2, quote, syn (2.x and 3.x), unicode-ident | 1.0.107, 1.0.47, 2.0.119 / 3.0.10, 1.0.27 | MIT OR Apache-2.0 (unicode-ident: also Unicode-3.0) | https://github.com/dtolnay | 

proc-macro2, quote, syn and unicode-ident are build-time only (procedural macros); they are
not in the shipped binaries.

## C++ shell host (`deskboxes-shellhost.exe`)

| Package | Version | License | Shipped? |
|---|---|---|---|
| Microsoft.Windows.CppWinRT | 3.0.260818.1 | MIT | build-time only (headers and code generator) |
| Microsoft.WindowsAppSDK.Base / Foundation / InteractiveExperiences / WinUI / Runtime | 2.7.0 | Microsoft Software License Terms, "Microsoft Windows App SDK" | yes: the self-contained runtime DLLs, .winmd and .pri files next to the host |
| Microsoft.Web.WebView2 | 1.0.3719.77 | BSD-style (Microsoft) | yes: `Microsoft.Web.WebView2.Core.dll` is copied in by the Windows App SDK; Deskboxes does not use WebView2 |
| Microsoft.Windows.SDK.BuildTools, Microsoft.Windows.SDK.BuildTools.MSIX | 10.0.26100.4654, 1.7.251221100 | Microsoft SDK license terms | build-time only |

On the Windows App SDK license: it is not an open-source license. Its section 3,
"Distributable code", permits redistributing every file the NuGet package places next to the
application ("binplaced"), in self-contained deployments too. The redistributor must add
significant primary functionality, must not use Microsoft's trademarks to market the app, and
must indemnify Microsoft as section 3(b) states. The spec (§1.5) requires this choice: Windows
App SDK 2.7, self-contained. The package's `NOTICE.txt` files list further components inside
the runtime. They must ship with a release.

### Welcome hero (`shellhost/WelcomeHero.h`)

The Settings window's Welcome animation is ported to C++/WinRT from the Welcome hero in
Microsoft PowerToys' Settings (`src/settings-ui/Settings.UI/Controls/WelcomeHero*`,
https://github.com/microsoft/PowerToys). Its layout, timeline, colors and pointer math come from
there; the brand colors, the logo and the icons are Deskboxes' own. PowerToys is under the MIT
license:

> MIT License
>
> Copyright (c) Microsoft Corporation. All rights reserved.
>
> Permission is hereby granted, free of charge, to any person obtaining a copy of this software
> and associated documentation files (the "Software"), to deal in the Software without
> restriction, including without limitation the rights to use, copy, modify, merge, publish,
> distribute, sublicense, and/or sell copies of the Software, and to permit persons to whom the
> Software is furnished to do so, subject to the following conditions:
>
> The above copyright notice and this permission notice shall be included in all copies or
> substantial portions of the Software.
>
> THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING
> BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND
> NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM,
> DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
> OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.

## Microsoft Visual C++ runtime (installer)

| Files | Version | License | Shipped? |
|---|---|---|---|
| msvcp140.dll, vcruntime140.dll, vcruntime140_1.dll | 14.44.35211.0 | Visual Studio 2022 license terms, "Distributable Code" (the files listed in the Build Tools' `redist.txt`) | yes: app-local, next to the binaries, copied by `build.ps1 -Installer` from `VC\Redist\MSVC\<version>\x64\Microsoft.VC143.CRT` |

`deskboxes-setup.exe` itself links the runtime statically. The same distributable-code
conditions apply as for the Windows App SDK above (significant primary functionality, no
Microsoft trademarks in marketing).

## Windows components used at run time (not redistributed)

These are part of Windows and are called through public APIs. Deskboxes does not ship them:
Direct2D, DirectWrite, Direct3D 11, DirectComposition, WIC, the Shell (IShellItem,
IContextMenu, IExplorerCommand, IFileOperation, IDesktopWallpaper, IFolderView2), OLE drag and
drop, UI Automation (test tools only), and the Compression API (`cabinet.dll`, installer).


## WinUI and Fluent System Icons

Mica, Acrylic and the controls of the desktop widgets (`crates/render/src/material.rs`,
`crates/desktop/src/widgets/win.rs`) are written after WinUI's source
([microsoft-ui-xaml](https://github.com/microsoft/microsoft-ui-xaml)): its recipe for the materials,
and the sizes, colors, states and timing of its controls. The icons in
`crates/desktop/src/widgets/icons.rs` are from
[Fluent System Icons](https://github.com/microsoft/fluentui-system-icons). Both are under the MIT
License, Copyright (c) Microsoft Corporation (the icons: Copyright (c) 2020 Microsoft Corporation).
Its text is under Welcome hero above.

## Lucent

Parts of the desktop widgets adapt code from [Lucent](https://github.com/Ayoub-Yone/Lucent).

> MIT License
>
> Copyright (c) 2026 Ayoub-Yone
>
> Permission is hereby granted, free of charge, to any person obtaining a copy
> of this software and associated documentation files (the "Software"), to deal
> in the Software without restriction, including without limitation the rights
> to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
> copies of the Software, and to permit persons to whom the Software is
> furnished to do so, subject to the following conditions:
>
> The above copyright notice and this permission notice shall be included in all
> copies or substantial portions of the Software.
>
> THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
> IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
> FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
> AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
> LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
> OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
> SOFTWARE.

## Glass

The Glass material and its lens (`crates/render/src/liquid.rs`, `liquid.hlsl`, `crates/desktop/src/lens.rs`,
`pace.rs`) use steps, sizes and springs from
[UiUi](https://github.com/ktiays/UiUi), Copyright (c) 2026 ktiays, and
[liquid_glass_widgets](https://github.com/sdegenaar/liquid_glass_widgets), Copyright (c) 2024–2026 Sebastian
Degenaar. Both are under the MIT License.

> MIT License
>
> Copyright (c) 2026 ktiays, 2024–2026 Sebastian Degenaar
>
> Permission is hereby granted, free of charge, to any person obtaining a copy
> of this software and associated documentation files (the "Software"), to deal
> in the Software without restriction, including without limitation the rights
> to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
> copies of the Software, and to permit persons to whom the Software is
> furnished to do so, subject to the following conditions:
>
> The above copyright notice and this permission notice shall be included in all
> copies or substantial portions of the Software.
>
> THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
> IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
> FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
> AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
> LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
> OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
> SOFTWARE.

## Lucide

The icons of context menus in the Glass design (`res/fonts/DeskboxesSymbols.ttf`, made by `tools/art/symbols.py`) are
from [Lucide](https://github.com/lucide-icons/lucide).

> ISC License
>
> Copyright (c) 2026 Lucide Icons and Contributors
>
> Permission to use, copy, modify, and/or distribute this software for any
> purpose with or without fee is hereby granted, provided that the above
> copyright notice and this permission notice appear in all copies.
>
> THE SOFTWARE IS PROVIDED "AS IS" AND THE AUTHOR DISCLAIMS ALL WARRANTIES
> WITH REGARD TO THIS SOFTWARE INCLUDING ALL IMPLIED WARRANTIES OF
> MERCHANTABILITY AND FITNESS. IN NO EVENT SHALL THE AUTHOR BE LIABLE FOR
> ANY SPECIAL, DIRECT, INDIRECT, OR CONSEQUENTIAL DAMAGES OR ANY DAMAGES
> WHATSOEVER RESULTING FROM LOSS OF USE, DATA OR PROFITS, WHETHER IN AN
> ACTION OF CONTRACT, NEGLIGENCE OR OTHER TORTIOUS ACTION, ARISING OUT OF
> OR IN CONNECTION WITH THE USE OR PERFORMANCE OF THIS SOFTWARE.
>
> ---
>
> The following Lucide icons are derived from the Feather project:
>
> airplay, alert-circle, alert-octagon, alert-triangle, aperture, arrow-down-circle, arrow-down-left, arrow-down-right, arrow-down, arrow-left-circle, arrow-left, arrow-right-circle, arrow-right, arrow-up-circle, arrow-up-left, arrow-up-right, arrow-up, at-sign, calendar, cast, check, chevron-down, chevron-left, chevron-right, chevron-up, chevrons-down, chevrons-left, chevrons-right, chevrons-up, circle, clipboard, clock, code, columns, command, compass, corner-down-left, corner-down-right, corner-left-down, corner-left-up, corner-right-down, corner-right-up, corner-up-left, corner-up-right, crosshair, database, divide-circle, divide-square, dollar-sign, download, external-link, feather, frown, hash, headphones, help-circle, info, italic, key, layout, life-buoy, link-2, link, loader, lock, log-in, log-out, maximize, meh, minimize, minimize-2, minus-circle, minus-square, minus, monitor, moon, more-horizontal, more-vertical, move, music, navigation-2, navigation, octagon, pause-circle, percent, plus-circle, plus-square, plus, power, radio, rss, search, server, share, shopping-bag, sidebar, smartphone, smile, square, table-2, tablet, target, terminal, trash-2, trash, triangle, tv, type, upload, x-circle, x-octagon, x-square, x, zoom-in, zoom-out
>
> The MIT License (MIT) (for the icons listed above)
>
> Copyright (c) 2013-present Cole Bemis
>
> Permission is hereby granted, free of charge, to any person obtaining a copy
> of this software and associated documentation files (the "Software"), to deal
> in the Software without restriction, including without limitation the rights
> to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
> copies of the Software, and to permit persons to whom the Software is
> furnished to do so, subject to the following conditions:
>
> The above copyright notice and this permission notice shall be included in all
> copies or substantial portions of the Software.
>
> THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
> IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
> FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
> AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
> LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
> OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
> SOFTWARE.

## Trademarks

Windows, Windows 11, Explorer and WinUI are trademarks of Microsoft. Deskboxes is an
independent clean-room program. It is not affiliated with, or derived from, any other desktop
organizer.
