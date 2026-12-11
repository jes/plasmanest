# plasmanest

The plan is to make a CAM program for a plasma cutter.

 * easy import from FreeCAD: STL/3MF mesh import is a first-version requirement, plus DXF and SVG
 * flatten meshes using an axis-aligned silhouette: compare projections onto XY, XZ and YZ and automatically choose the largest projected material area, preserving openings and concavities; the user can mirror the result if needed
 * scale and mirror option
 * rotate/translate for manual nesting
 * tell it the size of your material and mark keep-out zones for already-used or otherwise unavailable sheet regions; these prohibit placing parts, not machine movement
 * auto-nest option, including part-inside-part nesting, with clearance for kerf and leads; proposed algorithm described below, geometry library still to be chosen
 * always cut contained paths before their enclosing paths, across the whole sheet, including parts nested inside other parts' openings; use the full containment hierarchy rather than just cutting all holes first
 * auto lead in/out but option to tweak start/end point or lead distance per profile
 * "settings library" where you can have like kerf width, feed rate, pierce delay stored under names, say "3mm steel"
 * show the shapes & toolpath preview on the same interactive 2d canvas, where "keep parts" are filled in slightly different to background colour; cut automatically goes on correct side and direction
 * output gcode for grbl with clear comments explaining what each section is, I find this useful when manually cutting parts out of FreeCAD's gcode
 * a small separate machine configuration section is enough initially; there is only one target machine currently

## User interface and workflow

Start with a blank, unsaved project and no imported files, with sheet dimensions defaulting to 400 × 300 mm. Use one main window with a menu and icon toolbar above a central 2D canvas, an imported-files list on the left, and a properties sidebar on the right. Parts and toolpath previews share the same canvas. Default body text should be comfortably readable at 18 points; enabled toolbar icons must be bright and visibly distinct from disabled controls. Toolbar tooltips must appear when the pointer rests over them.

### Opening and saving

File -> Open accepts either a saved project or an STL/3MF/DXF/SVG file. Opening a project replaces the current project; opening a geometry file imports it into the current project. File -> New starts a blank project. Before replacing a project or closing the application with unsaved changes, offer Save, Discard and Cancel; cancelling or failing to save must leave the current project open. A failed project load must also leave the current project intact.

File -> Save and Save As save the project, separately from exporting G-code. Indicate unsaved changes in the window title. Geometry imports, reloads, transforms, nesting and project-setting edits update the project's unsaved state.

Use native desktop file pickers: zenity is the preferred helper, with kdialog as a fallback. Support selecting multiple geometry files for import. Do not use a custom in-canvas file browser. Keep helper execution asynchronous so the application can continue to process window events.

### Selection, placement and properties

Clicking a part's filled "keep" area selects the whole imported part, highlights its entry in the files list and opens its settings in the right sidebar. Holes are empty space for selection purposes; a part nested in a hole can be selected directly. Selecting a file in the list gives access to the same properties, including for disabled parts outside the sheet.

Dragging a part translates it as a whole. Selecting it enables toolbar actions for scale, rotation and mirroring, with numeric controls where appropriate. Selection-specific actions are disabled when there is no selection. Manual contour start-point and lead editing remain attached to the selected part's geometry.

Show a draggable rotation handle on the selected part, rotating around its transform pivot and applying the shared manual rotation to linked copies. Shift-drag snaps to 15-degree increments; Escape cancels; releasing the drag creates one undo step and triggers DRC. Right-clicking a part or file-list entry offers scale, rotate, mirror, linked/independent copies, add copies, unlink, fit, enable/disable, reload and delete. Right-button dragging still pans.

Show scale handles on the selected part's oriented bounding frame. Corner drags preserve the existing X:Y scale ratio; Shift permits independent X/Y changes. Side handles change only their corresponding local axis, including on rotated or mirrored parts. Scaling acts about the transform pivot and updates linked copies. Display the absolute X/Y factors relative to the imported geometry on the canvas and in numeric controls, with reset-to-1.0× actions for either axis and both axes. Drag release creates one undo step and runs DRC; Escape cancels. Keep source geometry unchanged. Preserve analytic arcs under uniform scale; nonuniformly scaled circular arcs become ellipses approximated within the physical curve tolerance. Returning to uniform scale restores the source arcs.

Use one job-wide contour numbering scheme on the canvas, in the contour dropdown, in DRC messages and in output comments. Numbers follow instance/contour order independently of cutting order and include invalid and disabled contours. Clicking an outline selects its contour and part. Highlight the selected contour, label it “Contour N”, and use a distinct toolpath color. Clicking a DRC issue selects its part and contour and fits the affected part, including generated leads, into the available canvas. Global issues fit the overall job.

The left sidebar lists imported files and their instances, with enabled-for-cutting eye icons, selection and DRC status. Disabled entries use a crossed-out eye and subdued styling, while their parts remain visible and selectable on the canvas. Provide Reload from disk for each import in its properties or context menu.

Provide an Add copies action beside the selected file, with a count and a Linked / Independent choice. Show linked instances together with a link indicator, and provide Unlink / Make independent on any instance. Independent copies appear as separate entries with distinguishable names. Selection properties must make it clear when an edit applies to a linked group.

With no part selected, show project properties in the right sidebar: sheet dimensions, material preset and cutting settings, including default lead-in/out lengths. Provide a way to return to project properties while a part is selected. Include canvas tools for marking keep-out regions and controls for showing cutting paths, leads and travel moves.

New projects have a 5 mm lead-in and a 1 mm lead-out. They start with no material selected and empty kerf, feed and pierce delay fields. Explicit zero values are distinct from unset fields. Projects with incomplete settings can be saved, imported and arranged, but G-code requires all cutting parameters. Let users save named cutting presets in their user configuration, including leads, and explicitly load them in future projects. Do not automatically select a preset. Existing projects retain their saved parameters.

Provide a delete button alongside each saved preset in the preset dropdown. Persist deletion without changing the current project's settings or applying another preset.

### Nesting, checking and export

Choosing Auto-nest from the menu or toolbar opens a small popover containing the remembered margin in millimetres and a Nest button. Opening the popover does not start rearranging parts. Clicking Nest starts the search; show progress and cancellation while keeping the interface responsive. Apply the resulting placements and show excluded parts in the off-sheet staging area.

During nesting, show elapsed/search-budget time, the current stage, the best number of placed parts, occupied rectangle dimensions and material density. Produce a fast initial arrangement for the whole job before spending time on detailed orientations or no-fit geometry. Bound work per part so an early complex part cannot consume the entire search budget and cause untouched parts to be disabled. Keep the best complete arrangement when later attempts time out.

Provide a DRC toolbar button to explicitly run the full checks. Show the latest check status and issues without replacing the canvas; selecting an issue highlights the affected geometry and part. Cheap checks also run automatically after completed operations, as described in the DRC section.

Clicking Post-process on the toolbar generates the cutting plan and runs full DRC for the current project state. If issues exist, show them for review and offer explicit export override. After a successful check or accepted override, open a save dialog for the GRBL-compatible G-code output. Report successful export or a write error. Exporting G-code does not replace saving the project.

Use suitable, consistent toolbar icons for opening/saving, transforms, nesting, DRC and post-processing. Give every icon a descriptive tooltip and use text alongside the main Nest and Post-process actions where space permits. Bundle icon assets so their appearance does not depend on the laptop's installed fonts or desktop icon theme.

## Parts, imports and projects

One imported file defines one part, even if it contains multiple bodies or disconnected regions. Preserve their relative positions and transform the entire part as a unit. There is no operation to split it into smaller parts. A part instance can be translated, rotated, mirrored and scaled. Arbitrary rotation angles are permitted; automatic nesting must not mirror parts.

Support linked and independent (unlinked) copies. Linked instances share a part definition: imported geometry, scale, mirror state, manual rotation and part-specific cutting settings/contour overrides. Editing these on any instance updates the whole linked group; there is no special original whose deletion breaks the remaining copies. Each instance retains its own translation, enabled state and nesting placement orientation, so copies can be positioned and auto-nested separately. Shared transforms act about each instance's corresponding local pivot rather than rotating or scaling the whole arrangement about a common sheet position. Distinguish the shared manual rotation from the independent placement rotation chosen by nesting.

An independent copy snapshots the current part definition into a separate definition and behaves as a separate import with the same initial content. Later edits or reloads of the original do not change it. It may retain the same source path for its own explicit Reload from disk action; identical paths or geometry do not imply a link. Unlinking an instance preserves its current geometry, settings, placement and appearance while detaching it from future group edits.

Default to millimetres, respecting explicit source units where present and recording any import unit conversion. Preserve circular arcs from formats that supply them, and retain them in toolpath generation and G-code wherever supported by the operation and target machine. Mesh imports retain their faceted contours initially. Fitting arcs to runs of short segments is a possible later feature, requiring a bounded fitting error and topology checks.

Provide a "Reload from disk" action for each imported file, so the user can edit and re-export from FreeCAD, then update the part in place. Remember the source path, import units, chosen mesh projection and coordinate frame. Replace the imported geometry while preserving every instance's translation, rotation, mirror and scale, including the transform pivot. Do not automatically recenter the part or select a new projection based on its changed bounds. Linked copies of that import receive the updated geometry with their own placements retained; independent copies are unaffected. A failed reload leaves the previous geometry intact and reports the error.

Manual start points and lead overrides belong to the part's contours and follow its transforms. On reload, preserve contour-specific overrides where correspondence can be established reliably. If changed topology makes correspondence ambiguous, flag the affected overrides for review rather than silently attaching them to a different contour. Recompute toolpaths and rerun DRC after reload.

Save projects with imported geometry as well as source paths, import settings, quantities, linked-group relationships, shared transforms, independent instance placements, enabled states, sheet size, keep-out zones and settings actually used. Reopening a project must not require its source files to be present or unchanged. Project properties include default lead-in and lead-out lengths, with per-profile overrides, and the last-used automatic nesting margin. Preserve project values independently of later material-library edits.

## Geometry tolerances

Keep geometric accuracy separate from the coarser approximations used to accelerate nesting. Initial configurable defaults are a maximum curve-to-polyline deviation of 0.01 mm when polygon operations need an approximation, and a maximum conservative nesting simplification deviation of 0.1 mm. These are starting values to validate against representative FreeCAD exports and the target machine.

Use double-precision millimetre coordinates for the geometric model. Preserve analytic arcs independently of their polygon approximations. Numerical comparison or coordinate-grid tolerances must be substantially smaller than the curve approximation tolerance, and their error must be included in conservative clearance calculations. Do not use a large numerical epsilon to hide geometric defects or silently close open contours.

## Design rule checking (DRC)

Provide a DRC stage over imported geometry, placements and generated cutting paths. Check for invalid or open contours, self-intersections, material overlaps, insufficient cutting clearance, placement outside the sheet or in keep-out regions, and kerf offsets that erase, split or otherwise invalidate intended features. Keep-out regions constrain placement, not machine travel.

Check actual lead-in/out geometry and the kerf swept by the torch against retained material, including neighbouring parts. Check cutting paths against sheet edges and neighbouring cuts. Numerical tolerances must not allow a known clearance violation to pass. Highlight issues on the shared part/toolpath canvas and identify the affected part or contour in a list. Failed DRC opens an issue review with an explicit “Export anyway” action; no override is remembered for later exports. Only generated paths from the preview can be exported; identify omitted/unbuildable contours. Missing cutting values still require user input. Annotate overridden G-code with its DRC issues.

Run inexpensive affected checks after every completed operation that changes geometry, placement or cutting settings, including imports, reloads, drags, transforms, nesting and kerf/lead/margin edits. A completed drag means mouse release, rather than running full checks on every pointer movement. If full checking is too costly for automatic execution, defer the expensive checks to the DRC toolbar button and post-processing. Run expensive checks in the background and identify results with the project state they checked; do not present old results as current after another edit. Show pending or stale status whenever required checks have not been completed for the current state.

Always run full DRC on the current cutting plan before G-code export. Disabled parts are excluded from the cutting plan. Generate cut-order dependencies across the complete enabled arrangement, including nested parts.

## Post-processing and G-code output

Initially provide one built-in GRBL-compatible post-processor, targeting the existing machine and ../plasma-wifi sender. A general post-processor plugin system and support for other controller dialects are outside the initial scope.

Export the same validated cutting plan shown in the preview, including kerf compensation, leads, feed rates, torch control, pierce delays and containment-based cut order. Exclude disabled parts. Use millimetres and explicit positioning modes, and preserve supported circular arc moves rather than unnecessarily flattening them.

Allow each closed contour to be used for spot marking. Compute the length-weighted centroid of its nominal perimeter in sheet coordinates and display it as a point in the toolpath preview. Execute all marks before the first cut. For each mark, rapid to its point, turn the torch on, dwell for the project's spot mark dwell (default 0.25 seconds), and turn the torch off. Require cutting parameters for jobs that include cuts.

For smaller G-code, simplify straight-segment runs in the compensated cutting plan with a project-specific maximum deviation, defaulting to 0.1 mm; zero disables simplification. Expose this in Project properties → G-code options. Use a Douglas–Peucker-style subdivision that checks every original intervening vertex against the finite replacement segment, rather than repeatedly accumulating local midpoint errors. Reserve output-rounding error within this budget. Preserve start points, incident segments/lead tangents and analytic arcs exactly. Keep the imported geometry, transforms and nominal nesting shapes unchanged. This is an additional deviation allowance from the unsimplified compensated paths, separate from curve tessellation and conservative nesting tolerances.

Retain original DRC findings. Reject simplification if it degenerates or self-intersects a contour, crosses an analytic arc, changes winding/containment relationships, violates sheet/other-part clearances, or creates overlapping kerf sweeps; retain the unsimplified contour in those cases. The requested allowance permits small surface changes to the same part, while protecting material beyond that allowance. Keep containment-based cut order and existing pierce/lead endpoints, and calculate preview, exported moves and path length from the same final plan.

Emit ordinary G2/G3 arcs with absolute X/Y endpoints and start-relative I/J centre offsets, as GRBL expects by default. Do not emit G91.1 or G90.1.

Include readable comments identifying parts, contours and the purpose of each cutting section, so the output can be inspected and individual sections understood when cutting manually. Provide global user settings for multiline torch-on and torch-off G-code. Use them for GUI and headless exports, including DRC overrides. Blank settings use the built-in GRBL commands. Allow the torch-on snippet to reference the project torch power with `{torch_power}`. Emit the torch-off snippet at the start, after each cut and before the program ends.

Provide optional global multiline between-contour G-code. Emit it after the torch-off commands for every cut or spot mark that has a following operation, before the rapid move to that operation.

## Implementation

 * Rust with egui
 * reuse the software-rendered X11 desktop approach from ../plasma-wifi
 * deliver a single copyable, statically linked Linux executable for the same old laptop as the sender, with fonts and resources embedded and no Qt, GTK or OpenGL runtime requirement
 * verify the portable build and canvas responsiveness early with representative parts and toolpath overlays

## Automatic nesting

Use a greedy placement search with repeated attempts and local improvements. The aim is to produce a useful arrangement quickly and improve it with more search time. Support a time limit and cancellation, retaining the best arrangement found so far.

Initially expose a single configuration option when starting auto-nest: a nonnegative margin in millimetres, shared between the outer sheet edge and inter-part spacing. Remember the last-used value in the project and restore it for subsequent runs, including after reopening the project. Search strategy and tuning can remain internal initially.

Measure the margin between nominal material boundaries: each part must be at least this distance from the sheet's outer edge, and the gap between two parts must be at least this distance, including a part nested inside another part's hole. This is the total pairwise gap, not an allowance added in full to both parts. Kerf and lead requirements may demand more room; the chosen margin does not override cutting-clearance checks. DRC checks the saved margin as well as those cutting requirements.

### Placement search

Represent each part as its occupied material, including holes, with allowance for kerf and required spacing. Use bounding boxes to reject obvious collisions cheaply, then polygon geometry for the actual placement decision. Keep-out zones are unavailable sheet regions for this purpose.

For each attempt, choose a part order and try rotations of each part. All angles are allowed: sample orientations initially and refine promising angles rather than imposing a fixed right-angle rotation restriction. Never mirror a part automatically. Start with larger parts first, then explore alternative orders. Use no-fit polygons (regions of forbidden relative positions) and the sheet boundary to find feasible placement regions, including regions inside holes in already-placed parts. Test candidate positions along feasible-region boundaries and favour compact arrangements that leave useful space for the remaining parts.

The normal objective is to place all requested enabled parts while minimising material usage. Pack densely into a broadly rectangular region near a sheet corner, leaving a useful rectangular remainder. Score both the occupied rectangular envelope (including cutting allowances) and the largest remaining usable axis-aligned rectangle, rather than only total density or the number of parts on the sheet. Include sheet-edge-aligned strip arrangements as candidates where these preserve a better rectangular remainder. The precise scoring weights can be tuned with representative jobs.

Improve promising arrangements by changing order or rotation and removing/reinserting parts. A placement inside another part's hole is valid when their occupied material and cutting clearances do not overlap. Do not improve the compactness score simply by dropping requested parts: complete layouts take precedence over partial ones. For partial layouts, show exactly which requested instances remain unplaced.

When no placement is found for a part in the chosen result, move it fully outside the sheet rectangle into a staging area and toggle it off for G-code generation. Keep it visible but subdued, with a crossed-out eye icon in the parts list indicating its disabled state. Do not describe a failed heuristic search as proof that the part cannot fit. Track automatic exclusions so a later nesting run can retry them; explicitly user-disabled parts remain excluded unless re-enabled.

### Conservative simplification

Keep the original contours for toolpath generation and separate simplified shapes for nesting. First remove redundant vertices without changing the material region. Then simplify further within an explicit tolerance in millimetres, reducing the cost of polygon operations.

The simplified material region must contain the original material region; having a larger area alone is not sufficient. Outer boundaries may expand or have small notches filled, while holes may shrink or disappear. Preserve this containment guarantee when adding kerf and spacing allowances. An ordinary simplifier that moves edges in either direction is insufficient without an additional containment guarantee.

Use coarse enclosing shapes for initial search, then finer shapes to tighten promising arrangements and retry fits rejected by the coarse representation. Coarse shapes may miss valid tight fits, but must not admit material collisions.

### Discarding unusable holes

Fill a hole in the nesting representation as soon as it is proven unable to accommodate any other requested part instance at an allowed rotation with the required clearance. Other instances include additional copies of the same part. The original hole remains in the cutting geometry.

Use inexpensive necessary conditions such as area and rotated bounding dimensions to reject impossible fits, followed by geometric fit checks where needed. Failure of a heuristic placement attempt, or failure using an enlarged coarse candidate shape, does not prove that the original part cannot fit. Keep holes whose usability is uncertain.

Cache which part types can potentially fit each hole, taking rotation restrictions, geometry and clearance settings into account. Within a search attempt, temporarily fill holes when none of their potential occupants remain unplaced. Restore those holes if reordering or reinsertion makes such occupants available again.

### Cutting validation

Validate the final arrangement against the original geometry, actual kerf-compensated paths and lead geometry as part of DRC. Repair or reject placements where the cutting paths or leads conflict with retained material, neighbouring cuts or sheet edges. Generate cut-order dependencies from containment across the entire arranged sheet: a nested part's internal cuts precede its outline, which precedes the enclosing hole boundary, and so on outward.

Use robust polygon offsetting for contours made entirely of straight mesh segments; use the arc-preserving offsetter for contours with analytic arcs. Dense near-collinear mesh edges must not produce false split-contour errors.
