# minice-files

The MiniceOS file manager: Finder-like (macOS 26/27 layout, our own art), fast, and safe with real files. Runs in
MiniceOS and natively on KDE (`make files` at the repo root, `make install-files` into `~/.local`).

![icons](docs/screenshots/03-selection.png)

## Design
- **Window**: client-side decorations. Full-height translucent sidebar (0.70 alpha: the compositor's alpha-masked blur
  in MiniceOS; on KDE blur behind the sidebar only, through `ext_background_effect_v1` or `org_kde_kwin_blur`; solid
  when the compositor offers neither), traffic lights in the toolbar row, back/forward capsule,
  semibold title, view switcher, sort menu, search capsule. Toolbar and status line are bars with their own backdrop
  over the content; a hairline under the toolbar appears once icons scroll under it. Outside MiniceOS KWin draws the
  window shadow (`org_kde_kwin_shadow`, tiles from `minice_ui::window_fx`); the window geometry stays the surface.
  "MiniceOS" means our Wayland display is the one in `$XDG_RUNTIME_DIR/minice/wayland-display` (contract, IPC). Window radius 16 (contract, "Client-side decorations");
  inner shapes follow the concentric rule (capsule radius = half height, segment 15 - 3 = 12, menu items 10 - 5 = 5).
  Selection backings use continuous corners (`minice_ui::squircle`).
- **Views**: Icons (64 px, two-line labels: rounded backing behind the icon, accent capsule behind the label) and
  List (Name / Date Modified / Size / Kind, sortable headers, 24 px rows, joined accent pills). Hover and selection
  animate with springs; a view switch crossfades (180 ms); scrolling uses minice-ui's spring/momentum physics.
- **Icons**: `assets/gen-icons.py` (folders incl. special-folder glyphs and a drop-target state, document kinds,
  disk, monochrome symbols). Images get real thumbnails that fade in.

## Architecture (`src/`)
- `ui/file_view.rs`: ONE widget that lays out and draws only visible rows/cells, with its own scroll physics; it
  reports intent (`ViewEvent`) and publishes its geometry for hit tests (drops, rename field).
- `model.rs`: entries in arrival order + a sorted `base` and filtered `order` of indices; batches merge in O(n),
  live changes are incremental (no re-sort of 100k entries); big re-sorts run on a worker.
- `lister.rs`: listing streams from a thread (first batch after 48 entries or 4 ms); inotify (`notify`) coalesced
  for 150 ms on the watcher thread, which also stats the changed names.
- `ops/`: copy (FICLONE reflink, then `copy_file_range`, then read/write; O_EXCL), move (`renameat2` NOREPLACE, or
  copy + verify + delete across filesystems), freedesktop Trash with restore, permanent delete, rename, new folder,
  duplicate, undo. `jobs.rs` runs each job on its own thread: progress in atomics (the UI polls at 10 Hz), conflicts
  come back as questions with a reply channel.
- `thumbs.rs`: freedesktop thumbnail cache (`~/.cache/thumbnails/normal`, shared with KDE), low-priority pool whose
  queue is replaced by what is visible (scrolled-away work is dropped), fail markers, decoder panics caught.
- `kind.rs`: extension (built-in table + shared-mime-info `globs2`) then content magic (`infer`).
- minice-ui additions: `squircle`, `text_fit` (cached glyph advances, middle ellipsis, two-line labels), `csd`
  (traffic lights, resize frame), `dnd` (Wayland drag and drop + file clipboard on iced's own connection).
- **No filesystem call on the UI thread**: listing, watching, stat, trash, rename, new folder, free space, places,
  thumbnails and `xdg-open` all run on worker threads.

## Safety
- Nothing is overwritten silently: new files use O_EXCL, renames RENAME_NOREPLACE; clashes ask Replace / Keep both /
  Skip / Stop with "apply to all". **Replace moves the old item to the Trash.**
- Delete moves to the Trash (undoable with Ctrl+Z); permanent delete only with Shift+Delete and a confirmation.
- Symlinks are never followed on delete, trash, move or copy (a link is copied as a link).
- A cancelled or failed copy removes only what the job created; a cross-device move deletes the source only after
  the copy is verified (item count and bytes match).
- Tests and tools only touch `$HOME/buildfs/tmp/files-test-*` (enforced by the scripts).

## Measured (headless KWin + nested minice-comp, release; `tools/perf.sh`, `docs/perf-*.json`)
| | tiny-skia (default) | wgpu |
|---|---|---|
| PSS idle / 100k folder | 22.7 / 35.4 MB | 111 / 124 MB |
| Scroll 100k, fling | 60 fps, p95 16.8 ms, UI 5.9 ms CPU/frame | 60 fps, 0.46 ms CPU/frame |
| Scroll during a 1,000-file copy | 60 fps, max 17.3 ms | 60 fps |
| First paint after navigating, 10k / 100k | < 1 ms after the first batch; listing done 17 / 120-250 ms | same |

First frame 28-33 ms after launch (no session bus; on KDE the portal adds about 2 ms). tiny-skia is the default by
measurement (memory); `ICED_BACKEND=wgpu` overrides. On 144 Hz+ displays wgpu has more headroom.

## Drag and drop
(a) in-app, onto folders and sidebar places, Ctrl copies, default move on the same filesystem / copy across;
(b) drops from other apps (`text/uri-list`); (c) drags out: an in-app drag that leaves the window becomes a Wayland
drag (`minice_ui::dnd`, using the still-held press serial). `tools/dnd-test.sh` proves all three between two windows.
Copy/cut put files on the clipboard in Dolphin/Nautilus formats.

## Tools
`tools/gen-fixture.py`, `tools/kwin-run.sh` (headless KWin, private bus and runtime dir; `COMP=` nests
minice-comp, `SCALE=` sets the output scale), `tools/kde-scene.sh` (inside kwin-run: a striped wallpaper, the app, a
KWin screenshot with blur and shadow via spectacle), `tools/shots.sh`, `tools/perf.sh`, `tools/dnd-test.sh`. Env: `MINICE_FILES_TRACE=1` (timings),
`MINICE_SCROLL_TRACE=<file>`, `MINICE_FILES_THROTTLE_MS` (slow copies for tests).

## Limits
- Columns (Miller) view, spring-loaded folders, recursive search, "Open With", a drag icon for drag-out are missing.
- In MiniceOS there is no `xdg-open`/`shared-mime-info` in the image: opening files shows a notice; kinds use the
  built-in table.
- Outside MiniceOS the shadow needs KWin (GNOME and others: no shadow).
