# Privacy

Deskboxes works on your PC. It sends nothing about your desktop, your files or how you use it, unless you turn on the **usage ping** described here. The usage ping is **off by default**.

## The usage ping

Deskboxes is made by one person (GitHub user [ffuzze](https://github.com/ffuzze)), who decides what is sent and why. Pings count active installations by Deskboxes version and count new installations that opted in.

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

- **The installer:** a page with a switch that is off until you turn it on.
- **After an update from an older version:** one question, with Yes and No thanks. Closing it counts as no. If you say no, you aren't asked again.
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
{"id":"fa332f51-b0f4-4517-8709-eed2203403ea","version":"0.2.0-beta.1","crashes":{"desktop":0,"menus":1,"settings":0}}
```

- `desktop`: the desktop (the boxes) closed by itself or stopped answering and was restarted.
- `menus` and `settings`: the part that shows the menus, or the Settings window, closed by itself.

Nothing else: no crash details, file names, logs or settings. The counts are kept on your PC in `%LOCALAPPDATA%\Deskboxes\update\crashes-desktop`, `crashes-menus` and `crashes-settings` until they're sent. They start from zero when betas are turned on, and a regular version never sends them.

The collector adds up each ID's counts per UTC date and removes them with the rest of the ping after 30 days.

### How to stop it

Turn off **Settings › Updates › Get beta versions**. That stops sending crash counts at once, and turns the ping off and deletes the ID if betas turned it on. If you had the ping on before, it stays on without crash counts. While betas are on, the ping's own switch is locked on. You keep the beta until the next regular version is out, then move to it.

## Other network requests

| What | Where to | When |
| --- | --- | --- |
| Update check, downloading an update | GitHub | Once a day; turn it off in Settings › Updates |
| Weather widget | [Open-Meteo](https://open-meteo.com), or the source chosen in Settings › Widgets › Data sources: [MET Norway](https://api.met.no) or an Open-Meteo server you name | While the widget is used; it sends the position of the place you chose |
| City search (clock and weather widgets) | Open-Meteo | When you search; it sends what you type |
| Stocks widget | Nothing until you choose a source in Settings › Widgets › Data sources: [Twelve Data](https://twelvedata.com) or [Finnhub](https://finnhub.io) with your own free key, or Yahoo Finance | While the widget is used; it sends your symbols (and the key, to its own source) |

### The widgets' sources

- Each source sees your internet address and the app's name and version (`Deskboxes/<version> (+https://github.com/deskboxes/deskboxes)`), as any website does. These requests keep no cookies and do not follow redirects, so nothing goes to another server.
- A key goes in a request header (not in the address) and only to its own source's server. It is kept in plain text in `%APPDATA%\Deskboxes\settings.json` on this PC, is never written to the logs, and is left out of exports. Importing a layout keeps the keys you have.
- Twelve Data's, Finnhub's and Yahoo's own privacy policies apply to what they receive. Yahoo's stock data is not an official service.
