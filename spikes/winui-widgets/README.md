# Test: WinUI widgets under the boxes

Throwaway code. It answers one question before the widgets are rewritten: can one WinUI layer lie on
Explorer's desktop, under the boxes' surface, and work there? **Yes.**

Measured on 2026-12-26: Windows 11 build 26300, Ryzen 7 9800X3D, RX 7900 XTX, 2560 × 1440 at 100%,
Windows App SDK 2.7, Release.

| Checked | Result |
| --- | --- |
| WinUI layer above the wallpaper, under another process's surface, clear between the widgets | Works |
| Clicks through holes in the surface above (`SetWindowRgn`) | Works. A box lying over a widget gets its own clicks |
| Button, switch, slider, list, wheel, drop-down | Works |
| Typing, `ż` with AltGr, Tab | Works |
| After Win+D | Layer visible and usable |
| Explorer killed and started again | The layer is back 90 ms after Explorer says so |
| Blurred glass that follows what is behind it | Works |
| A Direct2D scene in a `SwapChainPanel` | Works |
| UI Automation, which Narrator uses | Reached from Explorer's desktop; button and switch can be pressed |
| The layer's process hangs for 3 s | Clicks on the box above arrive at once |
| Process start to first frame | 0.11 s, 0.17 s with a scene (not right after sign-in) |
| Processor time while nothing moves | 0 to 16 ms in 15 s |
| Processor time with a moving scene (30 frames a second) | 0.3 to 2% of one core |
| Private working set, six widgets | 44 to 58 MB; 57 to 82 MB with a scene; up to 110 MB after typing and a drop-down |
| The same 5 s after giving it back | 1 to 2 MB |
| Private bytes (all it has asked for) | 130 to 215 MB. Giving memory back does not lower this |
| Bluetooth headphones: connect, disconnect | Works from a normal app, each done when looked at 6 s later |
| Bluetooth headphones: battery | Windows had no value for the one pair tried |

Not checked: two screens, a live wallpaper, an input method (Japanese, Chinese), typing while the layer
hangs, the first start after sign-in, a device that does report its battery.

## What the real thing has to do

- `DesktopWindowXamlSource.Initialize` refuses a window that is already on the desktop ("Access is
  denied"). Make the window off the desktop, put WinUI in it, then move it there with `SetParent`.
- Set the clear `SystemBackdrop` after `Content`. Before it, WinUI crashes.
- No `WS_CLIPCHILDREN` on the layer's window, or the glass panes under WinUI are not drawn.
- When Explorer is killed, the layer gets no `WM_DESTROY`. Close the old source when making the new one.
- One graphics device for all scenes: each costs about 22 MB.
- `live.rs` must not take the layer for a live wallpaper once it covers the screen.

## Running it

`build.ps1` builds it (the packages come from the main checkout). `run.ps1`, `idle.ps1` and `memory.ps1`
stay behind the open windows. `input.ps1` and `hang.ps1` clear the desktop and use the mouse and
keyboard. `explorer.ps1` restarts Explorer. `--bt-connect` and `--bt-disconnect` act on every paired
pair of headphones and speakers.
