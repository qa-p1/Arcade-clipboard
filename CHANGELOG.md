# Changelog

All notable changes are listed here. The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and versions follow [Semantic Versioning](https://semver.org/).

## [Unreleased]

### Changed

- **A long history stays quick.** The History, Pinned and other lists build only the rows on screen, instead of every
  loaded clip at once.
- **A type or device filter looks further back.** When a filter leaves only a few clips showing, older pages load by
  themselves until there is enough to show, so a filter no longer looks empty while matching clips exist.
- The picker's hint says **Clear search** for Escape while you are searching, and a long device name shortens instead
  of cutting off the time beside it.
- Private mode's description says what it does: nothing you copy is saved or shared until you turn it off.

### Fixed

- **A picture's preview belongs to its own clip.** When the list moved, a row could keep showing the thumbnail of the
  clip that was there before.
- **The phone's selected tab is readable.** Its icon was white on pale pink in the light theme.
- **An app that doesn't read its input can't hang a request.** Asking another Arcade app for something now ends at its
  time limit even when that app never reads what Clipboard sends it.
- **"This clipboard profile is already open"** no longer appears when Clipboard restarts its core while a device is
  connecting or another program is being started.

## [1.4.0] - 2026-12-15

### Added

- **Sounds on the computer.** Arcade Clipboard plays the suite's sounds: a soft tick when a new copy is saved, a
  chime when it reaches your other devices, a sound when a clip arrives from another device, and sounds for pasting
  from the picker, pinning, deleting and pairing (a success sound, or an error when pairing breaks). They follow the
  computer's volume and mute, stay quiet under Do Not Disturb when the sound is about something you didn't do, and
  never pile up when you copy quickly. Settings has Sounds, Volume and Frequent sounds rows that follow all Arcade
  apps until you change them. Phones stay silent.

### Fixed

- **Phones pair with a computer that has a VPN, Docker or a second network.** An invite lists every address the
  computer has, and the phone tries them all at once, so the one that answers wins. Before, the invite carried one
  address, and if that was the VPN's or Docker's, pairing failed. Older phones still read the new invites.
- **A firewall no longer leaves pairing failing without a reason.** When ufw or firewalld is on (CachyOS turns ufw
  on), **Invite a device** shows the one command that allows the pairing port, with **Copy command**. When the phone
  can't reach the computer, it now says which address and port it tried and that the computer's firewall may be
  blocking it.
- **Joining with an expired or already used invite says so.** The phone showed a raw socket error ("connection
  closed while reading a frame"). It now says the computer ended the pairing and to scan a new invite.
- **Text shared from the iPhone share sheet lands in history right away.** The share was saved but waited until you
  opened Arcade Clipboard yourself; the share sheet now opens the app, which adds it and syncs it, as on Android.
  Shares also work when a sideloading tool (AltStore, SideStore) renames the app's App Group.

## [1.3.0] - 2026-12-15

### Added

- **The shortcut recorder hears every chord** (Link 1.4). On Windows it records keys other apps or the system
  would take, such as Ctrl+Alt+F while Arcade Find owns it. If another Arcade app or the system already uses a
  chord, Settings says so and offers **Choose another** or **Take it from <App>**; the other app lets go first. It
  records arrows, Page Up/Down, punctuation and the Windows/Super key. Backspace or Delete clears the shortcut
  ("No shortcut"), and Esc cancels. Another app can also clear it through Link; a cleared shortcut stays cleared
  after a restart.
- **The clip you want is near the top of the picker.** Pinned clips come first, then clips by when you copied or
  last pasted them, and a clip you paste again and again stays above the ones copied shortly after it. A pasted clip
  moves to the top, as a re-copied one already did. What you paste is counted on this computer only (in
  `picker-ranking.json` in the data folder, clip ids and counts, no content); it is never synced to your other
  devices. **Settings → Privacy → Picker ranking → Clear** forgets it. The History page keeps the order you copied
  things in.
- **Quick filters in the picker: All, Links, Code, Images, Files.** Press Tab and Shift+Tab to step through them, or
  Ctrl+1 to Ctrl+5 (⌘1 to ⌘5 on macOS); the search keeps focus and the list doesn't move. Code catches snippets,
  JSON and shell commands.
- **Your clips in Arcade Find** (Link 1.4 search provider), with privacy rules: only queries of two or more
  characters, nothing in Private mode, never a clip that looks like a password, key or token or that a password
  manager marked, and only a short snippet. Picking one pastes, copies or pins it after Clipboard reads it again.
  Off with Link.
- **What's new** card at the top of History after an update, once per version; a new install skips it.
- **Tray › Troubleshooting** holds Restart and About (About opens Settings at About), on Linux, Windows and macOS.
- Link status reports how long the picker takes to show (`firstFrameMs`: last and p95 of the last 20), and pressing
  the picker shortcut announces `shortcut.used` for Arcade Tools' tour.
- **Space previews the selected clip in Arcade Look** while the search is empty: images, files and links, when Look
  is installed and Clipboard's Link is on. Elsewhere Space types a space as before. The hint bar shows it when it
  applies.

### Changed

- **New macOS installs use ⌥⌘V** for the picker (Arcade's macOS shortcut family). Existing installs keep theirs.
- On Hyprland the picker plays one entrance: its own fade is skipped when Hyprland already animates windows.
- Picker text is never smaller than 14 px, whatever the system text scale.
- The picker follows the Arcade motion spec: it fades in and scales up from 97 % over 160 ms once its window is on
  screen, takes keys from its first frame, and doesn't animate at all when the system asks for reduced motion. Moving
  the selection with the keyboard no longer animates the scroll.
- Lists stop at their ends on Linux, Windows and macOS, without the overscroll stretch or the macOS bounce, as in
  the other Arcade apps. Phones keep their own feel.

### Fixed

- **The picker showed "No clips"** when Arcade apps offered many actions: their buttons wrapped onto several rows
  and pushed the list out of the window. They now stay on one row that scrolls sideways.
- **Windows: the main window could open off screen** after it had been minimized, or open at the picker's size.
  Show and the tray bring it back where it was; the picker opens at its own size and centred when the window was
  minimized, and the window goes back to minimized after the picker closes.
- Opening the main window while the picker is up closes the picker first, instead of showing the picker in the main
  window.
- **Linux: Super shortcuts.** The recorder dropped Super (Super+Alt+K was saved as Alt+K), because GTK names the key
  differently from what Flutter checks; and on X11 a Super shortcut couldn't be registered ("That shortcut is already
  in use"), because the key grab asked for Meta, which X keymaps share with Alt. Both now use Super.
- The Arcade manifest lists the shortcut as Link writes it (`Ctrl+Alt+V`, not `CTRL+ALT+V`), so other apps show it
  the same way as their own.
- A new install no longer switched to the pre-0.3 shortcut on its second start (Ctrl+Shift+Space on Linux, ⇧⌘V on
  macOS) when it had never saved one.

## [1.2.1] - 2026-12-11

### Fixed
- **Windows clipboard capture, hide-on-close, and tray activation.** `FlutterWindow::OnCreate()` now parents the Flutter view into the top-level window before registering plugins so `arcade_desktop_bridge` and `window_manager` attach to the real top-level HWND; automatic clipboard capture, tray clicks, taskbar theme updates, and hide-to-tray on close now work on Windows.
- **Windows quick picker crash (`0xC0000005` in `window_manager_plugin.dll`).** `DesktopAdapter` now calls `windowManager.waitUntilReadyToShow()` on Windows during initialization so `window_manager`'s `ITaskbarList3` COM pointer is initialized before `--overlay` calls `setSkipTaskbar()`.
- **Pre-onboarding `--overlay` / hotkey feedback and window title.** Opening the overlay before setup is complete now brings up the setup window, the Win32 window starts with the title `Arcade Clipboard` centered at `1000×680` within the monitor work area, and `--settings` no longer changes the title while still on setup.
- **Native Windows CLI handling and idle memory trimming.** `--version`, `--help`, `--status`, `--arcade-manifest`, `--integration-status`, `--restart`, `--quit`, and unknown flags are handled natively before Flutter/Impeller initializes (with zero Impeller stderr noise and Windows usage name `clipboard`), `--background` and `--restart` stay hidden in the tray, and startup/hide timers trim the Windows heap and working set.
- **Windows folder `CF_HDROP` write-back, lock contention, clipboard retry, and UIA.** Copied folders are preserved when writing `CF_HDROP` back to the Windows clipboard, `ProfileLock` recognizes Windows sharing/lock errors (`ERROR_SHARING_VIOLATION` / `ERROR_LOCK_VIOLATION`) as `"already open"`, `OpenClipboard` retries briefly on contention, and Windows semantics are enabled for UIA.

## [1.2.0] - 2026-12-02

### Added
- Box flows can start when you pin a clip. Pinning a text or link clip tells Arcade Box what it holds, so a flow set
  to "When a clip is pinned" runs on it. Nothing is sent while Clipboard's Link is off, and only to apps that asked to
  hear it. Needs Arcade Link 1.2.0.

## [1.1.2] - 2026-12-01

### Fixed
- On Windows, an Arcade app that Clipboard starts to run an action on an item no longer opens a console window. Every
  program Clipboard starts now goes through Arcade Link's starter, which starts it without one, and a build check
  rejects any that doesn't.

### Changed
- Arcade Link 1.1.4 (from 1.1.1).

### Security
- snow 0.10.3 (RUSTSEC-2026-0626: a tampered handshake message could stop a device link from being made). Device
  sync's encryption is unchanged; snow now also uses the fixed curve25519-dalek below.
- curve25519-dalek 5.1.0 (RUSTSEC-2026-0620, a wrong result on the AVX-512 backend). The older 4.1.3 copy that
  ed25519-dalek still needs has no fixed release; it reaches that backend only in nightly builds, and Clipboard builds
  on stable.

## [1.1.1] - 2026-11-28

### Changed
- When setting up sync can't use the system key store, the message says what is wrong and what to do here: unlock a
  locked keyring, or, when none is running on Linux, which one to install for this desktop (GNOME Keyring on GNOME,
  Cinnamon, MATE, Xfce and the like; KDE Wallet with its Secret Service option on KDE; GNOME Keyring started with the
  session, or KeePassXC, on tiling compositors). macOS and Windows name the login keychain and Credential Manager.
  The device key still never goes to a plain file.

## [1.1.0] - 2026-11-23

### Added
- **Send to my devices** is offered everywhere Arcade offers actions: the file manager's Arcade menu, the browser
  extension (on images, links, selections, pages and finished downloads) and searchable lists. Its card states its
  limits, 16 MB per clip and 32 files, so a larger item shows greyed out with the reason instead of failing.

### Changed
- The clip menus and the picker show what the other Arcade apps say they can do with the clip (Arcade Link 1.1):
  an app's new actions appear without a Clipboard update, at most four per app, with the actions the Arcade catalog
  renames or hides and the ones you hid in another Arcade menu. Lens's **Read text** replaces **Extract text**
  (still Ctrl+Alt+E); Box shows the tools it ranks first for the clip instead of a fixed four.
- Settings › Connected apps lists the apps in Arcade Tools' shared app list, so a new Arcade app appears without a
  Clipboard update.
- A result too large to become a clip no longer turns a finished action into an error; the result stays where the
  app saved it.
- Arcade Link 1.1.1 (from 1.0.13); `url` 2.5.9 (RUSTSEC-2026-0592); chacha20poly1305 0.11, x25519-dalek 3 and
  base64 0.23, with tests that the identity, relay route, stored clips and key encoding match 1.0.0's bytes, so 1.0.0
  and 1.1.0 devices keep syncing; flutter_lints 6; image 4.13, mobile_scanner 7.5, shared_preferences 2.5.6,
  crypto 3.0.8; tokio 1.54, serde_json 1.0.154, uuid 1.29, mdns-sd 0.21.7, tracing 0.1.44; the pinned Actions
  (checkout 7.0.1, upload-artifact 7.0.2, download-artifact 8.0.2).

## [1.0.0] - 2026-11-21

### Fixed
- An unknown command-line option now exits with code 2 and names the option, as every Arcade app does. On Linux it
  opened the install dialog, or failed without a display.
- `--arcade-manifest` works on Linux without a display (from a terminal over SSH, or for Arcade Tools reading it).
- `--status` and `--hide`, run from a downloaded AppImage while another copy is installed, no longer wait on the
  install dialog: they answer (or do nothing) at once, like `--quit`.
- When the keyring is locked or missing at a background start (for example at login), Clipboard now shows its window
  with the error and **Try again**. Before, it stayed hidden with no tray icon, and starting it again or `--quit` did
  not reach it.

### Changed
- **Less memory in the background (Linux).** Clipboard now gives back memory it no longer needs a few seconds after
  it starts and two seconds after you close its window, and the AppImage runs from a copy of itself in your user
  data folder (`arcade/runtime`) instead of staying mounted. The copy is made once per version, and a command that
  only asks something (`--status`, `--version`, `--restart`) does not make one.
- `arcade-clipboard --restart` answers at once without starting the app's window code, like `--status`.
- Pictures in the history use at most 24 MiB of memory for their previews (Flutter's default is 100 MiB).
- The Linux AppImage is built on Ubuntu 22.04, so it starts on distributions with an older C library (glibc 2.35
  and later); 0.3.2 needed glibc 2.39.
- The AppImage also installs Clipboard's monochrome icon under its desktop id (`dev.arcade.Clipboard-symbolic`).
- `SECURITY.md` describes what Clipboard guards and how; `THIRD_PARTY_NOTICES.md` lists every third-party part the
  packages ship, with its licence, and travels in the AppImage.
- Arcade Link 1.0.13 and its design kit.

### Security
- A copied file is read only when it is a regular file, and only up to the size that was checked: a copied device
  or pipe (such as `/dev/zero`) could make Clipboard read without end.
- A file clip you copy or paste is written in the clear to `clipboard-files` so other apps can paste it. Now only
  the one copied last is kept there; it is removed when you delete the clip or clear the whole history.
- On Linux and macOS, Clipboard's data folder (history, settings, logs) and that file folder are readable by you
  alone (mode 0700).

## [0.3.2] - 2026-11-06

### Fixed
- Recover the existing secure identity after the standard data-folder move.
  Check encrypted history and signed mesh membership without changing the
  database before adding the new credential alias; keep the old alias.
  Custom profiles stay separate and unverifiable identities are never reset.
- Keep mesh setup disabled until initialization succeeds, preserving the
  startup error and allowing a successful retry.

## [0.3.1] - 2026-10-29

### Changed
- **Readable small text.** Status badges, timestamps, hints and the picker's
  key bar now reach 4.5:1 contrast in both themes (Arcade Link design kit
  `v0.4.4`). Colours of fills, icons and the pink accent are unchanged.

## [0.3.0] - 2026-10-29

The Arcade overhaul: Clipboard on the shared design kit and project standard.

### Added
- **Quick picker.** Ctrl+Enter (⌘↩) pastes as plain text. Clicking elsewhere
  closes the picker. New default shortcut **Ctrl+Alt+V** (⌃⌥V on macOS);
  if you used Clipboard before, you keep your shortcut.
- **About.** Version, channel, who updates Clipboard, the user guide, the logs
  folder, Copy diagnostics and licences.
- **Command line.** `--status`, `--show`, `--hide`, `--toggle` and `--restart`;
  launching Clipboard again shows the running copy on Windows and macOS too.

### Changed
- **New look.** The window, the quick picker, dialogs, welcome and pairing use
  the Arcade design kit, in light, dark and system themes. Settings follow the
  standard order: General, Shortcuts, Privacy, Sync, Connected apps, About.
  The remote relay applies on Enter or when you leave the field.
- **Icons and tray.** The Clipboard icon on every platform (the macOS icon was
  Flutter's logo). The tray shows the monochrome glyph, opens the window on a
  click and reads Open Arcade Clipboard, Settings, Private mode, Restart and
  Quit.
- **Folders.** Data moves to `~/.local/share/arcade/clipboard` (Windows
  `%APPDATA%\Arcade\Clipboard`, macOS `~/Library/Application Support/Arcade/Clipboard`)
  and settings to `settings.json`, on first start, copied and verified before
  the old folder goes. The app id is `dev.arcade.Clipboard`; on macOS, allow
  paste access again after updating.
- **Android.** Release builds are signed with the release key, never the debug
  key; `jni_flutter` 1.0.4 (retracted) is now 1.0.4+1.
- Errors read "Couldn't …"; developer docs moved to `docs/dev/`.

### Fixed
- **Relay.** Logs work (`RUST_LOG`, default info).

## [0.2.5] - 2026-10-19

### Fixed
- `--arcade-manifest` now says how Clipboard is installed, as the other Arcade
  apps do. Without it Arcade Tools treated a Clipboard you installed yourself as
  one that can't install itself: adopting it downloaded and reinstalled the
  latest release instead of taking over your copy, and failed when the release
  couldn't be fetched.

## [0.2.4] - 2026-10-19

### Fixed
- The picker and a clip's actions no longer show a "Get · Ctrl+Alt+" button on
  every text clip. It was Arcade Tools' install action, which Clipboard uses
  only to get a missing app; pressing it on a clip only showed an error.
  Tools still installs a missing app when you choose Get in Connected apps.

## [0.2.3] - 2026-10-19

### Fixed
- A helper an app starts from its own image (such as a settings window) keeps
  working after the app quits: the previous release stopped passing the AppImage
  runtime's keep-alive pipe to every program, its own helpers included, so
  quitting could unmount the image under them. Now only programs from another
  image (the installed copy, other Arcade apps, a restart through the AppImage
  file) drop it, so installing from Downloads still leaves nothing behind.
- The AppImage's launcher, which runs `--install`, now releases the runtime's
  handles itself, so installing from Downloads no longer leaves the downloaded
  image's runtime running.

## [0.2.2] - 2026-10-19

### Fixed
- Installing or updating from your Downloads folder no longer leaves the
  downloaded AppImage mounted and its runtime running. The previous release
  stopped passing on the handle on the AppImage's mount, but the runtime also
  waits on a pipe the app inherits, and the installed copy still inherited that;
  now no inherited handle is passed on.

## [0.2.1] - 2026-10-18

### Fixed
- Updating or installing from your Downloads folder, and restarting no longer
  leave the old AppImage mounted and its runtime (about 20 MB) running. A
  program the app started inherited an open handle on its AppImage mount and
  kept it busy.
- `arcade-clipboard --help` prints the command-line options instead of opening
  the app.

## [0.2.0] - 2026-10-18

### Added
- `--settings` opens Settings; command-line answers go to the program that asked
  instead of overwriting a redirected file.

### Changed
- Searching is cheaper, and a newer search replaces one still running.
- Imported settings show the limits that were applied.
- One name everywhere ("Arcade Clipboard"), and relative times ("2 min ago")
  refresh while the window is open.
- Built against Arcade Link commit `2fc7c91`.

### Fixed
- Private mode: nothing copied while paused leaks to other devices afterwards,
  and devices resync when you resume.
- Deleted pins stay deleted on every device; history retention counts from when
  a clip was created; the pin clock is bounded.
- Tray: Clipboard waits for a tray host that starts after it and never leaves a
  hidden window you can't reach; the tray menu shows a Private mode checkmark.
- Large rich text sent over Arcade Link keeps its formatting.

## [0.1.0] - 2026-10-14

First stable desktop release.

### Added
- End-to-end encrypted clipboard history across your devices: QR pairing,
  LAN discovery and an optional relay, pins, Private mode.
- Arcade Link (desktop): Send to my devices, Choose a clip, device list, and
  clip actions offered by the other Arcade apps.
- Arcade Tools hub (Link `v0.3.0`): settings, restart, a Private mode tray
  item in Tools' combined tray, picker shortcut rebinding, settings
  export/import (never history or device keys), and tray hand-off while
  Tools hosts the tray.
- Linux AppImage that installs itself on first run (launcher entry, icon,
  `arcade-clipboard` command, optional start at login), with `--install`,
  `--uninstall`, `--repair` and `--integration-status`. The tarball is kept
  for this release.
- macOS offers Move to Applications; Windows installs per user with the
  shared Arcade installer.
- User guide in `docs/user/`.

### Fixed
- Pairing preserves partially received approval frames when you confirm a
  device, preventing intermittent failures to establish the shared mesh.
