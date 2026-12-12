# Arcade Clipboard: status

## 1.3.0 (2026-12-11)

- Picker: pinned first, then recency lifted by local paste counts (`ClipRanking`, `picker-ranking.json`, never
  passed to the core, so never synced; cleared in Settings → Privacy); quick filters (Tab,
  Ctrl/⌘+1…5); Space → Look's `look.preview` through the existing Link offer; motion spec v2 entrance (160 ms,
  Cubic(0.23, 1, 0.32, 1), fade + scale 0.97, skipped with reduced motion); no animated keyboard scroll; desktop
  lists clamp without overscroll effects.
- Checked by Flutter unit and widget tests (ranking, filters and code detection, Space preview, keys, entrance and
  reduced motion) on CI for Linux, Windows and macOS. Not yet checked by hand on a real desktop: the entrance timing
  on Hyprland and Windows, and Space not typing into the search on each platform's text input.

## 1.1.1 (2026-11-28)

- When sync setup can't use the system key store, the message says whether the store is locked or missing and what
  to install for this desktop (GNOME Keyring, KDE Wallet with Secret Service, or GNOME Keyring/KeePassXC started
  with the session on tiling compositors). The key still never goes to a plain file. Not yet seen on a desktop
  without a keyring.

## 1.1.0 (2026-11-23)

Released: 1.0.0 (2026-11-21), 1.1.0 (2026-11-23) and 1.1.1 (2026-11-28); `CHANGELOG.md` says what each changed and
`docs/v1/PROGRESS.md` links their Release, Gates and Promote runs.

- 1.1.0 is Clipboard's part of "Arcade everywhere": its clip menus and picker take other apps' actions from Arcade
  Link 1.1.1's shared offers, and **Send to my devices** is on its card for Arcade's file manager menus (and the
  browser extension once it ships).
- The crypto updates (chacha20poly1305 0.11, x25519-dalek 3, base64 0.23) keep 1.0.0's bytes: unit tests pin the
  identity, relay route, stored clips and key encoding, and the release gate upgraded a real 1.0.0 profile to 1.1.0
  with its history, settings, history key and integration intact (ciphertext unchanged).
- `scripts/verify-upgrade.py` now drives 1.0.0's Settings (the storage budget replaced the item count; positions
  measured on 1.0.0).
- Not taken: hotkey_manager 0.4 and window_manager 0.7 (they need Flutter 3.50 / Dart 3.14; take them with that
  move).
- Open: the Android job has no Gradle cache, so a Maven Central rate limit (HTTP 429) can fail it, as it did once on
  the rc.2 Release run. Add a Gradle cache saved only on main.

The notes below are from 0.3.x (before 1.0).

## 0.3.2 (2026-11-06)

- Fix secure identity lookup after the standard data-folder migration. Only
  recognized legacy folders are considered, and recovery checks the existing
  database read-only before adding a credential alias. Existing credentials,
  history and mesh membership are preserved. Empty, unpaired profiles and
  conflicting or unverifiable identities fail safely without replacement.
- Disable create/join until initialization succeeds; retry keeps the original
  startup diagnostic until the core is ready.
- Local checks pass: 98 workspace Rust tests, strict Clippy, 32 Flutter tests
  and the separate production Secret Service migration check in a private
  session. The migration check reproduces the original failure when recovery
  is disabled and is required in CI. Release and installed-profile verification
  are pending.

## 0.3.1 (2026-10-29)

- Design kit Link `v0.4.4`: small text (metadata, hints, status badges) uses
  the kit's readable inks, at least 4.5:1 in both themes.
- 0.3.0 checked on the published release: the four installers match
  `SHA256SUMS.txt` and `arcade-release.json`, `releases/latest` resolves, and
  the released AppImage passes the isolated install, repair and uninstall
  check (`scripts/verify-appimage.py`), which confirms the C4 correction.

## 0.3.0 overhaul (2026-10-29)

- Every surface is on the Arcade design kit (Link `v0.4.3` Flutter
  components; `v0.4.4` since 0.3.1): Template A window, Template B quick picker with paste as plain
  text, kit dialogs, the standard Settings order, the Clipboard icon family on
  every platform and the monochrome tray glyph.
- Standard identifiers and folders: `dev.arcade.Clipboard`, data in
  `arcade/clipboard`, settings in `settings.json`; the first start moves a 0.2
  profile (checked in CI by `tests/folder-migration.py`).
- Standard command line (`--status`, `--show`, `--hide`, `--toggle`,
  `--restart`) and single instance on all three desktops; checked on Linux
  under Xvfb.
- Audit fixes: C1 (macOS icon), C2 (release APKs signed with the release key,
  checked by the Android CI job), C3 (`jni_flutter` 1.0.4+1), C4 (this page).
- Not checkable here: a real Hyprland desktop (global shortcut, picker
  placement and focus-loss timing, tray), the macOS permission and login-item
  re-grant after the bundle id change, and Tools updating a real 0.2.5 install.

## Release status (2026-10-18)

- Latest release: [v0.2.5](https://github.com/qa-p1/Arcade-clipboard/releases/tag/v0.2.5), published 2026-10-19 (Tools adopts a manually installed Clipboard in place; see CHANGELOG.md). The CI and e2e notes below were recorded for v0.1.0. Idle memory (about 250 MiB, mostly the Flutter engine) is not addressed in this release.
- Previously released: [v0.2.2](https://github.com/qa-p1/Arcade-clipboard/releases/tag/v0.2.2), published 2026-10-19 (released every inherited descriptor at start, which also cut off helpers from the app's own image).
- Previously released: [v0.2.1](https://github.com/qa-p1/Arcade-clipboard/releases/tag/v0.2.1), published 2026-10-18 (fixes for what verifying the release before it found).
- Previously released: [v0.2.0](https://github.com/qa-p1/Arcade-clipboard/releases/tag/v0.2.0), published 2026-10-18 (fixes from the October audit and stress test).
- Previously released: [v0.1.0](https://github.com/qa-p1/Arcade-clipboard/releases/tag/v0.1.0) with a Linux self-installing AppImage, a per-user Windows installer, a macOS dmg, `arcade-release.json` and `SHA256SUMS.txt`.
- Merged to `main` from PR #3 (3e6a296) after CI passed on Linux, Windows and macOS: [run 38607310577](https://github.com/qa-p1/Arcade-clipboard/actions/runs/38607310577). That covers the build, tests, clippy or analyzers, installer smoke tests on each OS, and the Linux AppImage install, repair and uninstall check in a temporary profile.
- Ecosystem e2e (Arcade Link `tools/e2e.py`, real CI builds of all eight apps): install, tray hosting (hosted by Tools, own icon back within 1 s after Tools is killed, no flash on restart) and shortcuts pass. Tools 0.2.0 adopts, updates, rolls back, uninstalls and backs up Clipboard.
- Not yet verified: a real Windows or macOS desktop (CI runners only), and the owner's real-desktop checks. Builds are unsigned, so SmartScreen and Gatekeeper ask for approval.

Verified 2026-10-08 on branch `arcade/link` (version 0.1.0, Arcade Link
`v0.1.0`). On 2026-10-10 the Link pin moved to `v0.2.0`, which adds Arcade
Shelf and Arcade Find to the shared app metadata (no protocol changes). This
page records what is implemented and how it was checked; the other documents
describe how it works.

Add to Shelf (Arcade Shelf's `shelf.add`) is offered for text, link, rich
text, image and file clips. It is covered by Rust unit tests against a mock
Shelf manifest; the Flutter app was not rebuilt for it (the menus render
offers generically from the core's JSON) and no run against a real Shelf is
recorded yet.

## Implemented

- An end-to-end encrypted clipboard history shared by your devices: QR
  pairing with a six-digit check, a mesh with no account, LAN discovery and an
  optional relay, encrypted storage, pins, deduplication, Private mode.
- Desktop (Flutter with a Rust core): automatic capture, the picker with
  automatic paste (Hyprland, X11), tray menu, launch at login. iPhone/iPad: share
  extension and clipboard keyboard. Android: share target and keyboard.
- Arcade Link (desktop only): `clipboard.add` (Send to my devices),
  `clipboard.devices` and `clipboard.pick`; clip menus offering Quick Look,
  Extract text, Analyze with Lens, Pin, Format JSON, Clean text, Convert to PNG,
  Add to Shelf and an opt-in Compress; the Connected apps page, which also lists Arcade
  Shelf and Arcade Find (glyphs and accents from Link `v0.2.0`) with a Get
  link when they are not installed.

## Arcade Tools hub (2026-10-12, Link `v0.3.0`)

- Hub methods: settings, restart, the Private mode tray item, picker
  shortcut rebinding (Hyprland answers with a bind line), and allowlisted
  settings export/import with a backup. Manifest additions: menu, logs, docs,
  install method.
- Tray hand-off: the Flutter tray hides while Tools hosts the tray and
  returns when Tools stops (Linux, Windows and macOS bridges).
- Install standard: the AppImage launcher (`arcade-clipboard-launcher`) adds
  `--install`, `--uninstall`, `--repair`, `--integration-status` and the
  first-run install dialog; macOS offers Move to Applications; Windows uses
  the shared per-user Inno installer (`arcade.iss` and its PowerShell helper
  from Link `v0.3.0`). Windows/macOS answer `--integration-status`; macOS
  `--install --silent --no-launch` copies the bundle and installs its CLI.
- Checked locally: `cargo fmt`, `cargo clippy -D warnings`, `cargo test
  --workspace` in Link's isolated runner, `flutter analyze` and `flutter
  test` (27 passed). The Linux bundle needs keybinder headers, so it is built
  in CI.

## Verification

| Check | Result |
|---|---|
| `cargo test --workspace` (Rust core and relay) | 63 passed |
| `flutter test` | 25 passed |
| CI: Rust, Linux bundle, Windows and macOS desktop builds with Rust core tests | passing at `0f86bc1` |
| Branch CI: Windows Inno installer and macOS dmg lifecycle checks | Passed at `119d3c2`: [run 38526545948](https://github.com/qa-p1/Arcade-clipboard/actions/runs/38526545948). CI only, not a real desktop. |
| Installer changes, local Linux validation (2026-10-13) | 73 Rust tests and 27 Flutter tests passed; Rust formatting/Clippy, Flutter analysis, docs/checksums, YAML, Bash/ShellCheck and PowerShell parsing passed. No Windows/macOS installer was run locally. |
| Linux AppImage, local build | Built `Arcade-Clipboard-0.1.0-x86_64.AppImage`; `--version` and `--arcade-manifest` passed in Arcade Link's isolated e2e runner; `ldd` checked 11 ELF files with no missing libraries; size 14,760,440 bytes | 2026-10-11 |
| Arcade Link e2e, `clipboard` and `clipboard_ui` groups and cross-app flows | all passing (74/74 ecosystem checks) |
| Benchmark against the 2026-10-05 baseline | startup 187.8 → 193.3 ms (+2.9 %), idle RSS 264 → 265 MiB, idle CPU 0 |

Linux on Hyprland is the main development platform and was tested end to end
on real hardware.

The new Windows CI check uses the runner account and an isolated `ARCADE_HOME`.
It checks `/SILENT` and `/VERYSILENT` parity, selected/deselected startup tasks,
receipt/CLI/launcher/Apps & features metadata, isolated PATH, `--version`,
`--integration-status` and `--quit` with no resident. A successor install must
survive the old helper's ownership refusal (exit 10) and the old Inno
uninstaller; final uninstall must remove the shared files and PATH entry.
The manifest cleanup uses a fixture saved from the installed app's
`--arcade-manifest`, without starting a resident desktop session.

The macOS check mounts the packaged dmg read-only, runs
`--install --silent --no-launch` with temporary HOME/XDG/`ARCADE_HOME`, compares
the copied executable and Rust library, and checks the `macos-bundle` receipt,
CLI symlink, version and integration status. It also asserts that no shell
profile was written. Both jobs upload the actual installer assets and use the
release workflow's existing `scripts/package-desktop.py`. These checks are
**CI only, not a real desktop**; no passing run is recorded here yet.

## Limits

- Windows and macOS build and pass the core tests in recorded CI, but have not
  been run interactively. Installer coverage is now defined in branch CI;
  it passed at `119d3c2`. macOS installer uninstall/repair, Gatekeeper
  and a real desktop session remain unverified by these checks.
- The AppImage installs, repairs and uninstalls itself (`--install`,
  `--repair`, `--uninstall [--remove-data]`, and the first-run prompt), which
  CI checks in a temporary profile on every run; it has not had a real
  desktop install test.
- iPhone sync runs only while the app is open; the IPA is unsigned. Android
  builds but has not been run on a device.
- Other Wayland compositors: capture needs data-control (not GNOME) and there
  is no automatic paste.
- Text clips up to 32 KiB, other clips up to 16 MiB; no folders; interrupted
  transfers restart. The relay forwards but stores nothing.
- Sending to one specific device and remote invocation are not implemented.
- Desktop memory: Flutter keeps about 265 MiB resident; a split into a
  background core and an on-demand window is a possible later change.

## Documents

| Document | Contents |
|---|---|
| [README](../README.md) | Behavior, platform table, install, pairing |
| [linux](dev/linux.md), [ios](dev/ios.md), [platforms](dev/platforms.md) | Per-platform setup and limits |
| [architecture](dev/architecture.md), [protocol](dev/protocol.md), [security](dev/security.md) | Design, wire protocol, threat model |
| [arcade-link](dev/link.md) | Link actions, connected clip actions, verification |
| [development](dev/development.md) | Building, tests, CI |
| [releases](dev/releases.md), [relay-deployment](dev/relay-deployment.md) | Packages and the relay |
| [Original-spec](dev/history/Original-spec.md) | The original product brief (not an implementation record) |
