# Privacy

Deskboxes works on your PC. It sends nothing about your desktop, your files or how you use it, unless you turn on the **usage ping** described here. The usage ping is **off by default**.

## The usage ping

Deskboxes is made by one person (GitHub user [ffuzze](https://github.com/ffuzze)), who decides what is sent and why. The ping answers one question: how many people use Deskboxes, and which versions.

### What is sent

Once a day, while Deskboxes is running and the ping is on, this and nothing else:

```json
{"id":"fa332f51-b0f4-4517-8709-eed2203403ea","version":"0.1.9"}
```

- `id` is a random number (a UUID) made on your PC when you turn the ping on. It isn't made from anything about you or your PC.
- `version` is the Deskboxes version.

If you turn the ping on in the installer, one more message is sent when the installation finishes, so new installs can be counted:

```json
{"id":"fa332f51-b0f4-4517-8709-eed2203403ea","version":"0.1.9","event":"installed"}
```

The messages go over HTTPS. No file names, no hardware or Windows information, no user name, no language, no settings. Like any internet connection, the request comes from your IP address; it isn't stored with the pings.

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

### Legal basis and your rights

The ping is sent on the basis of your consent (GDPR Article 6(1)(a)), which you can withdraw at any time in Settings. To have what was stored under your ID deleted, or to ask anything about it, open a [discussion](https://github.com/deskboxes/deskboxes/discussions) or contact [ffuzze](https://github.com/ffuzze) on GitHub, with the ID that **See what's sent** shows. Copy it before you turn the ping off. You can also complain to your data protection authority (in Poland, [UODO](https://uodo.gov.pl)).

## Other network requests

| What | Where to | When |
| --- | --- | --- |
| Update check, downloading an update | GitHub | Once a day; turn it off in Settings › Updates |
| Weather widget | [Open-Meteo](https://open-meteo.com) | While the widget is used; it sends the place you chose |
| City search (clock and weather widgets) | Open-Meteo | When you search; it sends what you type |
| Stocks widget | Yahoo Finance | While the widget is used; it sends your symbols |
