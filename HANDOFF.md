# Minice Files: handoff (2026-12-11)

Repos: `~/dev/minice-files` (app), `~/dev/minice-glass` (shared kit, `READY` = fa0fb80; API in its README).
Target dir `~/buildfs/cargo-targets/minice-files`, `TMPDIR=~/buildfs/tmp`. Tests: files 76, glass 45, all green.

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

## Left, in priority order
3. README.md of minice-files is still the old MiniceOS text: rewrite (screenshots, build, install, architecture
   map: view/{header,sidebar,pane,info_panel,overlays,style}.rs, ui/{file_view,tiles,progress}.rs, tabs.rs,
   info.rs, keys.rs, script.rs, engine unchanged). `minice-files.desktop`: drop "(MiniceOS)", add install steps
   (`cargo build --release`, copy to ~/.local/bin and ~/.local/share/applications, icon).
4. Stale tools from MiniceOS: `tools/{kwin-run,kde-scene,shots,perf,dnd-test,overlay-test}.sh` reference
   minice-comp / old UI; port or delete. `opener.rs` still has MiniceOS bridge/apk paths (harmless).
7. Clippy leftovers in the engine (opener.rs `.last()`, fsops.rs) and glass `screen.rs` (2 warnings).
8. Not designed (§6), left as is: light palette (Pearl works, untuned), small windows (info panel hides < 940 px,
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
tools/vrun.sh files files stop                         # stop by PID; never pkill
~/dev/minice-desktop/tools/vplasma.sh stop files
```
Fixture: `tools/mockup-fixture.sh` (only under ~/buildfs/tmp/files-test-*). Scripts: see `src/script.rs` header.
Env: MINICE_GLASS=0, MINICE_BUTTONS=circles, MINICE_REDUCED_MOTION=1, MINICE_FILES_THROTTLE_MS=60 (slow copies).
