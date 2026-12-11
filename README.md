# Plasmanest

A portable Rust/egui plasma CAM application. Import parts, arrange them on a sheet, check the cutting plan, and export commented GRBL G-code. The canvas shows retained material, kerf-compensated paths, leads and optional rapid travel together.

## Run

Copy `dist/plasmanest` to an x86-64 Linux computer with an X11 display (or XWayland):

```sh
chmod +x plasmanest
./plasmanest
```

The release executable is statically linked with musl. Software rendering, larger default fonts and toolbar icons are embedded. Native file dialogs use **zenity**, with **kdialog** as a fallback; install one if your desktop does not already provide it. The application itself does not link Qt, GTK, OpenGL or host glibc and does not require Python.

## Use

- **File → Open** loads a `.plasmanest` project or imports STL, 3MF, DXF or SVG into the current project. Projects embed geometry; source files are only needed for **Reload from disk**.
- New projects start with a **400 × 300 mm** sheet, a **5 mm lead-in**, and a **1 mm lead-out**. Enter kerf, feed and pierce delay in **Project properties**, where you can also adjust the lead lengths. **Save / update preset** stores named settings for future projects in `$XDG_CONFIG_HOME/plasmanest/presets.json` (normally `~/.config/plasmanest/presets.json`) for you to load when needed. Existing projects retain their saved settings.
- Delete a saved preset using its trash button in **Load saved preset…**. The current project's cutting settings stay intact.
- Cutting presets save and apply **Pierce Z** and **Cutting Z**, including blank values.
- Select retained material on the canvas or an entry in the files list. Drag to move; drag the rotation handle to rotate (**Shift** snaps to 15°, **Escape** cancels). Right-click a part for transforms, linked/independent copies, reload, enable/disable, fit or delete. Linked copies share geometry, scale, mirror, manual rotation and contour settings; placement remains independent. **Unlink** preserves the current appearance. Contour numbers match between canvas, dropdown and DRC; the selected contour is highlighted in cyan. Contour numbers identify geometry independently of cutting order.
- Drag a corner handle to scale proportionally, or a side handle to scale one local axis; **Shift** on a corner allows independent X/Y scaling. Absolute X/Y factors are visible on the canvas and sidebar. The **1.0×** buttons reset each axis, and **Reset both to 1.0×** restores the imported size. **Escape** cancels a drag, and release creates one undo step. Nonuniform scaling approximates circular arcs as ellipses; resetting to uniform scale restores the original arcs.
- **Reload from disk** replaces a definition's geometry for all linked copies without changing the import frame, pivot or transforms. Independent copies reload separately. Changed contour overrides are flagged for review.
- Select a contour and enable **Spot mark** in **Contour settings** to mark its perimeter centroid. Set **Spot mark dwell** in **Project properties** (default **0.25 s**). The toolpath preview shows each mark as a dot. G-code visits the marks before cutting and pulses the torch while stationary.
- Hover over a part's material to preview the part selection, or near an outline to preview the contour in pale green. Click to select the highlighted target. To set a cutting start, choose **Contour settings → Pick start on canvas**, then click near the desired point. **Use automatic start** restores the default. Cutting paths and spot marks appear in magenta.
- **Draw keep-out** marks a rectangular used/unavailable sheet region. Keep-outs constrain placement, not rapid travel.
- **Nest** opens the saved margin setting; **Nest** inside that window starts a cancellable ten-second search. A quick initial layout gives every part a placement attempt before refinement. Progress shows the best part count, occupied rectangle, material density, elapsed time and current search stage. Arbitrary angles are supported. Parts which cannot be placed are moved outside the sheet and disabled; another run retries automatic exclusions. Auto-nesting never mirrors parts.
- **DRC** checks contours, margins, overlap, keep-outs, kerf failures and leads. Checks run after completed edits when cheap. Stale results are marked; full checks always run before export. Clicking an issue selects its contour and fits the affected part in view.
- **Post-process** opens the G-code save dialog after DRC passes. Failed DRC offers **Export anyway** after showing the issues and generated-path count. It exports those generated paths, with DRC comments; missing cutting values and unbuildable paths cannot be substituted. Output uses millimetres, absolute XY endpoints, normal G2/G3 arcs with start-relative I/J offsets and explicit pierce dwells. Containment determines cut order across the entire sheet, including nested parts.
- **Tools → Settings** saves multiline **Torch-on G-code** and **Torch-off G-code** for all projects in `$XDG_CONFIG_HOME/plasmanest/settings.json` (normally `~/.config/plasmanest/settings.json`). A blank field uses its default, `M3 S{torch_power}` or `M5`. Use `{torch_power}` in a custom torch-on command to insert the project's torch power. Torch-off runs at the start of the job, after each cut and before the program ends. GUI and command-line exports both use these settings.
- In **Tools → Settings**, enter **Between-contour G-code** to run a snippet after torch-off and before the next rapid move. For example, `G4 P1` adds a one-second dwell between successive cuts or spot marks. Leaving it blank skips the snippet.
- **Tools → Settings → Export contour probing requests** adds plasma-wifi comments to eligible cuts by default. **Probe spacing** sets the maximum distance between samples (default **50 mm**). The request follows ignition and the pierce dwell, and the end marker precedes the standalone `M5` line. Spot marks and paths extending beyond the stock or into a keep-out are left unmarked.
- Every G-code export records the exporter’s Git commit and UTC build time in a comment. An asterisk appended to the hash indicates a dirty checkout at build time. Run `plasmanest --version` to view the same information for a binary.
- **Project properties → G-code options → Max deviation** controls straight-segment simplification for smaller G-code (default **0.1 mm**, **0 disables**). The bound applies to all skipped vertices of the compensated path without accumulating across merges. Arcs, start points and leads are preserved; shortcuts that break topology or clearance are rejected. Preview and export use the same shortened paths, while imported geometry stays intact.
- In **Project properties → G-code options**, set **Pierce Z** and **Cutting Z** in millimetres relative to the nominal plate surface. Pierce Z is reached before ignition and also applies to spot marks. The lead-in ramps to Cutting Z, and the cut continues at that height. With a zero-length lead-in, Z reaches the cutting height before XY cutting starts. Leaving a value blank omits its Z move. For uncompensated runs, use the torch-off G-code to program any required travel clearance.
- **File → Save / Save as** saves the editable project. Saving G-code is separate. Unsaved projects prompt before replacement or closing.

Drag empty canvas or use the middle/right mouse button to pan; wheel zooms around the pointer; **F** fits sheet and parts. **Ctrl+wheel** scales the interface. **Ctrl+O/S/N**, **Ctrl+Z/Y**, **Delete**, and **Escape** provide the usual open/save/new, undo/redo, remove and cancel actions. Toolbar icons have tooltips.

## Import behaviour

One file is one indivisible part. All disconnected bodies keep their relative positions.

- **STL:** binary and ASCII, interpreted in mm. Project triangles onto XY/XZ/YZ and select the largest union area, retaining openings and concavities.
- **3MF:** standard mesh resources, build items, component transforms and declared units. Required extensions/external model components are rejected rather than silently omitted.
- **DXF:** lines, circles, arcs, lightweight/classic polylines, ellipses, B-splines and block inserts/arrays. Explicit drawing units are respected; unitless drawings default to mm. Unsupported entities or non-XY extrusion report an import error.
- **SVG:** basic shapes, line/curve/arc paths, group transforms, internal `use` references, physical dimensions and viewBox scaling. Convert text/images, stylesheet-dependent geometry and clipping/masks to plain paths before importing. Circular arcs survive conformal transforms; other curves are approximated with a 0.01 mm target deviation. SVG's downward Y axis is converted to machine coordinates.

No automatic arc fitting from mesh facets is performed. Nesting uses conservative geometry separately from the original cutting contours, with 0.1 mm coarse simplification and finer follow-up attempts. Small holes proven unable to hold another candidate are omitted only from nesting geometry. Search is heuristic and reports unplaced instances rather than declaring them impossible to fit.

## Build and check

```sh
sudo apt install musl-tools
rustup target add x86_64-unknown-linux-musl
./scripts/build.sh
cargo test --locked --release
```

`Cargo.lock` pins dependencies. The build script checks for both an ELF interpreter and shared-library dependencies, and writes a checksum beside `dist/plasmanest`.

Headless commands use the same geometry and CAM engine as the GUI:

```sh
./dist/plasmanest --import examples/bracket.svg /tmp/bracket.plasmanest
./dist/plasmanest /tmp/bracket.plasmanest # enter cutting parameters and save
./dist/plasmanest --check /tmp/bracket.plasmanest
./dist/plasmanest --export /tmp/bracket.plasmanest /tmp/bracket.nc
./dist/plasmanest --export /tmp/bracket.plasmanest /tmp/bracket.nc --ignore-drc
./dist/plasmanest --nest /tmp/bracket.plasmanest /tmp/nested.plasmanest 10
```

The automated GUI smoke check needs Xvfb, xdotool, xclip, zenity, Python Pillow and python-xlib on the development machine only:

```sh
xvfb-run -a -s '-screen 0 1440x1000x24' python3 scripts/ui_smoke.py
```

Use synthetic inputs for repository test fixtures. Private CAD files may be used for local validation, but their names, paths, metadata, geometry and derived artifacts must stay out of source and git history.
