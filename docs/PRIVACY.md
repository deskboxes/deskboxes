# Privacy

Deskboxes works on your PC. It sends nothing about your desktop, your files or how you use it. The **usage ping** described here is sent only if you choose to share it (beta versions always send it). **Update checks are counted** by version, without an ID.

## Counted update checks

Once a day Deskboxes looks for a new version. That request goes to a Cloudflare Worker operated by Deskboxes, which adds one to that day's number of checks for your version and sends the request on to GitHub. This shows about how many copies of each version are in use.

- **What it is told:** the Deskboxes version (`Deskboxes-Updater/0.2.0`), which GitHub is told as well. No ID, cookies or anything else.
- **What is kept:** one number per UTC date and version, such as "2026-12-24, 0.2.0: 31". Nothing in it is about you, so these numbers are kept without a time limit.
- **Your IP address:** Cloudflare receives it as part of the connection, as GitHub does. The Worker does not store it.
- **How to turn it off:** turn off **Settings › Updates › Update automatically**. "Check now" asks GitHub directly and isn't counted.
- **If the Worker doesn't answer,** Deskboxes asks GitHub directly.
- **Legal basis:** the legitimate interest in knowing how many copies of each version are in use (GDPR Article 6(1)(f)). You can object by turning it off as above.

## The usage ping

Deskboxes is made by one person (GitHub user [ffuzze](https://github.com/ffuzze)), who decides what is sent and why. Pings count active installations by Deskboxes version and count new installations that share it. Unlike the update checks, they also show whether it is the same copies that come back.

### What is sent

Once a day, while Deskboxes is running and the ping is on, this and nothing else:

```json
{"id":"fa332f51-b0f4-4517-8709-eed2203403ea","version":"0.2.0"}
```

- `id` is a random number (a UUID) made on your PC when you turn the ping on. It isn't made from anything about you or your PC.
- `version` is the Deskboxes version.

If you turn the ping on in the installer, one more message is sent when the installation finishes, so new installs can be counted:

```json
{"id":"fa332f51-b0f4-4517-8709-eed2203403ea","version":"0.2.0","event":"installed"}
```

The messages go over HTTPS to a Cloudflare Worker operated by Deskboxes. The message includes no file names, hardware or Windows information, user name, language, or settings. Cloudflare receives your IP address as part of the connection. The Worker does not store it in the ping database.

**Settings › General › See what's sent** shows the exact message your copy sends.

### When it is sent

Only after you say yes, in one of these places:

- **The installer:** a page with two buttons alike, Share and Don't share.
- **After an update from an older version:** one question, with Share and Don't share. Closing it counts as no. If you say no, you aren't asked again.
- **Settings › General › Daily usage ping.**

A quiet or automatic installation never turns it on. Copies that run from a build folder never send it.

### How to turn it off

**Settings › General › Daily usage ping.** Turning it off stops the pings at once and deletes the ID from your PC. If you turn it on again, a new ID is made, which can't be connected to the old one.

Turning it off doesn't change anything else in Deskboxes. Uninstalling with "Also remove my boxes and settings" deletes the ID too.

### Where the ID is kept

In `%APPDATA%\Deskboxes\settings.json`, only while the ping is on. Between the installer and the first start of Deskboxes it is in the registry (`HKCU\Software\Deskboxes`). Exports (Settings › Saved layouts) don't contain it. When the last ping was sent is kept in `%LOCALAPPDATA%\Deskboxes\update\last-ping`.

Cloudflare D1 stores the ID, version, event type, and UTC date in the European Union. Each day, the collector removes rows older than the last 30 UTC dates from the live database.

### Legal basis and your rights

The ping is sent on the basis of your consent (GDPR Article 6(1)(a)), which you can withdraw at any time in Settings. To have what was stored under your ID deleted, or to ask anything about it, open a [discussion](https://github.com/deskboxes/deskboxes/discussions) or contact [ffuzze](https://github.com/ffuzze) on GitHub, with the ID that **See what's sent** shows. Copy it before you turn the ping off. You can also complain to your data protection authority (in Poland, [UODO](https://uodo.gov.pl)).

## Beta versions

Beta versions are unfinished, so they come with the usage ping and a count of crashes. **Settings › Updates › Get beta versions** says so in its warning before it turns on; turning betas on is your yes to both.

### What a beta sends

Once a day, the usage ping with how many times each part of Deskboxes crashed since the last ping:

```json
{"id":"fa332f51-b0f4-4517-8709-eed2203403ea","version":"0.3.0-beta.2","crashes":{"desktop":0,"menus":1,"settings":0}}
```

- `desktop`: the desktop (the boxes) closed by itself or stopped answering and was restarted.
- `menus` and `settings`: the part that shows the menus, or the Settings window, closed by itself.
- `widgets`: only in 0.3.0 beta 1, whose Bluetooth widget had a part of its own.

Nothing else: no crash details, file names, logs or settings. The counts are kept on your PC in `%LOCALAPPDATA%\Deskboxes\update\crashes-desktop`, `crashes-menus` and `crashes-settings` until they're sent. They start from zero when betas are turned on, and a regular version never sends them.

The collector adds up each ID's counts per UTC date and removes them with the rest of the ping after 30 days.

### How to stop it

Turn off **Settings › Updates › Get beta versions**. That stops sending crash counts at once, and turns the ping off and deletes the ID if betas turned it on. If you had the ping on before, it stays on without crash counts. While betas are on, the ping's own switch is locked on. You keep the beta until the next regular version is out, then move to it.

## Other network requests

| What | Where to | When |
| --- | --- | --- |
| Update check, downloading an update | GitHub, the daily check by way of the Deskboxes Worker that [counts it](#counted-update-checks) | Once a day; turn it off in Settings › Updates |
| Weather widget | [MSN](https://www.msn.com/weather) (Microsoft), and [Open-Meteo](https://open-meteo.com) when MSN does not answer; or the source chosen in Settings › Widgets › Data sources: Open-Meteo, [MET Norway](https://api.met.no) or an Open-Meteo server you name | While the widget is used; it sends the position of the place you chose |
| City search (clock and weather widgets) | Open-Meteo | When you search; it sends what you type |
| Lyrics in the Now playing widget | [LRCLIB](https://lrclib.net); [lrc.red](https://lrc.red) and NetEase Cloud Music (music.163.com, in China) for the time of each word, or, with "Word by word" off, only when LRCLIB does not have the song's words well timed | On in Now playing widgets you add, off in those added before 0.3.0 beta 2 until you turn it on. Only the large size shows lyrics and asks for them, once per song; turn off Lyrics in the widget's settings to stop that. It sends the song's title and artist (and to LRCLIB its length). Browsers don't tell videos from songs, so a video's title and channel are sent too |
| Stocks widget | Nothing until you choose a source in Settings › Widgets › Data sources: [Twelve Data](https://twelvedata.com) or [Finnhub](https://finnhub.io) with your own free key, or Yahoo Finance | While the widget is used; it sends your symbols (and the key, to its own source) |

### The widgets' sources

- Each source sees your internet address and the app's name and version (`Deskboxes/<version> (+https://github.com/deskboxes/deskboxes)`), as any website does. These requests keep no cookies and do not follow redirects, so nothing goes to another server.
- A stock data key goes in a request header and only to its own source's server. Windows DPAPI encrypts it for your Windows account in `%APPDATA%\Deskboxes\settings.json` (a key typed in an older version is encrypted at the next start). It is never written to the logs and is left out of exports. Importing a layout keeps the keys you have.
- Microsoft's, Twelve Data's, Finnhub's and Yahoo's own privacy policies apply to what they receive. MSN's weather, lrc.red's and NetEase's lyrics and Yahoo's stock data are not official services for apps and can stop working.

## Glass over a live wallpaper

The Glass material bends the wallpaper at its edges. Over a live wallpaper (Wallpaper Engine and others) Deskboxes gets pictures of the desktop from Windows for that. They show only the wallpaper and the desktop, never your windows. Each one stays on the graphics card until the next one replaces it. None is saved or sent, and there are none while a full-screen app covers the desktop.

## Widgets

These widgets start their own work only while a widget of that kind exists, including on another desktop page.

| Widget | What it reads and where it goes |
| --- | --- |
| AI usage | Shows each service that is found on your PC. Turn one off in the widget's settings and Deskboxes stops reading its files or starting its program. For Claude, it reads Claude Code's access token and expiry from %USERPROFILE%\.claude\.credentials.json and sends the token in an HTTPS request header only to api.anthropic.com. If Claude Code cannot supply usage, it can read the newest sample, no more than a day old, from the Claude desktop app's %APPDATA%\Claude\plan-usage-history.json. That file contains usage data without tokens, and Deskboxes sends nothing for this source. For Codex, it reads the Codex CLI access token and account ID from %USERPROFILE%\.codex\auth.json and sends them in HTTPS request headers only to chatgpt.com. For Antigravity, it starts Google's Antigravity CLI (`agy usage --json`) when the widget first shows, every 10 minutes after that and when you click the widget, and reads the limits it prints: how much is left and when it resets, for each group of models. The CLI signs in and asks Google by itself. Deskboxes does not read or send Antigravity's sign-in and does not contact Google for it. It finds the CLI in %LOCALAPPDATA%\agy\bin, in winget's links folder or on PATH, and the Antigravity apps by the program registered for their links. With only an app and no CLI, nothing is started and the widget says that the CLI is needed. Deskboxes opens the source files read-only, keeps polling results in memory and leaves sign-in and renewal to the respective apps. |
| Quick controls | Reads the names of your sound outputs, and reads and changes the default one, its volume, Windows' light or dark mode, and the brightness of the laptop panel or first supported DDC/CI monitor. It reads drive letters, volume labels and USB device IDs, and requests safe removal from Windows when you click Eject. This information stays in memory on your PC. |
| Clipboard history | Keeps up to 500 items you copied (text, images, links, and the paths of files, not the files themselves), with the time and the name and path of the app you copied them in. They are saved for 30 days in %LOCALAPPDATA%\Deskboxes\clipboard, encrypted by Windows DPAPI for your Windows account. Under **Keep history** in the widget's settings you can choose 1 day, 7 days, always, or only until Deskboxes closes, which deletes the saved files and keeps the history in memory. Up to 50 pinned items stay until you clear the history. Nothing is sent, and exports and saved layouts don't contain it. Deskboxes skips copies marked private by the source app, as password managers do, but it can't recognize a password you copy elsewhere. In Deskboxes privacy mode it records nothing and hides the history. **Clear history** deletes everything at once. If you remove the last clipboard widget and turn off the quick paste shortcut, recording stops and the saved history is deleted after a week. Restoring an entry puts it on the Windows clipboard with markers that opt it out of Windows clipboard history and cloud sync. |
| Screen time | Counts foreground time by executable path and friendly app name while the Windows session is unlocked and you've provided input in the last two minutes. For installed Chromium web apps, it uses the window's Windows app ID and app name instead of the browser path and name. It does not record page titles or URLs. It stores daily totals for up to seven calendar days in `screentime.json` beside `snapshot.bin` in your local Deskboxes profile. The file stays on your PC. |
| Bluetooth | Asks Windows for your paired devices: name, kind, whether each is connected, and its battery. If Windows has no battery value for a connected Bluetooth Low Energy device, the device itself is asked. Nothing is sent. |
| GitHub | Sends your personal access token in an HTTPS header only to api.github.com to read unread notifications and your contribution calendar. Windows DPAPI encrypts the token for your Windows account in `settings.json`. Layout exports omit it. Notification details and the calendar stay in memory. Clicking a notification opens its GitHub web page in your browser. Deskboxes may first look up the page address on api.github.com. Remove the token in Settings › Widgets to stop requests and delete the stored token. |

These requests use HTTPS without redirects or cookies. Anthropic, OpenAI and GitHub see your IP address and the Deskboxes user agent when you enable their corresponding features.
