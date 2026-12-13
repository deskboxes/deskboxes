# Working on Deskboxes

Answer concisely.

## Find the implementation

| Area | Start here |
| --- | --- |
| Layout, selection, sorting, undo, persistence | `crates/core/src` contains the Win32-independent model. |
| Desktop input, drag and drop, drawing | `crates/desktop/src` owns the running app. Start with `wndproc` in `app.rs` for window messages, `draw.rs` for scene drawing, and `crates/render` for graphics primitives. |
| Explorer integration | `crates/shell` handles icons, file operations, folder watching, and native icon visibility. `crates/watchdog` handles crash recovery. |
| Menus, Settings, IPC | `shellhost` owns the C++/WinUI menus and Settings window. Settings pages follow `docs/SETTINGS-DESIGN.md`. For wire changes, check both `crates/ipc/src/lib.rs` and `shellhost/Ipc.cpp`. `crates/menuext` implements the Explorer command to turn Deskboxes on. |
| Installation, updates, strings | `crates/setup` owns the installer, `crates/desktop/src/update.rs` the update client, and `crates/i18n` the Rust language tables. |

Search the relevant source directory first. For design or history, list headings with `rg -n '^## ' docs/ARCHITECTURE.md REPORT.md` and read the matching section. Architecture §15 records the Phase 1 implementation. Later rounds in the report supersede parts of it. Check current behavior in source.

## Verify a change

Run commands from the repository root in PowerShell.

- **Model changes:** `cargo test -p deskboxes-core --quiet`. For a desktop app compile check, use `cargo check -p deskboxes`.
- **Builds:** `.\build.ps1 -Only shellhost` builds the C++ host. `.\build.ps1` builds the full Debug workspace and host, including helpers used by fixture tests. Use `-Release` for performance checks or `-Installer` to build the installer.
- **Integration:** After a Debug build, use `.\tools\core-check.ps1` for desktop interactions, `.\tools\ipc-smoke.ps1` for the host pipe, or `.\tools\menu-view-check.ps1 -Only txt -Quiet` for the text-file menu. Use `TESTING.md` §A to select other checks and inspect the script's parameters for its expected build configuration.
- **Desktop safety:** Use generated fixtures in a temporary directory and run the app non-elevated with `--desktop-dir <fixture> --window` for interactive checks. Before a real-desktop or Explorer-restart test, read the safety section in `TESTING.md`. The recovery command is `deskboxes.exe --restore-icons`.

## Versions and releases

- The version lives once, in the workspace `Cargo.toml`; `tools\release.ps1` bumps it.
- Numbering is semver. `0.2.0` is a release. `0.2.0-beta.1`, `0.2.0-beta.2`, … are betas of it (shown "0.2.0 beta 1") and come before `0.2.0`. Never use `X.Y.Z-N` for a fix: a version with `-` counts as older than `X.Y.Z`. A fix is the next patch (`0.2.1`).
- `tools\release.ps1 -Version <v>` builds the installer and `latest.json` without publishing. Add `-Publish` to tag, push, and create the GitHub release from `main`. It needs `docs\releases\<v>.md` (see `TEMPLATE.md`) and the update signing key, `%USERPROFILE%\.deskboxes\update-signing-key.pem` (`tools\signing-key.ps1`): installed copies from 0.2.0 beta 5 on take only a `latest.json` it signed. The key never goes into git or a release.
- A release is GitHub's "latest", and every installed copy reads `releases/latest/download/latest.json`. A beta is published as a pre-release, never "latest". Only copies with Settings › Updates › "Get beta versions" on take a beta: they read the release list from the API (`crates/desktop/src/update.rs`).
- Builds not made by `-Publish` (no `DBX_RELEASE=1`) are dev builds, shown as "<version> beta". They take their own version's release as an update.

### Releasing a beta: ask first

When you finish work in a session and it is committed, **ask the user whether to release it as the next beta**. Don't release one unless they say yes in this conversation, or their first message asked for it. If they say yes:

1. Find the last beta with `gh release list --repo deskboxes/deskboxes`. The next one counts up (`0.2.0-beta.1` → `0.2.0-beta.2`). After `0.2.0` itself is out, the next betas are `0.3.0-beta.N`.
2. Write `docs\releases\<v>.md` from `TEMPLATE.md`. Put the "This is a beta" warning and the request to report bugs at the top (copy them from the last beta's notes). Then list what changed since the last beta.
3. Commit, bring the work onto `main` (fast-forward or merge), and run `tools\release.ps1 -Version <v> -Publish` from `main` with a clean tree. The script publishes it as a pre-release.
4. Check that the release is marked Pre-release on GitHub, and that `releases/latest/download/latest.json` still names the last regular version.

A regular release (`X.Y.Z`, no `-beta`) is made the same way, but only when the user asks for a release by its version.

## House rules

- Never publish, push, tag, or create a GitHub release unless the user asks for it in this conversation. Commit locally.
- Telemetry is public as of 0.2.0 beta 1 and limited to this. Regular versions send only the opt-in daily usage ping. Betas always send it, adding crash counts per part, and turning betas on is the user's consent. Ask the user before sending anything more or anything else, and describe it in `docs/PRIVACY.md`. The collector is the Cloudflare Worker `deskboxes-telemetry`, kept outside git in `out/telemetry-collector`: test it with `npx wrangler dev --local` before `npx wrangler deploy`.
- No AI attribution in commits, PRs, or files: no `Co-Authored-By` for an assistant, no "Generated with …". The repository's git email is the GitHub no-reply address; keep it.
- Most `.rs`, `.cpp`, and i18n files use CRLF line endings. Edit them with an editor tool or a binary-safe script. Git Bash `sed -i` converts them to LF.
- Every user-visible string goes in `crates/i18n` in English and Polish.
- Never end a context-menu label with an ellipsis (… or ...), even when the command opens a dialog.
- Settings pictures are drawn (`tools/art`), never screenshots.
- Don't open windows on the user's screen while they work. Check the UI on a hidden desktop or with captures, and never run GPU or WinUI stress tests without asking: they have frozen the PC.
- Work the user rejected stays reverted; don't redo it unless they ask.
