# Minice Files

A fast file manager for the Linux desktop, in the Minice glass style: a translucent, blurred window that takes its
colours, accent and window-button layout from your desktop and follows them live. Written in Rust with
[iced](https://iced.rs) 0.14 (the GPU renderer, or the software one on a machine without a GPU), on Wayland. MIT
licensed.

![Grid view with the information panel](docs/screenshots/grid.png)

| | |
|---|---|
| ![List view](docs/screenshots/list.png) | ![Context menu and a copy in progress](docs/screenshots/menu.png) |
| List view, sortable on every column | Context menu and a copy you can pause or cancel |
| ![Breeze Dark](docs/screenshots/breeze.png) | ![Window buttons as circles](docs/screenshots/circles.png) |
| Stock Plasma, Breeze Dark colours | macOS-style window buttons on the left |

## What it does

- **Grid and list views** of very large folders (100,000 entries scroll at the display's rate), with thumbnails from
  the shared freedesktop cache, a zoom slider for tile size, sorting on every list column, folders first.
- **Tabs**, each with its own back/forward history; a sidebar with Places, Devices (usage meter), Network and Trash.
- **Information panel**: a preview (picture, the first lines of a text file, or the folder's tile), size or item
  count, dimensions, modification date, the Git branch and changed-file count of a repository, and Open / Open with /
  Terminal.
- **File operations** that never lose data: copy, move, rename, duplicate, new folder, compress, Trash with undo,
  permanent delete only after asking. Copies run in the background with progress, pause and cancel; name clashes ask
  Replace / Keep both / Skip.
- **Drag and drop** inside the window, from other apps, and out to other apps; copy and cut share files with
  Dolphin and Nautilus through the clipboard.
- **Runs programs like Dolphin**: a double-click starts a native program (an AppImage too) at once, detached and in
  its own folder; an executable script asks Run / Open, a program without its exec bit asks to make it executable, and
  a `.desktop` launcher starts when it is trusted (executable, or in an applications folder) and asks otherwise. The
  file chooser never runs anything.
- **Search** filters the current folder as you type.
- **"Show in folder"** for other apps: Files implements the freedesktop `org.freedesktop.FileManager1` D-Bus interface
  (`ShowFolders`, `ShowItems`, `ShowItemProperties`).
- **Follows the desktop**: the Minice theme, KDE colour schemes and accent, the portal's light/dark and high contrast
  settings, the window-button layout of KWin or GNOME, and reduced motion. Changes apply without a restart.
- **English or Russian**, following the system language (`LANGUAGE`, `LC_ALL`, `LC_MESSAGES`, `LANG`; `MINICE_LANG=en|ru`
  overrides), with Russian plurals, sizes (КБ, МБ, ГБ) and dates.

Keyboard: arrows move (Shift extends), Enter opens, Alt+Enter properties, Backspace or Alt+Left back, Alt+Right
forward, Alt+Up parent folder, F2 rename, Delete moves to the Trash (Shift+Delete deletes for good), Ctrl+C / X / V,
Ctrl+Z undo, Ctrl+A all, Ctrl+D duplicate, Ctrl+Shift+N new folder, Ctrl+F search, Ctrl+T / Ctrl+W tabs, Ctrl+I the
information panel, Ctrl+H hidden files, Ctrl+1 / Ctrl+2 grid / list, F5 reload; typing a name jumps to it.

## Requirements

- A Wayland session. Blur needs a compositor with `ext-background-effect-v1` or KWin; elsewhere the window is opaque.
  The window shadow needs KWin.
- A recent stable Rust to build; at run time `xdg-open` (opening files), `gio` (launchers), the XDG desktop portal (Open with), and `zip`
  or `tar` (Compress).

## Build and install

Files uses the shared kit [minice-glass](../minice-glass) by path, so check both out side by side:

```sh
git clone <minice-glass>  minice-glass
git clone <minice-files>  minice-files
cd minice-files
cargo build --release          # target/release/minice-files (--no-default-features: software rendering only)
./install.sh                   # builds, then installs for your user only
```

`install.sh` puts the program in `~/.local/bin/minice-files`, the launcher in
`~/.local/share/applications/org.minice.Files.desktop` and the icon in
`~/.local/share/icons/hicolor/*/apps/org.minice.Files.{svg,png}` (the app id, the launcher and the icon share one
name, so the dock and the window list find the icon). Nothing outside your home folder, no `sudo`.

`./install.sh --default` also makes Files your file manager: folders open in it, and other apps' "Show in folder"
reaches it (a D-Bus service file in `~/.local/share/dbus-1/services`). `./uninstall.sh` removes everything
`install.sh` installed and gives folders back to the file manager you had before.

### File dialogs (optional)

`./install.sh --file-dialogs` makes Minice's Open / Save / Choose folder dialog the one apps get through the
xdg-desktop-portal (`docs/screenshots/chooser-*.png`). It installs `minice.portal` in
`~/.local/share/xdg-desktop-portal/portals/`, a D-Bus activation file for `minice-files --portal`, and writes
`~/.config/xdg-desktop-portal/kde-portals.conf` (named after your desktop) with
`org.freedesktop.impl.portal.FileChooser=minice;kde` and every other line of the file that was in force (your own
file is kept and comes back on uninstall). It takes effect after `systemctl --user restart xdg-desktop-portal`
(`--restart-portal` does it) or the next login. `./uninstall.sh --file-dialogs` switches only the dialogs back;
`./uninstall.sh` does it too. No global environment variable is changed.

The dialog opens centred over the window that asked and stays above it; a modal request also has KWin dim that window
(its "Dialog Parent" effect, on by default). Its sidebar's Recent shows the desktop's recently used files
(`~/.local/share/recently-used.xbel`, shared with GTK and KDE apps), and what you open or save there is added to it,
unless recent files are turned off in the desktop's settings.

Which apps get it (they must ask the portal; checked in a KDE Plasma 6.8 test session where marked):

| App | Uses it | Why |
|---|---|---|
| Brave, Chromium, Chrome | yes (checked: Brave 1.100, Ctrl+O and Save) | Chromium asks the portal first when its FileChooser is v3 or newer |
| Electron apps (VS Code, Obsidian, Discord outside Flatpak) | yes, expected | Chromium's dialog code; `--xdg-portal-required-version` can raise the bar |
| Flatpak and Snap apps (Discord, Bottles, Bambu Studio here) | yes | sandboxed apps can only use the portal |
| Telegram Desktop | yes, expected | it asks the portal itself when one is running |
| Firefox (not installed here) | only with `widget.use-xdg-desktop-portal.file-picker` = 1 in about:config | its default (2) uses the portal only inside Flatpak/Snap |
| GTK 3 apps | only with `GTK_USE_PORTAL=1` | otherwise GTK draws its own dialog |
| GTK 4 apps | inside Flatpak, or with `GDK_DEBUG=portals` | same |
| KDE / Qt apps (Dolphin, Kate, Krita, kdialog) | no | KDE's own in-process dialog (KFileWidget); only `QT_QPA_PLATFORMTHEME=xdgdesktopportal` would route them, and that changes every Qt app |

Run it with `minice-files [FOLDER | FILE | file:// URI]`; `--select FILE` (repeatable) opens FILE's folder with it
selected, as does naming a file instead of a folder.

## Safety with your files

- Nothing is overwritten silently: new files are created with `O_EXCL`, renames with `RENAME_NOREPLACE`; a clash asks
  Replace / Keep both / Skip / Stop, with "apply to all". **Replace moves the old item to the Trash.**
- Delete moves to the Trash (freedesktop spec, shared with KDE and GNOME) and can be undone with Ctrl+Z; deleting for
  good needs Shift+Delete and a confirmation.
- Symbolic links are never followed on delete, trash, move or copy (a link is copied as a link).
- A cancelled or failed copy removes only what it created; a move across file systems deletes the source only after
  the copy is verified.
- No file system call runs on the UI thread, so a slow disk or network share never freezes the window.

## Architecture

`src/` (the binary crate):

| Where | What |
|---|---|
| `main.rs` | Command line, window settings, the app id |
| `app.rs` | Application state and `update`: navigation, selection, jobs, menus; every file system call goes to a worker |
| `view/` | The window, one file per part: `header.rs` (title bar, location, search, tabs row), `sidebar.rs`, `pane.rs` (content pane and status bar), `info_panel.rs`, `overlays.rs` (rename field, context menu, dialogs, toast), `style.rs` (shared buttons and labels) |
| `ui/` | Custom widgets: `file_view.rs` (one virtualised widget for grid and list, its own scroll physics), `tiles.rs` (what a file looks like), `progress.rs` (the copy bar) |
| `tabs.rs`, `keys.rs`, `info.rs` | Tabs and their history; the keyboard; the information panel's data |
| `filemanager1.rs` | `org.freedesktop.FileManager1` on D-Bus ("Show in folder") |
| `portal/` | The file chooser portal backend (`--portal`): `request.rs` / `response.rs` (the portal's options and reply), `chooser.rs` (the seam: one dialog process per request), `service.rs` (D-Bus), `memory.rs` (last folder per app), `dialog/` (the dialog: Files' window in a chooser mode) |
| `uri.rs` | `file://` URIs and paths, byte-exact |
| `model.rs`, `lister.rs` | The folder model (sorted, filtered indices; incremental updates); listing streamed from worker threads, watched with inotify |
| `recent.rs` | Recently used files (`recently-used.xbel`): the chooser's Recent place, and what it opens or saves written back |
| `ops/` | Copy, move, trash, delete, rename, new folder, duplicate, compress, undo; `jobs.rs` runs each on its own thread |
| `thumbs.rs`, `kind.rs`, `places.rs` | Thumbnails (freedesktop cache), file kinds (extension, shared-mime-info, content), sidebar places and mounted disks |
| `udisks/`, `volumes.rs`, `devices.rs` | Disks through UDisks2 (drives that are not mounted, locked LUKS containers, mount / unlock / lock / eject, live plug and unplug; a fake UDisks2 for tests), what Files does with them, a mounted disk's facts from sysfs |
| `dnd.rs`, `opener.rs` | Wayland drag and drop and the file clipboard; opening files, running programs (`classify`), Open with, a terminal |
| `script.rs` | Scripted runs for screenshots and measurements (`--script FILE`) |

[minice-glass](../minice-glass) holds what the Minice apps share: reading the desktop's theme live, the colour
tokens, the glass window frame and title bar, blur and shadow, motion, fonts and glyphs. It also vendors three patched
crates (a softbuffer that keeps the alpha channel, tiny-skia rendering fixes, a wgpu renderer whose window keeps
an 8-bit alpha); `Cargo.toml` applies them.

## Development

- `cargo test` runs the unit tests; the file operation tests work in `$TMPDIR/files-test-*` only.
- `tools/vfiles.sh`, `tools/session-shot.sh` and `tools/readme-shots.sh` run Files in an isolated headless Plasma
  session (`vplasma.sh` from minice-desktop) and take compositor screenshots; `tools/mockup-fixture.sh` and
  `tools/gen-fixture.py` build test folders. All of them write only under `~/buildfs/tmp/files-test-*`.
- Environment: `MINICE_GLASS=0` (opaque window), `MINICE_BUTTONS=minice|circles`, `MINICE_REDUCED_MOTION=1`,
  `MINICE_FILES_TRACE=1` (timings), `MINICE_FILES_THROTTLE_MS` (slow copies), `MINICE_FILES_NO_DBUS=1` (do not take
  the FileManager1 name), `MINICE_FILES_UDISKS_BUS=ADDRESS` (UDisks2 on another bus: `tools/fake-udisks.sh start`
  runs a fake one with a locked stick; `tools/vfiles.sh` never hands a session the real UDisks2).

## Limits

- Not designed yet: the light palette works but is untuned; Properties opens the information panel.
- No column (Miller) view, recursive search or spring-loaded folders.
- GNOME and other compositors without KWin's shadow protocol draw no window shadow.
