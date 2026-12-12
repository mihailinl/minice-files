# Minice Files: handoff (2026-12-11)

Repos: `~/dev/minice-files` (app), `~/dev/minice-glass` (shared kit, `READY` = its HEAD; API in its README; apps'
requests in its REQUESTS.md, all served on 2026-12-11).
Target dir `~/buildfs/cargo-targets/minice-files`, `TMPDIR=~/buildfs/tmp`. Tests: files 113 (+1 ignored: the session's fake
UDisks2), glass 57, `tools/test-install.sh`, vendored iced_tiny_skia 9 (`cargo test -p iced_tiny_skia` in glass), all green; clippy clean.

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

## Left, in priority order
- Scrolling cost: ~93 % of a core at 60 Hz for a big window (software rendering every frame); on a 260 Hz screen it
  cannot keep up. Options: profile the frame (no perf on this box; a sampling profiler or tracing spans), cache
  rendered tiles, or a GPU renderer (wgpu would need the transparent-surface path checked on KWin).
- winit 0.30.13 panics "failed to get pointer data" (seat/pointer/mod.rs:409) when pointer devices come and go
  quickly (seen with vinput.sh run once per wheel step); a real mouse unplugged/replugged may hit it. Use one
  vinput command per gesture in sessions; a winit patch or update would fix it.
- xdg-toplevel-icon-v1: winit 0.30 does not implement it and owns the xdg_toplevel, so a run from the build dir
  shows the generic icon until install.sh has put the .desktop in place.
- Grid/list labels of .desktop launchers show the file name ("steam.desktop"), not the entry's Name=.

0b. Not proven live: the real UDisks2 actions (only the fake bus; the owner does the first real unlock). Folder previews ("a hint of the content") not done. The Properties tile could show
   the file's thumbnail. Monitor has its own copy of the icon lookup (src/data/desktop.rs): move it to glass `icons`.
   The watcher's inotify thread still receives IN_OPEN floods (notify 8 hard-codes the mask; 0.1 % CPU on ~ with
   agents' git): the `inotify` crate with a mask without OPEN would end it.
1. FileManager1 ignores the caller's `startup_id` (an XDG activation token): winit cannot activate an existing window
   with a foreign token, so a running Files is raised with `window::gain_focus` only (KWin may just flash it).
2. minice-monitor should call `minice_glass::kwin_effects::keep_own_frame("org.minice.Monitor")` at start (its
   window gets the same black outline while KDE Rounded Corners is loaded).
3. The drag-and-drop end-to-end test went with the minice-comp harness; a vplasma port (vinput.sh drags between two
   windows) would bring it back.
4. Not designed (§6), left as is: light palette (Pearl works, untuned), small windows (info panel hides < 940 px,
   min 720×420), Properties = opens the info panel.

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
