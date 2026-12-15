# Minice Files: handoff (2026-12-12)

Repos: `~/dev/minice-files` (app), `~/dev/minice-glass` (shared kit, `READY` = its HEAD; API in its README; apps'
requests in its REQUESTS.md, all served on 2026-12-11).
Target dir `~/buildfs/cargo-targets/minice-files`, `TMPDIR=~/buildfs/tmp`. Tests: files 161 (+1 ignored: the session's fake
UDisks2), glass 64, `tools/test-install.sh`, vendored iced_tiny_skia 20 (`cd vendor/iced_tiny_skia && cargo test --features
image,geometry`), iced_wgpu 4 (`cd vendor/iced_wgpu && cargo test --lib`), winit 8 (`cd vendor/winit && cargo test
--lib -- wayland`), `tools/pointer-churn.sh files` and glass `tools/output-churn.sh` (sessions),
`tools/portal-session-test.sh SESSION bus|portal`, `tools/chooser-parent-test.sh SESSION`, `tools/chooser-recent-test.sh SESSION`
(file chooser, sessions), all green; clippy clean.

## Works (compositor screenshots in `docs/screenshots/`, cropped like the handoff screens)
- `grid.png` grid + info panel with text preview; `list.png` list (Downloads); `menu.png` context menu (flipped up)
  + copy toast with pause/cancel/sheen; `breeze.png` Breeze Dark, no blur, opaque body; `circles.png` buttons left
  as circles, tile right; `inactive-head.png` grey circles when unfocused.
- Live: palette/accent change (minice-theme), kwinrc ButtonsOnLeft/Right, `~/.config/minice/apps.json`
  (`windowButtons`, `transparency`) repaint without restart (verified with the glass demo; Files uses the same code).
- Blur through ext-background-effect / org_kde_kwin_blur (verified on the Breeze-light desktop: wallpaper blurred).
- Tabs with own history, sidebar Places/Devices/Network/Trash, search, sort by list headers, zoom slider, info
  panel (preview, git branch, Open/Open with via portal/Terminal), compress, pause, rename, DnD, undo, dialogs.

## Done since
- Edge line (was item 1): not ours. The third-party KWin effect KDE Rounded Corners (`kwin4_effect_shapecorners`,
  installed system-wide here and loaded in every session) strokes a 1 px opaque black outline on every normal window.
  `minice_glass::kwin_effects::keep_own_frame(APP_ID)` adds the app id to its kwinrc `[Round-Corners] Exclusions`.
  Proof: `docs/screenshots/edge-corner-fixed.png` (400 % crop at 125 %); without the call the edge pixels are 0,0,0.
- Live palette with Files itself (was item 2): `tools/vfiles.sh files --live-config`, then `minice-theme set --palette
  ember --accent mint` in the session: the same process repaints from Aurora/auto to Ember/mint
  (`docs/screenshots/live-palette.png`, before | after).
- Zoom slider in the list view (was item 5): shown like the mockup, faded to 40 % and inert there (it is the grid's tile
  size; the bar does not jump on a view switch). `docs/screenshots/list.png`.
- Reduced motion in a session (was item 6): the session's kdeglobals `[KDE] AnimationDurationFactor=0`, Files with
  `--live-config`, an in-app `shot` 60 ms after `cd`: every item is already in place; without it the last ones are
  still fading in (`docs/screenshots/reduced-motion.png`, motion on | off).
- Clippy clean in both repos (was item 7), `--all-targets`.
- README for the public (was item 3): screenshots regenerated with `tools/readme-shots.sh files`, build, install,
  architecture map; `install.sh [--default]` / `uninstall.sh` (user-level), `assets/icons/`, LICENSE.
- MiniceOS leftovers (was item 4): the minice-comp harness tools and the `cshot` script command deleted;
  opener.rs's apk installer / bridge paths removed (xdg-open only).
- Show in folder: `src/filemanager1.rs` serves org.freedesktop.FileManager1 while Files runs (never takes the name
  from another file manager); `--service` for D-Bus activation (`install.sh --default` writes the service file);
  `--select FILE`; a FILE as the location selects it. Checked in the session with busctl
  (`docs/screenshots/show-items.png`) and through activation.

- Idle CPU (2026-12-11, owner saw 17-21 % of a core): the folder watcher counted reads (IN_OPEN) as changes, so
  Files' own type sniffing in the shown folder made it send a change every 150 ms forever, and every message makes
  iced rebuild and redraw the window. `lister::spawn_watch` now drops access events and unchanged names (`Known`) and
  sleeps until an event. Session on ~, 2048x1088: 0.6-0.8 % and 32 main-thread wakeups/s -> 0-0.1 %, 0 wakeups
  (focused or not). Measure: utime+stime of /proc/PID/stat over 10 s; wakeups: `voluntary_ctxt_switches` of the main task.
- keep_own_frame race (glass): kwinrc's Exclusions is read, extended and written under a flock beside kwinrc.

- Previews (owner, 2026-12-11): cache first, then own decode, then system thumbnailers (src/thumbnailers.rs) and
  pdftoppm; rounded tiles (glass vendored renderer), PDF top crop, video play badge, .desktop = app icon without the
  tile (glass `icons`). `tools/preview-fixture.sh`; `docs/screenshots/previews-{grid,list}.png`.
- Information panel slides out like it slides in, the pane widens with it (glass `reveal`); `docs/screenshots/info-*.png`.
- Context menus on sidebar rows, tabs, empty space, Trash (Empty Trash asks); Unmount/Eject for removable disks via
  udisksctl (`devices::DiskControl`, mocked in tests); a Properties window for disks and files/folders
  (src/properties.rs, src/view/properties.rs). Script commands: `place-menu NAME X Y`, `tab-menu I X Y`,
  `context-bg X Y`, `props`, `place-props NAME`. `docs/screenshots/menu-*.png`. NOTE for session shots: put
  `cd DIR` in the script (extra args of session-shot.sh go to vfiles, not to Files).

- Lane 2026-12-11b (owner's asks):
  - Disks through UDisks2 (`src/udisks/`, `src/volumes.rs`): removable drives that are not mounted and locked LUKS
    containers show in Devices (lock glyph, "Locked / Not mounted · size"); a click mounts, a locked one asks its
    passphrase (glass dialog: field, eye, Unlock/Cancel, "Wrong passphrase" line), then Unlock + Mount + open;
    menu: Unlock…, Unmount, Lock, Eject (never for system partitions); live via UDisks signals; Properties say
    "Encrypted (LUKS2), locked/unlocked". `Secret` zeroes the passphrase. The real client code is tested against a
    fake UDisks2 on a private dbus-daemon (`udisks/fake.rs`); `tools/vfiles.sh` never gives a session the real
    UDisks2 (`tools/fake-udisks.sh start` for screenshots: stick FAKE-KEYS-LUKS, passphrase "correct horse
    battery"). HARD RULE kept: no Mount/Unmount/Unlock/Lock/Eject/PowerOff was ever called on a real device; the
    owner's stick (MINICE-KEYS-LUKS, /dev/sdc, LUKS2 on the whole disk) waits for his own first unlock.
    Shots: `docs/screenshots/udisks-*.png`.
  - Devices = every real partition wherever mounted (buildfs in ~), named by its label; the root device's subvolumes
    are "System" once; no ESP/loop/zram/snap/squashfs/binds (fixture: the owner's mountinfo, anonymised).
  - Meters turn danger red at >= 90 % used (`places::nearly_full`, sidebar + Properties; refreshed after jobs).
  - Square raster app icons (game launchers) get the tiles' corners in grid and list (`thumbs::full_bleed`);
    `docs/screenshots/square-icons-*.png`.
  - Idle CPU: no still-window loop in the session (0 wakeups focused/unfocused, pointer on tile/button), but a copy
    toast (running or paused) rebuilt the view every 16 ms and its sheen took every display frame (260 Hz on the
    owner's DP-1): now the text follows the 100 ms Tick, the sheen is capped at 30 fps and still when paused.
    Paused 6.6 % / 335 wakeups/s -> 0.5 % / 51. Scrolling a 2400x1300 window at scale 1 costs 92-95 % of a core
    (tiny-skia, 60 Hz virtual output): see Left.
  - App id = launcher = icon = `org.minice.Files` (honey folder tile, hinted 16-48 px, `assets/icons/`); the dock
    shows it (`docs/screenshots/dock-icon.png`); the kwinrc exclusion moves from `minice-files`
    (glass `keep_own_frame_renamed`). install.sh installs the icons and copies uninstall.sh to
    `~/.local/share/minice-files/`. wgpu dropped: stripped binary 27.1 MB -> 21.2 MB.

- Lane 2026-12-11c:
  - Scrolling: wgpu is the renderer now (tiny-skia when there is no GPU; `--no-default-features` = software only).
    `tools/scroll-bench.sh files [grid|list]` (2400x1300, scale 1, 60 Hz virtual output, 704 items of
    `tools/scroll-fixture.sh`), release builds:

    | path | grid scroll | list scroll | idle | RSS / PSS | first frame | stripped binary |
    |---|---|---|---|---|---|---|
    | tiny-skia before | 86 %, 25 fps | 76 %, 60 fps | 0 % | 55 / 52 MiB | ~35 ms | 21.2 MB |
    | tiny-skia now | 78 %, 31 fps | 70 %, 60 fps | 0 % | 61 / 57 MiB | ~35 ms | (in the 26.9 MB one) |
    | wgpu now | 10 %, 60 fps | 6 %, 60 fps | 0 % | 106 / 61 MiB | ~68 ms | 26.9 MB |

    wgpu ~1.6 ms of CPU a frame: ~40 % of a core while scrolling at 260 Hz (not measurable here: the virtual output is
    60 Hz). Profiles: `PROFILE=out tools/scroll-bench.sh` with a `--features profile` build (pprof; perf/samply are
    blocked by perf_event_paranoid=2), `../minice-glass/tools/fold-top.py out`. What the frame cost: tiny-skia = pixels (window and
    pane quads over the whole damage, tile SDF shadows 27 %, AA paths); wgpu = re-tessellating every tile's glass edge
    (34 %), text prepare, command encoding.
    Fixes: glass `iced_wgpu` (RADV lists a 2-bit-alpha surface first: the "washed-out" wgpu glass) + `web-colors`;
    glass edges cached per shape; iced_tiny_skia caches tile shadows by sub-pixel phase and skips clip-mask resets;
    the file view draws the scroll at whole pixels.
  - winit 0.30.13 / smithay-clipboard 0.7.3 panicked when a pointer went and came back while the app was busy
    (events for the released pointer arrive with a dead proxy): vendored in glass, both drop such events.
    `tools/pointer-churn.sh files` reproduces it (crashed round 1 before, clean after). Monitor patched too.
  - Lane 2026-12-11d (glass 9243383): the same dead-proxy pattern fixed for outputs (`MonitorHandle` no longer
    unwraps `OutputData`; `current_monitor` skips outputs the compositor removed), keyboards (dispatch and repeat
    timer) and touch (`TouchDataExt::seat`), and smithay-clipboard's keyboard. Unit tests in the vendored winit
    (`cd ../minice-glass/vendor/winit && cargo test --lib -- wayland`); session smoke test
    `../minice-glass/tools/output-churn.sh SESSION` (two outputs). Files never asks winit for a monitor today.
  - Monitor renders with wgpu by default too (its HANDOFF Round 5). Its screenshots showed one tiny-skia divergence,
    fixed in glass's iced_tiny_skia: a quad's shadow was drawn under the quad itself (visible through a translucent
    quad) and a blur-0 shadow was NaN; now only outside the quad, as wgpu (`tests/shadow_under_quad.rs`). Files'
    tiny-skia fallback gets the same.
  - Launchers show their `Name=` in the user's language (glass `desktop_entry`); rename and Properties keep the file
    name; the info panel shows both (`docs/screenshots/launcher-*.png`).

- Lane 2026-12-12 (file chooser, handoff v8 §6): `minice-files --portal` is an
  `org.freedesktop.impl.portal.FileChooser` backend (`src/portal/`): OpenFile / SaveFile / SaveFiles, every option
  parsed into `ChooserRequest` (request.rs), the reply built and checked against the request (response.rs), one dialog
  process per request through the `Chooser` seam (chooser.rs: `--chooser-ui`, JSON in, one result line out; Close kills
  it; it dies with the service; an updated binary starts new dialogs), last folder per app (memory.rs), xdg-foreign
  parent (foreign.rs). The dialog is Files' own window in a chooser mode (`App::chooser`, `src/portal/dialog/`): six
  variants, Replace sheet, choices, filters, New folder; Files' views gained sizes (`header::Bar`,
  `sidebar::chooser_view`, `info_panel::preview_box`, `FileView::chooser`). `install.sh --file-dialogs` /
  `uninstall.sh --file-dialogs` (README "File dialogs"). NOT installed on the owner's desktop (coordinator: only when
  told). Shots: `docs/screenshots/chooser-*.png` (`tools/chooser-shot.sh SESSION NAME SCRIPT -- METHOD HANDLE opts`,
  fixture `tools/chooser-fixture.sh`). Brave in a session: Ctrl+O -> this dialog -> the file opened in Brave.
- Lane 2026-12-12, round 2 (the chooser's three gaps against §6):
  - Over the asking window: the vendored winit sets the xdg-foreign parent (`import_toplevel` + `set_parent_of`) and
    makes the window an `xdg_dialog_v1` (`set_modal` when the request is modal, the default) BEFORE its first commit
    (glass `dialog_parent::set_for_next_window`, called in `portal::run_dialog`; vendor/README.md). KWin then centres
    the dialog on the parent (only a dialog is centred: with the parent alone it opened centred on the screen) and
    keeps it above. Files' late import (`foreign.rs`, `Msg::Parent`) is gone. Proof: `tools/chooser-parent-test.sh`
    (glass `examples/foreign_parent` as the asking app, moved off-centre: a smaller and a bigger parent, centre
    offset 0 px; the requests come before the first commit in WAYLAND_DEBUG). Shot `docs/screenshots/chooser-over-parent.png`.
  - Dimming: KWin's own "Dialog Parent" effect (enabled by default) dims the parent of a modal dialog: brightness
    60 % and saturation 40 %, 300 ms, both ways. Measured on a (60, 140, 240) parent: (91, 110, 148). The design's
    black 42 % would be (35, 81, 139): KWin's is lighter and greyer. Not modal: the parent is untouched. No own dim
    surface (a client cannot draw on another app's window, and a child surface would fight KWin's).
  - Recent (`src/recent.rs`): a virtual place `recent:///` read from `$XDG_DATA_HOME/recently-used.xbel` (GTK's and
    KDE's file); entries keep their folder (`Extra::dir`, `Listing::path_of`); rows show where the file lives under
    its name and "Used" is the last use. Open lists files the filter takes (listed again on a filter change), Save
    and the folder variants list the folders recent files are in; nothing is saved or chosen "in" Recent without a
    selected folder (`accept`, `accept_label`). Private and gone entries are skipped; GTK's
    `gtk-recent-files-enabled=false` / KDE's `UseRecent=false` hide it. Open / Save write the chosen files back
    (GTK's dialog does too): the bookmark's times or a new bookmark, by temp file + fsync + rename (mode kept); a
    file that is not XBEL is never touched. Proof: `tools/chooser-recent-test.sh` on the fixture's xbel (double-click
    opens, Save into a recent folder, both written back, still well-formed). Shot `docs/screenshots/chooser-recent.png`.
  - Rise: glass `rise` draws the whole dialog 10 px low at 96 % and eases it into place in 300 ms (the renderer's
    transformation; layout and input unchanged), started when the window exists; none with reduced motion.
    `MINICE_SLOW_MOTION=10` slows it to look at (script `shot`s).

- Lane 2026-12-12, smooth motion (owner: "not smooth"; smooth on his 190 Hz HDMI-A-1, choppy on the 260 Hz DP-1):
  every animation now follows the display's frame callbacks (glass `frames()`), never a timer. The info panel, toast,
  menus and the chooser's rise were stepped by a 60 a second timer (16 ms = 3.04 refreshes at 190 Hz, a steady
  cadence; 4.16 at 260 Hz, 4 and 5 refreshes mixed: judder), the copy sheen by a 33 ms redraw; the file view's scroll,
  springs and fades were already per frame (and smooth at 260 Hz before). `tools/anim-bench.sh SESSION SCENE HZ`
  (copy | info | scroll | idle) on a session output at 260 Hz (`kscreen-doctor ...addCustomMode.2560.1440.260000.full`):

  | scene (260 Hz) | before: frames/s, cadence | now | CPU before -> now | GPU ms/s before -> now | VRAM |
  |---|---|---|---|---|---|
  | info slide | 48 (60 Hz timer), 4-5 refreshes apart | 200 (every refresh while moving) | 6.5 -> 13.6 % | 14 -> 36 | 148 -> 116 MiB |
  | copy sheen | 36 (33 ms), 8-9 refreshes apart | 260, every refresh | 3.5 -> 20.9 % (with the copy) | 16 -> 82 | 180 -> 132 MiB |
  | scroll | 260, every refresh | 260, every refresh | 21.0 -> 20.4 % | 137 -> 98 | 180 -> 140 MiB |
  | idle | none | none | 0 % | 0 | |

  RSS / PSS 103-105 / 56-58 MiB in all. The GPU and VRAM drop is glass's iced_wgpu fix (meshes resolved only where
  they are). A window moved between a 260 and a 190 Hz output switches rate at once (259.7 -> 189.4 -> 259.4 frames/s,
  measured). Present mode stays Fifo (Mesa uses wp_fifo_v1); Mailbox paced worse in the session.

## Left, in priority order
- File chooser: the parent's dim is KWin's (brightness 60 % + saturation 40 %), not black 42 %. During the 300 ms rise
  KWin's blur and shadow cover the full window while the drawn dialog is up to 4 % smaller (a thin blurred rim).
  Recent in Files' own sidebar: not designed. The rows' stagger is Files' (22 ms / 330 ms, not 20 / 280). Devices show
  mounted disks only (a dialog does not unlock or mount).
- tiny-skia scrolling (the fallback) still repaints the whole view: 31 fps for a big grid. The real fix is scrolling by
  blitting in iced_tiny_skia's compositor: detect a layer whose primitives all moved by one whole-pixel dy since the
  buffer's age, memmove its region, damage only the exposed strip, what changed besides, the corners of quads under it
  that are not plain interior (`interior_rect`) and the footprints of layers above it (the sticky header).
- xdg-toplevel-icon-v1: winit 0.30 does not implement it and owns the xdg_toplevel, so a run from the build dir
  shows the generic icon until install.sh has put the .desktop in place.

0b. Not proven live: the real UDisks2 actions (only the fake bus; the owner does the first real unlock). Folder previews ("a hint of the content") not done. The Properties tile could show
   the file's thumbnail. Monitor has its own copy of the icon lookup (src/data/desktop.rs): move it to glass `icons`.
   The watcher's inotify thread still receives IN_OPEN floods (notify 8 hard-codes the mask; 0.1 % CPU on ~ with
   agents' git): the `inotify` crate with a mask without OPEN would end it.
1. FileManager1 ignores the caller's `startup_id` (an XDG activation token): winit cannot activate an existing window
   with a foreign token, so a running Files is raised with `window::gain_focus` only (KWin may just flash it).
2. The drag-and-drop end-to-end test went with the minice-comp harness; a vplasma port (vinput.sh drags between two
   windows) would bring it back.
3. Not designed (§6), left as is: light palette (Pearl works, untuned), small windows (info panel hides < 940 px,
   min 720×420), Properties = opens the info panel.

## Running programs (2026-12-14, owner: KIO refused `~/Games/Astra-preview/Astra.x86_64`)
- `opener::classify` (first bytes + mode; `.desktop` by name): ELF program + exec bit -> runs at once; #! + exec ->
  Run / Open / Cancel; ELF program without exec -> "Make executable and run" (u+x); `.desktop` -> `gio launch` when
  executable or under an XDG applications dir, else "Trust and launch" (u+x) / "Open as text"; else `xdg-open`.
  Libraries, `.o`, core dumps and scripts without exec go to `xdg-open`. "Open" opens the text in the text/plain
  default (Kate) through `gio launch`: xdg-open gave the script to kitty, which offered to run it.
- Start: `spawn_detached` = setsid + execv in pre_exec (ENOENT/ENOEXEC/a missing interpreter come back as a toast;
  glibc's execvp would quietly retry through /bin/sh), cwd = the target's folder, stdio null, a systemd user scope
  `app-org.minice.Files-<name>-<pid>.scope` (Files started by D-Bus activation lives in a service unit whose stop
  kills its cgroup), a `reap` thread. ETXTBSY (a fork elsewhere holding a fresh file) is retried.
- The chooser never opens or runs a file (`open_idx`; Alt+Down used to reach xdg-open there).
- Checked in vplasma `files-launch` (fixture `~/buildfs/tmp/launch-fixture`): an exec ELF ran without a question and
  outlived Files (own session, reparented to systemd); each answer ran / chmodded / launched; script commands
  `open NAME`, `launch-reply run|open|cancel`. Dialogs: `docs/screenshots/launch-dialogs.png`.

## Location bar as text (2026-12-14, owner)
- A click on the capsule beside the crumbs (or on the current folder's crumb), Ctrl+L or F6: the crumbs become a field
  (`src/location.rs`, `header::location_field`) holding `~/…`, all selected; same size, glyph, an accent ring. Enter:
  a folder opens; a file opens its folder with it selected (Save in the chooser also takes its name); otherwise a red
  ring and hint ("Not found", "Not a folder", "No access", "Not a local path", "Type a path") and the field stays.
  Accepts `~`, relative to the shown folder, `..`, `file://` (percent-decoded), a trailing `/` (must be a folder),
  quotes and blanks around a pasted path; no `$VARS`. Tab completes folder names (as typed, else any case).
  Escape, a click outside or a context menu: the crumbs, nowhere gone (iced has no blur message: a left press asks
  `is_focused`).
  While open the view gets no keys (`location::key_while_editing`); in the chooser Enter is the field's, not Open,
  and Escape closes the field, not the dialog. Resolving and listing run on an io thread (a dead mount cannot hang).
  Checked with real input in vplasma `files-loc` (vinput: click, Ctrl+A, Delete, Backspace, Down, F2, letters,
  Ctrl+V of a path / a `file://` URI / a file, Tab, Esc, click outside; chooser Open and Save):
  `docs/screenshots/location-bar.png` (idle | edit | error), `chooser-location.png`. Script: `location`,
  `location-text TEXT`, `location-enter`.

## Russian (2026-12-14, owner: "if the system language is Russian, Russian; if English, English")
- The language: glass `i18n::lang()` (`MINICE_LANG`, the first entry of `LANGUAGE`, `LC_ALL`, `LC_MESSAGES`, `LANG`;
  `ru…` → Russian, else English). `.desktop` names of other apps follow the same order (`desktop_entry::messages_locale`).
- `src/lang.rs`: `tr("Open")`, `trf("Delete “{first}”?", &[..])`, `trn("{n} file|{n} files", n)` (Russian
  `one|few|many`), `trk!("…")` for keys in `const` tables; `RU` is the English→Russian table (287 entries). Sizes
  (`places::human_size`: КБ/МБ/ГБ, decimal comma, 1 байт / 3 байта / 5 байт), dates (`file_view::date_text`:
  «Сегодня, 12:40», «3 дек», «12 мар 2024») and io errors (`lang::io_error`) go through it. Test builds speak
  English unless a test scopes Russian (`i18n::scoped`).
- Tests (`lang::tests`): every key used has a Russian entry, every entry is used, slots and plural forms match, and no
  English-looking literal is left outside `tr`/`trf`/`trn`/`trk!` (glass `i18n::audit`; `ALLOWED` names each
  exception and why). New UI text: wrap it, add the Russian line, run `cargo test lang::`.
- Fit: the conflict sheet widens (460) and sizes buttons by caption when the captions are long; kinds read
  "PNG-изображение" so a narrow Kind column keeps the format; the info panel's "Open with" is «Открыть в…».
- Shots: `MINICE_VPLASMA_LANG=ru_RU ~/dev/minice-desktop/tools/vplasma.sh start SESSION`, then
  `tools/lang-shots.sh SESSION` (main list menu props info dialog delete location chooser; `MINICE_LANG=en` for the
  English ones) -> `~/buildfs/tmp/files-shots/lang/`.

## Differs from the design (on purpose)
- List columns 46/15/20/19 % (what the mockup's browser table renders, not its 50/14/22/14).
- Menu/panel/toast motion: fade + small offset (iced has no transforms, no 96 % scale).
- Shadow on GNOME: none (no client shadow protocol). Kind labels come from the engine ("TOML config").

## Run it in the vplasma session `files`
```
~/dev/minice-desktop/tools/vplasma.sh start files      # Minice theme: MINICE_ONLY=org.minice.clockload
                                                      #   MINICE_PALETTE=aurora tools/vplasma.sh exec files -- tools/apply-test.sh
cargo build --release
tools/vfiles.sh files [--breeze] [--layout XIA/M] [--live-config] -- [DIR] [--script FILE]
tools/session-shot.sh files NAME SCRIPT [vfiles args]  # one state -> ~/buildfs/tmp/files-shots/NAME.png
tools/readme-shots.sh files [NAME...]                  # the README's screenshots -> docs/screenshots/
tools/vrun.sh files files stop                         # stop by PID; never pkill
~/dev/minice-desktop/tools/vplasma.sh stop files
```
Fixture: `tools/mockup-fixture.sh` (only under ~/buildfs/tmp/files-test-*). Scripts: see `src/script.rs` header.
Env: MINICE_GLASS=0, MINICE_BUTTONS=circles, MINICE_REDUCED_MOTION=1, MINICE_FILES_THROTTLE_MS=60 (slow copies).
