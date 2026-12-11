use crate::icons::{self, Icon};
use egui::{Align2, Color32 as C, FontId, Pos2, Rect, RichText, Sense, Stroke, Vec2};
use geo::TriangulateEarcut;
use plasmanest::{
    cam::{self, Plan},
    geometry::{self, P},
    import,
    model::{Definition, KeepOut, Project},
    nesting, presets,
    settings::UserSettings,
};
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver},
    },
    time::{Duration, Instant},
};

const BG: C = C::from_rgb(19, 25, 31);
const SHEET: C = C::from_rgb(39, 49, 59);
const MUTED: C = C::from_rgb(147, 161, 174);
const TEAL: C = C::from_rgb(77, 201, 180);
const GOLD: C = C::from_rgb(246, 191, 92);
const RED: C = C::from_rgb(242, 119, 119);
const CONTOUR: C = C::from_rgb(108, 223, 255);
const CONTOUR_HOVER: C = C::from_rgb(212, 245, 156);
const PART_HOVER: C = C::from_rgb(79, 113, 67);
const TOOLPATH: C = C::from_rgb(255, 139, 229);

#[derive(Clone)]
enum Pending {
    New,
    Open(PathBuf),
    Quit,
}
enum DialogKind {
    Open,
    SaveProject(Option<Pending>),
    Export(String),
}
struct Browser {
    kind: DialogKind,
    rx: Receiver<anyhow::Result<Option<Vec<PathBuf>>>>,
}

enum Loaded {
    Import(PathBuf, import::Imported),
    Project(PathBuf, Project),
    Reload(Project),
}
struct Work {
    rx: Receiver<anyhow::Result<Loaded>>,
    label: String,
}
struct NestWork {
    rx: Receiver<nesting::NestResult>,
    progress: Receiver<nesting::Progress>,
    cancel: Arc<AtomicBool>,
    last: Option<nesting::Progress>,
    started: Instant,
}
struct Visual {
    id: u64,
    shape: geo::MultiPolygon,
    triangles: Vec<[P; 3]>,
    lines: Vec<Vec<P>>,
    min: P,
    max: P,
}
#[derive(Clone, Copy)]
enum ViewFit {
    All,
    Part(u64),
}
struct Drag {
    id: u64,
    start: P,
    pointer: P,
    before: Project,
}
struct RotateDrag {
    definition: u64,
    last_angle: f64,
    delta: f64,
    before: Project,
}
struct RotationHandle {
    pivot: Pos2,
    anchor: Pos2,
    knob: Pos2,
}
#[derive(Clone, Copy)]
enum ScaleAxis {
    X,
    Y,
    Both,
}
struct ScaleHandle {
    position: Pos2,
    axis: ScaleAxis,
    cursor: egui::CursorIcon,
}
struct ScaleDrag {
    definition: u64,
    position: P,
    angle: f64,
    start: P,
    axis: ScaleAxis,
    cursor: egui::CursorIcon,
    before: Project,
}
struct PartFrame {
    position: P,
    angle: f64,
    min: P,
    max: P,
}

struct SettingsDraft {
    values: UserSettings,
    save_error: Option<String>,
}

pub struct App {
    pub project: Project,
    path: Option<PathBuf>,
    dirty: bool,
    revision: u64,
    selected: Option<u64>,
    contour: usize,
    undo: Vec<Project>,
    redo: Vec<Project>,
    plan: Option<Plan>,
    plan_revision: u64,
    drc: Option<Receiver<(u64, Plan, Duration)>>,
    drc_due: bool,
    last_drc: Duration,
    export_due: bool,
    export_override: Option<u64>,
    presets: presets::Store,
    settings: Result<UserSettings, String>,
    settings_draft: Option<SettingsDraft>,
    worker: Option<Work>,
    nest: Option<NestWork>,
    browser: Option<Browser>,
    pending: Option<Pending>,
    quit: bool,
    message: String,
    error: Option<String>,
    last_folder: PathBuf,
    show_issues: bool,
    camera: P,
    zoom: f32,
    fit: Option<ViewFit>,
    visuals: Vec<Visual>,
    visuals_dirty: bool,
    drag: Option<Drag>,
    rotate_drag: Option<RotateDrag>,
    scale_drag: Option<ScaleDrag>,
    pan_start: Option<P>,
    show_paths: bool,
    show_travel: bool,
    show_labels: bool,
    nest_popup: bool,
    copies_popup: bool,
    copies: usize,
    linked: bool,
    transform_popup: Option<bool>,
    mark_keepout: bool,
    keepout_start: Option<P>,
    pick_start: bool,
    ui_scale: f32,
    last_edit: Instant,
    native_window: u32,
    import_queue: std::collections::VecDeque<PathBuf>,
}
impl App {
    pub fn new() -> Self {
        let preset_path = presets::Store::default_path();
        let (presets, preset_error) = match presets::Store::load(preset_path.clone()) {
            Ok(store) => (store, None),
            Err(error) => (
                presets::Store::empty(preset_path),
                Some(format!("Could not load cutting presets: {error:#}")),
            ),
        };
        Self {
            project: Project::default(),
            path: None,
            dirty: false,
            revision: 0,
            selected: None,
            contour: 0,
            undo: vec![],
            redo: vec![],
            plan: None,
            plan_revision: 0,
            drc: None,
            drc_due: false,
            last_drc: Duration::ZERO,
            export_due: false,
            export_override: None,
            presets,
            settings: UserSettings::load(&UserSettings::default_path())
                .map_err(|e| format!("Could not load user settings: {e:#}")),
            settings_draft: None,
            worker: None,
            nest: None,
            browser: None,
            pending: None,
            quit: false,
            message: "Open a part or a project to begin".into(),
            error: preset_error,
            last_folder: std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")),
            show_issues: false,
            camera: P::new(500., 250.),
            zoom: 0.6,
            fit: Some(ViewFit::All),
            visuals: vec![],
            visuals_dirty: true,
            drag: None,
            rotate_drag: None,
            scale_drag: None,
            pan_start: None,
            show_paths: true,
            show_travel: false,
            show_labels: true,
            nest_popup: false,
            copies_popup: false,
            copies: 1,
            linked: true,
            transform_popup: None,
            mark_keepout: false,
            keepout_start: None,
            pick_start: false,
            ui_scale: 1.0,
            last_edit: Instant::now(),
            native_window: 0,
            import_queue: Default::default(),
        }
    }
    fn busy(&self) -> bool {
        self.worker.is_some() || self.nest.is_some() || self.browser.is_some()
    }
    fn commit(&mut self, before: Project) {
        self.undo.push(before);
        if self.undo.len() > 40 {
            self.undo.remove(0);
        }
        self.redo.clear();
        self.changed();
    }
    fn changed(&mut self) {
        self.export_override = None;
        self.dirty = true;
        self.revision += 1;
        self.visuals_dirty = true;
        self.drc_due = true;
        self.last_edit = Instant::now();
    }
    fn reset(&mut self, project: Project, path: Option<PathBuf>) {
        self.project = project;
        self.path = path;
        self.dirty = false;
        self.revision += 1;
        self.selected = None;
        self.contour = 0;
        self.undo.clear();
        self.redo.clear();
        self.plan = None;
        self.export_due = false;
        self.export_override = None;
        self.drc_due = !self.project.instances.is_empty();
        self.visuals_dirty = true;
        self.fit = Some(ViewFit::All);
        self.rotate_drag = None;
        self.scale_drag = None;
        self.pick_start = false;
        self.mark_keepout = false;
    }
    fn request(&mut self, pending: Pending) {
        if self.dirty {
            self.pending = Some(pending);
        } else {
            self.perform(pending);
        }
    }
    fn perform(&mut self, pending: Pending) {
        match pending {
            Pending::New => {
                self.reset(Project::default(), None);
                self.message = "New project".into();
            }
            Pending::Open(path) => self.load_project(path),
            Pending::Quit => self.quit = true,
        }
    }
    fn browser(&mut self, kind: DialogKind) {
        let name = match &kind {
            DialogKind::Open => String::new(),
            DialogKind::SaveProject(_) => self
                .path
                .as_ref()
                .and_then(|p| p.file_name())
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or("Untitled.plasmanest".into()),
            DialogKind::Export(_) => self
                .path
                .as_ref()
                .and_then(|p| p.file_stem())
                .map(|s| format!("{}.nc", s.to_string_lossy()))
                .unwrap_or("plasma.nc".into()),
        };
        let purpose = match &kind {
            DialogKind::Open => crate::file_picker::Purpose::Open,
            DialogKind::SaveProject(_) => crate::file_picker::Purpose::Project(name),
            DialogKind::Export(_) => crate::file_picker::Purpose::Gcode(name),
        };
        let rx = crate::file_picker::choose(purpose, self.last_folder.clone(), self.native_window);
        self.browser = Some(Browser { kind, rx });
    }

    pub fn open_path(&mut self, path: PathBuf) {
        let ext = path
            .extension()
            .unwrap_or_default()
            .to_string_lossy()
            .to_ascii_lowercase();
        if ext == "plasmanest" || ext == "pnest" || ext == "json" {
            self.request(Pending::Open(path));
        } else {
            // Command-line imports are loaded before the desktop loop starts.
            match import::load(&path, None, None) {
                Ok(data) => {
                    let before = self.project.clone();
                    let id = self.project.add_import(&absolute(&path), data);
                    self.selected = Some(id);
                    self.commit(before);
                    self.fit = Some(ViewFit::All);
                }
                Err(e) => self.error = Some(format!("{e:#}")),
            }
        }
    }
    fn import_background(&mut self, path: PathBuf) {
        let (rx, tx) = {
            let (tx, rx) = mpsc::channel();
            (rx, tx)
        };
        let p = absolute(&path);
        std::thread::spawn(move || {
            let result = std::panic::catch_unwind(|| import::load(&p, None, None))
                .map_err(|_| anyhow::anyhow!("Importer failed on this geometry"))
                .and_then(|r| r)
                .map(|d| Loaded::Import(p, d));
            let _ = tx.send(result);
        });
        self.worker = Some(Work {
            rx,
            label: "Importing geometry…".into(),
        });
    }
    fn load_project(&mut self, path: PathBuf) {
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let result = Project::load(&path).map(|p| Loaded::Project(path, p));
            let _ = tx.send(result);
        });
        self.worker = Some(Work {
            rx,
            label: "Opening project…".into(),
        });
    }
    fn reload(&mut self, did: u64) {
        let mut project = self.project.clone();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let result =
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| project.reload(did)))
                    .map_err(|_| anyhow::anyhow!("Reload failed on this geometry"))
                    .and_then(|r| r)
                    .map(|_| Loaded::Reload(project));
            let _ = tx.send(result);
        });
        self.worker = Some(Work {
            rx,
            label: "Reloading from disk…".into(),
        });
    }
    fn save(&mut self, after: Option<Pending>, save_as: bool) {
        if save_as || self.path.is_none() {
            self.browser(DialogKind::SaveProject(after));
            return;
        }
        let p = self.path.as_ref().unwrap();
        match self.project.save(p) {
            Ok(()) => {
                self.dirty = false;
                self.message = format!("Saved {}", p.display());
                if let Some(a) = after {
                    self.perform(a);
                }
            }
            Err(e) => self.error = Some(format!("{e:#}")),
        }
    }
    fn check(&mut self, export: bool) {
        if export {
            self.export_due = true;
        }
        self.drc_due = false;
        if self.drc.is_some() {
            self.drc_due = true;
            return;
        }
        let project = self.project.clone();
        let revision = self.revision;
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let start = Instant::now();
            let plan = std::panic::catch_unwind(|| cam::build(&project)).unwrap_or_else(|_| Plan {
                issues: vec![cam::Issue {
                    instance: None,
                    contour: None,
                    message: "Geometry check failed; inspect imported contours".into(),
                }],
                ..Default::default()
            });
            let _ = tx.send((revision, plan, start.elapsed()));
        });
        self.drc = Some(rx);
    }
    fn start_nest(&mut self) {
        self.nest_popup = false;
        let project = self.project.clone();
        let cancel = Arc::new(AtomicBool::new(false));
        let c = cancel.clone();
        let (tx, rx) = mpsc::channel();
        let (ptx, prx) = mpsc::channel();
        std::thread::spawn(move || {
            let result = std::panic::catch_unwind(|| nesting::nest(&project, 10., c, Some(ptx)))
                .unwrap_or(nesting::NestResult {
                    instances: project.instances,
                    attempts: 0,
                    placed: 0,
                    total: 0,
                    area: 0.,
                    width: 0.,
                    height: 0.,
                    material_area: 0.,
                    cancelled: true,
                });
            let _ = tx.send(result);
        });
        self.nest = Some(NestWork {
            rx,
            progress: prx,
            cancel,
            last: None,
            started: Instant::now(),
        });
        self.message = "Searching for a compact arrangement…".into();
    }
    fn poll(&mut self, pointer_down: bool) {
        if let Some(w) = &self.worker
            && let Ok(result) = w.rx.try_recv()
        {
            self.worker = None;
            match result {
                Ok(Loaded::Import(path, data)) => {
                    let before = self.project.clone();
                    self.selected = Some(self.project.add_import(&path, data));
                    self.contour = 0;
                    self.commit(before);
                    self.fit = Some(ViewFit::All);
                    self.message = format!("Imported {}", path.display());
                }
                Ok(Loaded::Project(path, p)) => {
                    self.message = format!("Opened {}", path.display());
                    self.reset(p, Some(path));
                }
                Ok(Loaded::Reload(p)) => {
                    let before = std::mem::replace(&mut self.project, p);
                    self.commit(before);
                    self.message = "Reloaded geometry; transforms retained".into();
                }
                Err(e) => self.error = Some(format!("{e:#}")),
            }
        }
        if !self.busy()
            && let Some(path) = self.import_queue.pop_front()
        {
            self.import_background(path);
        }
        if let Some(w) = &mut self.nest {
            while let Ok(p) = w.progress.try_recv() {
                w.last = Some(p);
            }
            if let Ok(result) = w.rx.try_recv() {
                let before = self.project.clone();
                self.project.instances = result.instances;
                self.nest = None;
                self.commit(before);
                self.fit = Some(ViewFit::All);
                self.message = format!(
                    "{}Placed {}/{} parts in {} attempts",
                    if result.cancelled { "Stopped. " } else { "" },
                    result.placed,
                    result.total,
                    result.attempts
                );
            }
        }
        if let Some(rx) = &self.drc
            && let Ok((revision, plan, elapsed)) = rx.try_recv()
        {
            self.drc = None;
            self.last_drc = elapsed;
            if revision == self.revision {
                let valid = plan.valid();
                self.plan = Some(plan);
                self.plan_revision = revision;
                if self.export_due {
                    self.export_due = false;
                    if valid {
                        self.export_gcode(false);
                    } else {
                        self.show_issues = true;
                        self.export_override = Some(revision);
                        self.message = "DRC found issues — review before exporting".into();
                    }
                }
            } else if self.export_due {
                self.drc_due = true;
            }
        }
        if self.drc_due
            && self.drc.is_none()
            && !self.busy()
            && self.drag.is_none()
            && (!pointer_down && self.last_edit.elapsed() > Duration::from_millis(200)
                || self.export_due)
            && (self.last_drc < Duration::from_millis(150) || self.export_due)
        {
            self.check(self.export_due);
        }
    }
    pub fn ui(&mut self, root: &mut egui::Ui, close_requested: bool) -> bool {
        // Panels can leave clipped or transient layout gaps. Paint underneath
        // the whole window so those areas never show a previous frame.
        root.painter().rect_filled(root.max_rect(), 0., BG);
        self.native_window = root
            .ctx()
            .data(|d| d.get_temp(egui::Id::new("native_window")))
            .unwrap_or(0);
        if close_requested {
            self.request(Pending::Quit);
        }
        self.poll(root.ctx().input(|i| i.pointer.any_down()));
        let ctx = root.ctx().clone();
        ctx.send_viewport_cmd(egui::ViewportCommand::Title(format!(
            "{}{} — Plasmanest",
            self.path
                .as_ref()
                .and_then(|p| p.file_name())
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or("Untitled".into()),
            if self.dirty { " *" } else { "" }
        )));
        self.shortcuts(&ctx);
        egui::Panel::top("toolbar").show_inside(root, |ui| self.toolbar(ui));
        egui::Panel::bottom("status").show_inside(root, |ui| self.status(ui));
        if self.nest.is_some() {
            egui::Panel::bottom("nest_progress").show_inside(root, |ui| self.nest_progress(ui));
        }
        if self.show_issues {
            egui::Panel::bottom("issues")
                .resizable(true)
                .default_size(140.)
                .size_range(65.0..=300.)
                .show_inside(root, |ui| self.issues(ui));
        }
        egui::Panel::left("files")
            .resizable(true)
            .default_size(210.)
            .size_range(160.0..=340.)
            .show_inside(root, |ui| self.files(ui));
        egui::Panel::right("properties")
            .resizable(true)
            .default_size(270.)
            .size_range(235.0..=380.)
            .show_inside(root, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| self.properties(ui));
            });
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(BG))
            .show_inside(root, |ui| self.canvas(ui));
        self.dialogs(&ctx);
        if self.busy() || self.drc.is_some() {
            ctx.request_repaint_after(Duration::from_millis(50));
        }
        self.quit
    }
    fn shortcuts(&mut self, ctx: &egui::Context) {
        let scroll = ctx.input(|i| {
            if i.modifiers.ctrl {
                i.raw
                    .events
                    .iter()
                    .filter_map(|event| {
                        if let egui::Event::MouseWheel { delta, .. } = event {
                            Some(delta.y)
                        } else {
                            None
                        }
                    })
                    .sum()
            } else {
                0.
            }
        });
        if scroll.abs() > 0.0 {
            self.ui_scale = (self.ui_scale * (scroll * 0.002).exp()).clamp(0.7, 2.0);
            crate::desktop::set_ui_scale(ctx, self.ui_scale);
        }
        if self.browser.is_some()
            || self.pending.is_some()
            || self.settings_draft.is_some()
            || self.busy()
        {
            return;
        }
        // Inspect modifiers on key events, not only the final frame state:
        // a quick Ctrl+key press/release can fit entirely in one X11 frame.
        {
            if ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::O)) {
                self.browser(DialogKind::Open);
            }
            if ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::S)) {
                self.save(None, false);
            }
            if ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::N)) {
                self.request(Pending::New);
            }
            if ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::Z)) {
                self.undo_action(false);
            }
            if ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::Y)) {
                self.undo_action(true);
            }
        }
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            if let Some(drag) = self.rotate_drag.take() {
                self.project = drag.before;
                self.visuals_dirty = true;
            }
            if let Some(drag) = self.scale_drag.take() {
                self.project = drag.before;
                self.visuals_dirty = true;
            }
            self.mark_keepout = false;
            self.pick_start = false;
            self.selected = None;
        }
        if !ctx.egui_wants_keyboard_input() {
            if ctx.input(|i| i.key_pressed(egui::Key::F)) {
                self.fit = Some(ViewFit::All);
            }
            if ctx.input(|i| i.key_pressed(egui::Key::Delete))
                && self.rotate_drag.is_none()
                && self.scale_drag.is_none()
                && let Some(id) = self.selected.take()
            {
                let before = self.project.clone();
                self.project.remove(id);
                self.commit(before);
            }
        }
    }
    fn undo_action(&mut self, redo: bool) {
        if let Some(drag) = self.scale_drag.take() {
            self.project = drag.before;
            self.visuals_dirty = true;
            return;
        }
        if let Some(drag) = self.rotate_drag.take() {
            self.project = drag.before;
            self.visuals_dirty = true;
            return;
        }
        if redo {
            if let Some(p) = self.redo.pop() {
                self.undo.push(std::mem::replace(&mut self.project, p));
                self.changed();
            }
        } else if let Some(p) = self.undo.pop() {
            self.redo.push(std::mem::replace(&mut self.project, p));
            self.changed();
        }
        if self
            .selected
            .is_some_and(|id| !self.project.instances.iter().any(|i| i.id == id))
        {
            self.selected = None;
        }
    }
    fn toolbar(&mut self, ui: &mut egui::Ui) {
        let ready = !self.busy();
        let selected = self.selected.is_some() && ready;
        ui.horizontal(|ui| {
            ui.label(RichText::new("PLASMANEST").size(16.).strong().color(TEAL));
            ui.separator();
            ui.menu_button("File", |ui| {
                if ui
                    .add_enabled(
                        ready,
                        egui::Button::new("New project                 Ctrl+N"),
                    )
                    .clicked()
                {
                    self.request(Pending::New);
                    ui.close();
                }
                if ui
                    .add_enabled(
                        ready,
                        egui::Button::new("Open…                          Ctrl+O"),
                    )
                    .clicked()
                {
                    self.browser(DialogKind::Open);
                    ui.close();
                }
                if ui
                    .add_enabled(
                        ready,
                        egui::Button::new("Save project                 Ctrl+S"),
                    )
                    .clicked()
                {
                    self.save(None, false);
                    ui.close();
                }
                if ui
                    .add_enabled(ready, egui::Button::new("Save project as…"))
                    .clicked()
                {
                    self.save(None, true);
                    ui.close();
                }
                ui.separator();
                if ui.button("Quit").clicked() {
                    self.request(Pending::Quit);
                    ui.close();
                }
            });
            ui.menu_button("Tools", |ui| {
                if ui
                    .add_enabled(
                        ready && !self.project.instances.is_empty(),
                        egui::Button::new("Auto-nest…"),
                    )
                    .clicked()
                {
                    self.nest_popup = true;
                    ui.close();
                }
                if ui.button("Run DRC").clicked() {
                    self.check(false);
                    ui.close();
                }
                if ui
                    .add_enabled(ready, egui::Button::new("Post-process…"))
                    .clicked()
                {
                    self.check(true);
                    ui.close();
                }
                if ui.button("Fit sheet and parts    F").clicked() {
                    self.fit = Some(ViewFit::All);
                    ui.close();
                }
                ui.separator();
                if ui
                    .add_enabled(ready, egui::Button::new("Settings…"))
                    .clicked()
                {
                    self.settings_draft = Some(SettingsDraft {
                        values: self.settings.as_ref().cloned().unwrap_or_default(),
                        save_error: None,
                    });
                    ui.close();
                }
            });
            ui.separator();
            if icons::button(
                ui,
                Icon::Open,
                "",
                "Open project or import geometry (Ctrl+O)",
                ready,
            )
            .clicked()
            {
                self.browser(DialogKind::Open);
            }
            if icons::button(ui, Icon::Save, "", "Save project (Ctrl+S)", ready).clicked() {
                self.save(None, false);
            }
            if icons::button(
                ui,
                Icon::Undo,
                "",
                "Undo (Ctrl+Z)",
                ready && !self.undo.is_empty(),
            )
            .clicked()
            {
                self.undo_action(false);
            }
            if icons::button(
                ui,
                Icon::Redo,
                "",
                "Redo (Ctrl+Y)",
                ready && !self.redo.is_empty(),
            )
            .clicked()
            {
                self.undo_action(true);
            }
            ui.separator();
            if icons::button(
                ui,
                Icon::Scale,
                "",
                "Scale selected part and linked copies",
                selected,
            )
            .clicked()
            {
                self.transform_popup = Some(true);
            }
            if icons::button(
                ui,
                Icon::Rotate,
                "",
                "Rotate selected part and linked copies",
                selected,
            )
            .clicked()
            {
                self.transform_popup = Some(false);
            }
            if icons::button(
                ui,
                Icon::Mirror,
                "",
                "Mirror selected part and linked copies",
                selected,
            )
            .clicked()
            {
                let id = self.selected.unwrap();
                let did = self
                    .project
                    .instances
                    .iter()
                    .find(|i| i.id == id)
                    .unwrap()
                    .definition;
                let before = self.project.clone();
                let d = self.project.definition_mut(did);
                d.mirror = !d.mirror;
                self.commit(before);
            }
            if icons::button(
                ui,
                Icon::Copy,
                "",
                "Add linked or independent copies",
                selected,
            )
            .clicked()
            {
                self.copies_popup = true;
            }
            if icons::button(
                ui,
                Icon::Keepout,
                "",
                "Draw an unavailable sheet rectangle",
                ready,
            )
            .clicked()
            {
                self.mark_keepout = !self.mark_keepout;
                self.pick_start = false;
            }
            if icons::button(ui, Icon::Fit, "", "Fit sheet and all parts (F)", true).clicked() {
                self.fit = Some(ViewFit::All);
            }
            ui.separator();
            if icons::button(
                ui,
                Icon::Nest,
                "Nest",
                "Configure margin and auto-nest",
                ready && !self.project.instances.is_empty(),
            )
            .clicked()
            {
                self.nest_popup = true;
            }
            if icons::button(
                ui,
                Icon::Check,
                "DRC",
                "Check geometry, clearances and cutting paths",
                ready,
            )
            .clicked()
            {
                self.check(false);
                self.show_issues = true;
            }
            if icons::button(
                ui,
                Icon::Export,
                "Post-process",
                "Validate and export GRBL G-code",
                ready && !self.project.instances.is_empty(),
            )
            .clicked()
            {
                self.check(true);
            }
        });
    }
    fn status(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            let (label, color) = if self.drc.is_some() {
                ("Checking…".to_string(), GOLD)
            } else if self.plan_revision != self.revision || self.plan.is_none() {
                ("DRC pending".to_string(), MUTED)
            } else if let Some(plan) = &self.plan {
                if plan.valid() {
                    let mut label = format!("DRC clear · {} cuts", plan.cuts.len());
                    if !plan.spot_marks.is_empty() {
                        label.push_str(&format!(" · {} spot marks", plan.spot_marks.len()));
                    }
                    (label, TEAL)
                } else {
                    (format!("{} DRC issues", plan.issues.len()), RED)
                }
            } else {
                ("No checks yet".to_string(), MUTED)
            };
            if ui
                .selectable_label(self.show_issues, RichText::new(label).color(color))
                .clicked()
            {
                self.show_issues = !self.show_issues;
            }
            ui.separator();
            if let Some(w) = &self.worker {
                ui.spinner();
                ui.label(&w.label);
            } else if let Some(w) = &self.nest {
                ui.spinner();
                if let Some(p) = &w.last {
                    ui.label(format!(
                        "Nest: {}/{} · attempt {}",
                        p.placed, p.total, p.attempt
                    ));
                } else {
                    ui.label("Building nesting geometry…");
                }
                if ui.button("Stop / keep best").clicked() {
                    w.cancel.store(true, Ordering::Relaxed);
                }
            } else {
                ui.label(&self.message);
            }
        });
    }
    fn nest_progress(&mut self, ui: &mut egui::Ui) {
        let Some(work) = &self.nest else {
            return;
        };
        let elapsed = work.started.elapsed().as_secs_f64();
        ui.horizontal(|ui| {
            ui.strong("Auto-nesting");
            ui.label(format!("{elapsed:.1} / 10 seconds"));
            if ui.button("Stop / keep best").clicked() {
                work.cancel.store(true, Ordering::Relaxed);
            }
        });
        ui.add(egui::ProgressBar::new((elapsed / 10.).clamp(0., 1.) as f32).desired_height(6.));
        if let Some(p) = &work.last {
            ui.horizontal(|ui| {
                ui.colored_label(
                    TEAL,
                    format!("Best layout: {} / {} parts", p.placed, p.total),
                );
                ui.separator();
                ui.label(format!("Occupied: {:.1} × {:.1} mm", p.width, p.height));
                ui.separator();
                ui.label(format!("Material density: {:.1}%", p.utilization));
            });
            ui.label(format!("{} · {} search attempts", p.phase, p.attempt));
        } else {
            ui.label("Preparing geometry and finding an initial layout…");
        }
    }
    fn issues(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.strong("Design rule checks");
            if ui.small_button("Close").clicked() {
                self.show_issues = false;
            }
            if self.plan_revision != self.revision {
                ui.colored_label(GOLD, "Results are stale — run DRC");
            }
        });
        egui::ScrollArea::vertical().show(ui, |ui| {
            if let Some(plan) = &self.plan {
                if plan.issues.is_empty() {
                    ui.colored_label(TEAL, "No blocking issues found.");
                }
                for issue in &plan.issues {
                    let label = issue_label(&self.project, issue);
                    if ui
                        .selectable_label(false, RichText::new(label).color(RED))
                        .clicked()
                    {
                        self.selected = issue.instance;
                        self.contour = issue.contour.unwrap_or(0);
                        self.fit = Some(issue.instance.map_or(ViewFit::All, ViewFit::Part));
                    }
                }
            } else {
                ui.label("Checks will run after edits. Click DRC for a full check.");
            }
        });
    }
    fn files(&mut self, ui: &mut egui::Ui) {
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
        ui.add_space(8.);
        ui.horizontal(|ui| {
            ui.strong("IMPORTED FILES");
            ui.label(RichText::new(self.project.instances.len().to_string()).color(MUTED));
        });
        ui.add_space(8.);
        if ui
            .add_enabled(
                !self.busy(),
                egui::Button::new("+ Open / import…")
                    .min_size(Vec2::new(ui.available_width(), 28.)),
            )
            .clicked()
        {
            self.browser(DialogKind::Open);
        }
        ui.separator();
        let mut toggle = None;
        egui::ScrollArea::vertical().show(ui,|ui| {
            let instances=self.project.instances.clone();
            for instance in &instances {
                let d=self.project.definition(instance.definition).clone();let count=self.project.instances.iter().filter(|i|i.definition==d.id).count();
                let color=if instance.enabled{ui.visuals().text_color()}else{MUTED};
                ui.push_id(instance.id,|ui| {
                    ui.horizontal(|ui| {
                        let (rect,response)=ui.allocate_exact_size(Vec2::splat(23.),Sense::click());icons::paint(ui.painter(),Icon::Eye,rect.min+Vec2::splat(3.),16.,color);
                        if !instance.enabled{ui.painter().line_segment([rect.left_bottom(),rect.right_top()],Stroke::new(1.5_f32,RED));}
                        if response.on_hover_text("Toggle enabled for G-code; disabled parts remain visible").clicked()&&!self.busy(){toggle=Some(instance.id);}
                        let response=ui.selectable_label(self.selected==Some(instance.id),RichText::new(format!("{}  #{}",d.name,instance.id)).color(color)).on_hover_text(format!("{}  #{}",d.name,instance.id));
                        if response.clicked(){self.selected=Some(instance.id);self.contour=0;}
                        response.context_menu(|ui| self.part_context_menu(ui, instance.id));
                    });
                    if count>1 {ui.small(RichText::new(format!("       Linked · {count} instances")).color(TEAL));}
                    if self.plan_revision==self.revision&&self.plan.as_ref().is_some_and(|p|p.issues.iter().any(|e|e.instance==Some(instance.id))){ui.small(RichText::new("       DRC issue").color(RED));}
                });ui.add_space(3.);
            }
            if self.project.instances.is_empty(){ui.add_space(16.);ui.add(egui::Label::new(RichText::new("STL · 3MF · DXF · SVG\n\nEach file stays one part.\nDrag parts on the sheet,\nor use Nest to arrange them.").color(MUTED)).wrap());}
        });
        if let Some(id) = toggle {
            let before = self.project.clone();
            let i = self
                .project
                .instances
                .iter_mut()
                .find(|i| i.id == id)
                .unwrap();
            i.enabled = !i.enabled;
            i.auto_excluded = false;
            self.commit(before);
        }
    }
    fn properties(&mut self, ui: &mut egui::Ui) {
        ui.add_space(8.);
        let enabled = !self.busy();
        if !enabled {
            ui.disable();
        }
        if let Some(id) = self.selected {
            let Some(index) = self.project.instances.iter().position(|i| i.id == id) else {
                self.selected = None;
                return;
            };
            let did = self.project.instances[index].definition;
            let linked = self
                .project
                .instances
                .iter()
                .filter(|i| i.definition == did)
                .count();
            ui.horizontal(|ui| {
                ui.strong("PART PROPERTIES");
                if ui.small_button("Project").clicked() {
                    self.selected = None;
                }
            });
            ui.add_space(8.);
            ui.label(
                RichText::new(&self.project.definition(did).name)
                    .size(16.)
                    .strong(),
            );
            ui.small(format!("Instance #{id}"));
            if linked > 1 {
                ui.colored_label(TEAL, format!("Shape edits apply to {linked} linked copies"));
            }
            let before = self.project.clone();
            let mut changed = false;
            ui.add_space(8.);
            ui.strong("Placement");
            let i = &mut self.project.instances[index];
            changed |= field(
                ui,
                "X",
                &mut i.position.x,
                " mm",
                0.5,
                -1_000_000.0..=1_000_000.0,
            );
            changed |= field(
                ui,
                "Y",
                &mut i.position.y,
                " mm",
                0.5,
                -1_000_000.0..=1_000_000.0,
            );
            changed |= field(
                ui,
                "Placement angle",
                &mut i.angle,
                "°",
                1.0,
                -36000.0..=36000.0,
            );
            if ui.checkbox(&mut i.enabled, "Enabled for cutting").changed() {
                i.auto_excluded = false;
                changed = true;
            }
            ui.separator();
            ui.strong("Shape / linked group");
            let d = self.project.definition_mut(did);
            changed |= scale_fields(ui, d);
            changed |= field(
                ui,
                "Rotation",
                &mut d.rotation,
                "°",
                1.0,
                -36000.0..=36000.0,
            );
            changed |= ui.checkbox(&mut d.mirror, "Mirror horizontally").changed();
            if changed {
                self.commit(before);
            }
            ui.horizontal(|ui| {
                if ui.button("Add copies…").clicked() {
                    self.copies_popup = true;
                }
                if linked > 1 && ui.button("Unlink").clicked() {
                    let before = self.project.clone();
                    self.project.unlink(id);
                    self.commit(before);
                }
            });
            ui.separator();
            ui.collapsing("Source and reload", |ui| {
                let d = self.project.definition(did);
                ui.label(d.source.to_string_lossy());
                for note in &d.import_notes {
                    ui.small(note);
                }
                if icons::button(
                    ui,
                    Icon::Reload,
                    "Reload from disk",
                    "Reload geometry and preserve all transforms",
                    true,
                )
                .clicked()
                {
                    self.reload(did);
                }
            });
            ui.separator();
            ui.strong("Contour settings");
            let n = self.project.definition(did).contours.len();
            if n == 0 {
                return;
            }
            self.contour = self.contour.min(n - 1);
            egui::ComboBox::from_id_salt("contour")
                .selected_text(format!(
                    "Contour {}",
                    self.project.contour_number(id, self.contour)
                ))
                .show_ui(ui, |ui| {
                    for j in 0..n {
                        ui.selectable_value(
                            &mut self.contour,
                            j,
                            format!("Contour {}", self.project.contour_number(id, j)),
                        );
                    }
                });
            let before = self.project.clone();
            let mut changed = false;
            let cin = self.project.lead_in.unwrap_or(0.);
            let cout = self.project.lead_out.unwrap_or(0.);
            let d = self.project.definition_mut(did);
            let ci = self.contour;
            let mut spot_mark = d.is_spot_mark(ci);
            if ui.checkbox(&mut spot_mark, "Spot mark").changed() {
                d.overrides.entry(ci).or_default().spot_mark = spot_mark;
                changed = true;
            }
            if spot_mark {
                self.pick_start = false;
            } else {
                let mut custom = d
                    .overrides
                    .get(&ci)
                    .is_some_and(|o| o.lead_in.is_some() || o.lead_out.is_some());
                if ui.checkbox(&mut custom, "Override lead lengths").changed() {
                    let o = d.overrides.entry(ci).or_default();
                    o.lead_in = custom.then_some(cin);
                    o.lead_out = custom.then_some(cout);
                    changed = true;
                }
                if custom {
                    let o = d.overrides.entry(ci).or_default();
                    changed |= field(
                        ui,
                        "Lead in",
                        o.lead_in.get_or_insert(cin),
                        " mm",
                        0.1,
                        0.0..=1000.0,
                    );
                    changed |= field(
                        ui,
                        "Lead out",
                        o.lead_out.get_or_insert(cout),
                        " mm",
                        0.1,
                        0.0..=1000.0,
                    );
                }
                let manual = d.overrides.get(&ci).is_some_and(|o| o.start.is_some());
                ui.small(if manual {
                    "Manual start point"
                } else {
                    "Automatic start point"
                });
                if ui.button("Pick start on canvas").clicked() {
                    self.pick_start = true;
                    self.mark_keepout = false;
                }
                if manual && ui.button("Use automatic start").clicked() {
                    d.overrides.entry(ci).or_default().start = None;
                    changed = true;
                }
            }
            if d.needs_review {
                ui.colored_label(GOLD, "Reload changed contours. Overrides need review.");
                if ui.button("Clear overrides and accept geometry").clicked() {
                    d.overrides.clear();
                    d.needs_review = false;
                    changed = true;
                }
                if ui.button("Keep overrides — reviewed").clicked() {
                    d.needs_review = false;
                    changed = true;
                }
            }
            if changed {
                self.commit(before);
            }
            ui.add_space(12.);
            if icons::button(ui, Icon::Trash, "Remove", "Remove this instance", true).clicked() {
                let before = self.project.clone();
                self.project.remove(id);
                self.selected = None;
                self.commit(before);
            }
        } else {
            ui.strong("PROJECT PROPERTIES");
            ui.add_space(10.);
            let before = self.project.clone();
            let mut changed = false;
            ui.strong("Sheet");
            changed |= field(
                ui,
                "Width",
                &mut self.project.width,
                " mm",
                5.0,
                1.0..=1_000_000.0,
            );
            changed |= field(
                ui,
                "Height",
                &mut self.project.height,
                " mm",
                5.0,
                1.0..=1_000_000.0,
            );
            changed |= field(
                ui,
                "Nesting margin",
                &mut self.project.margin,
                " mm",
                0.5,
                0.0..=10000.0,
            );
            ui.add_space(10.);
            ui.strong("Material and cutting");
            let mut preset = None;
            let mut delete_preset = None;
            egui::ComboBox::from_id_salt("material")
                .selected_text("Load saved preset…")
                .show_ui(ui, |ui| {
                    if self.presets.presets.is_empty() {
                        ui.label("No saved presets yet");
                    }
                    for (j, preset_) in self.presets.presets.iter().enumerate() {
                        ui.horizontal(|ui| {
                            if ui.selectable_label(false, &preset_.material.name).clicked() {
                                preset = Some(j);
                            }
                            if icons::button(ui, Icon::Trash, "", "Delete this saved preset", true)
                                .clicked()
                            {
                                delete_preset = Some(j);
                            }
                        });
                    }
                });
            if let Some(j) = delete_preset {
                match self.presets.delete(j) {
                    Ok(()) => {
                        self.message = "Preset deleted; project cutting settings retained".into()
                    }
                    Err(e) => self.error = Some(format!("{e:#}")),
                }
            } else if let Some(j) = preset {
                self.presets.presets[j].apply(&mut self.project);
                changed = true;
            }
            changed |= ui
                .add(
                    egui::TextEdit::singleline(&mut self.project.material.name)
                        .hint_text("Name for saved preset")
                        .desired_width(ui.available_width()),
                )
                .changed();
            changed |= optional_field(
                ui,
                "Kerf",
                &mut self.project.material.kerf,
                " mm",
                0.0..=100.0,
                "Required",
            );
            changed |= optional_field(
                ui,
                "Feed",
                &mut self.project.material.feed,
                " mm/min",
                0.1..=100_000.0,
                "Required",
            );
            changed |= optional_field(
                ui,
                "Pierce delay",
                &mut self.project.material.pierce_delay,
                " s",
                0.0..=300.0,
                "Required",
            );
            if ui.button("Save / update preset").clicked() {
                match self.presets.save(&self.project) {
                    Ok(()) => self.message = "Cutting preset saved for future projects".into(),
                    Err(e) => self.error = Some(format!("{e:#}")),
                }
            }
            ui.add_space(10.);
            ui.strong("Default leads");
            changed |= optional_field(
                ui,
                "Lead in",
                &mut self.project.lead_in,
                " mm",
                0.0..=1000.0,
                "Required",
            );
            changed |= optional_field(
                ui,
                "Lead out",
                &mut self.project.lead_out,
                " mm",
                0.0..=1000.0,
                "Required",
            );
            ui.collapsing("G-code options", |ui| {
                changed |= field(ui, "Max deviation", &mut self.project.gcode_deviation,
                    " mm", 0.01, 0.0..=10.);
                ui.small("Simplify short line segments for smaller G-code. Zero disables it; arcs and start points are preserved.");
                changed |= optional_field(
                    ui,
                    "Pierce Z",
                    &mut self.project.pierce_z,
                    " mm",
                    f64::MIN..=f64::MAX,
                    "Unset",
                );
                changed |= optional_field(
                    ui,
                    "Cutting Z",
                    &mut self.project.cutting_z,
                    " mm",
                    f64::MIN..=f64::MAX,
                    "Unset",
                );
                ui.small("Heights are relative to the nominal plate surface. Cutting Z is reached during the lead-in.");
            });
            changed |= field(
                ui,
                "Spot mark dwell",
                &mut self.project.spot_mark_dwell,
                " s",
                0.01,
                0.0..=300.0,
            );
            ui.collapsing("Machine / GRBL", |ui| {
                changed |= field(
                    ui,
                    "Origin X",
                    &mut self.project.machine.origin.x,
                    " mm",
                    1.0,
                    -1_000_000.0..=1_000_000.0,
                );
                changed |= field(
                    ui,
                    "Origin Y",
                    &mut self.project.machine.origin.y,
                    " mm",
                    1.0,
                    -1_000_000.0..=1_000_000.0,
                );
                changed |= field(
                    ui,
                    "Torch S",
                    &mut self.project.machine.torch_power,
                    "",
                    10.0,
                    0.0..=100_000.0,
                );
            });
            if changed {
                self.commit(before);
                self.fit = Some(ViewFit::All);
            }
            ui.separator();
            ui.strong("Keep-out regions");
            let mut remove = None;
            for (j, k) in self.project.keepouts.iter().enumerate() {
                ui.horizontal(|ui| {
                    ui.label(&k.name);
                    if ui.small_button("Remove").clicked() {
                        remove = Some(j);
                    }
                });
            }
            if let Some(j) = remove {
                let before = self.project.clone();
                self.project.keepouts.remove(j);
                self.commit(before);
            }
            if ui
                .button(if self.mark_keepout {
                    "Cancel drawing"
                } else {
                    "Draw keep-out rectangle"
                })
                .clicked()
            {
                self.mark_keepout = !self.mark_keepout;
                self.pick_start = false;
            }
            ui.add_space(12.);
            ui.small(RichText::new("Dimensions and all geometry are in millimetres. Sheet origin is the lower-left corner.").color(MUTED));
        }
    }
}

fn field(
    ui: &mut egui::Ui,
    label: &str,
    value: &mut f64,
    suffix: &str,
    speed: f64,
    range: std::ops::RangeInclusive<f64>,
) -> bool {
    ui.horizontal(|ui| {
        ui.label(label);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.add(
                egui::DragValue::new(value)
                    .range(range)
                    .speed(speed)
                    .suffix(suffix),
            )
            .changed()
        })
        .inner
    })
    .inner
}
fn optional_field(
    ui: &mut egui::Ui,
    label: &str,
    value: &mut Option<f64>,
    suffix: &str,
    range: std::ops::RangeInclusive<f64>,
    hint: &str,
) -> bool {
    ui.horizontal(|ui| {
        ui.label(label);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(suffix.trim());
            let id = ui.make_persistent_id(("cutting_parameter", label));
            let stored = ui.data_mut(|data| data.get_temp::<(String, Option<f64>)>(id));
            let mut text = stored
                .filter(|(_, previous)| previous == value)
                .map(|(text, _)| text)
                .unwrap_or_else(|| value.map(|v| v.to_string()).unwrap_or_default());
            let response = ui.add(
                egui::TextEdit::singleline(&mut text)
                    .id(id)
                    .desired_width(85.)
                    .hint_text(hint),
            );
            if response.changed() {
                *value = text
                    .trim()
                    .parse::<f64>()
                    .ok()
                    .filter(|v| v.is_finite() && range.contains(v));
            }
            ui.data_mut(|data| data.insert_temp(id, (text, *value)));
            response.changed()
        })
        .inner
    })
    .inner
}

fn scale_fields(ui: &mut egui::Ui, definition: &mut Definition) -> bool {
    let mut scales = definition.scales();
    let mut changed = false;
    for (label, value) in [("Scale X", &mut scales.x), ("Scale Y", &mut scales.y)] {
        ui.horizontal(|ui| {
            ui.label(label);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .small_button("1.0×")
                    .on_hover_text(format!("Reset {label} to the imported size"))
                    .clicked()
                {
                    *value = 1.;
                    changed = true;
                }
                changed |= ui
                    .add(
                        egui::DragValue::new(value)
                            .speed(0.01)
                            .range(0.0001..=10000.)
                            .suffix("×")
                            .min_decimals(2)
                            .max_decimals(6),
                    )
                    .changed();
            });
        });
    }
    if ui.small_button("Reset both to 1.0×").clicked() {
        scales = P::new(1., 1.);
        changed = true;
    }
    if changed {
        definition.set_scales(scales);
    }
    changed
}

fn screen_point(rect: Rect, camera: P, zoom: f32, p: P) -> Pos2 {
    rect.center()
        + Vec2::new(
            (p.x - camera.x) as f32 * zoom,
            -(p.y - camera.y) as f32 * zoom,
        )
}

fn resize_cursor(direction: Vec2) -> egui::CursorIcon {
    match ((direction
        .y
        .atan2(direction.x)
        .rem_euclid(std::f32::consts::PI)
        / std::f32::consts::FRAC_PI_4)
        .round() as i32)
        .rem_euclid(4)
    {
        0 => egui::CursorIcon::ResizeHorizontal,
        1 => egui::CursorIcon::ResizeNwSe,
        2 => egui::CursorIcon::ResizeVertical,
        _ => egui::CursorIcon::ResizeNeSw,
    }
}

fn absolute(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| {
        if path.is_absolute() {
            path.to_path_buf()
        } else {
            std::env::current_dir().unwrap_or_default().join(path)
        }
    })
}

fn issue_label(project: &Project, issue: &cam::Issue) -> String {
    format!(
        "{}{}{}",
        issue
            .instance
            .map(|id| format!("Part #{id} · "))
            .unwrap_or_default(),
        issue
            .contour
            .map(|c| format!(
                "Contour {} · ",
                issue
                    .instance
                    .map_or(c + 1, |id| project.contour_number(id, c))
            ))
            .unwrap_or_default(),
        issue.message
    )
}

impl App {
    fn part_context_menu(&mut self, ui: &mut egui::Ui, id: u64) {
        let Some(instance) = self.project.instances.iter().find(|i| i.id == id) else {
            return;
        };
        let did = instance.definition;
        let enabled = instance.enabled;
        let linked = self
            .project
            .instances
            .iter()
            .filter(|i| i.definition == did)
            .count()
            > 1;
        self.selected = Some(id);
        if self.busy() {
            ui.disable();
        }
        if ui.button("Scale…").clicked() {
            self.transform_popup = Some(true);
            ui.close();
        }
        if ui.button("Rotate…").clicked() {
            self.transform_popup = Some(false);
            ui.close();
        }
        if ui.button("Mirror horizontally").clicked() {
            let before = self.project.clone();
            let definition = self.project.definition_mut(did);
            definition.mirror = !definition.mirror;
            self.commit(before);
            ui.close();
        }
        ui.separator();
        for (label, linked) in [("Copy linked", true), ("Copy independent", false)] {
            if ui.button(label).clicked() {
                let before = self.project.clone();
                self.selected = Some(self.project.copy(id, linked));
                self.contour = 0;
                self.commit(before);
                ui.close();
            }
        }
        if ui.button("Add copies…").clicked() {
            self.copies_popup = true;
            ui.close();
        }
        if linked && ui.button("Unlink / make independent").clicked() {
            let before = self.project.clone();
            self.project.unlink(id);
            self.commit(before);
            ui.close();
        }
        ui.separator();
        if ui.button("Fit part in view").clicked() {
            self.fit = Some(ViewFit::Part(id));
            ui.close();
        }
        if ui
            .button(if enabled {
                "Disable for cutting"
            } else {
                "Enable for cutting"
            })
            .clicked()
        {
            let before = self.project.clone();
            let instance = self
                .project
                .instances
                .iter_mut()
                .find(|i| i.id == id)
                .unwrap();
            instance.enabled = !instance.enabled;
            instance.auto_excluded = false;
            self.commit(before);
            ui.close();
        }
        if ui.button("Reload from disk").clicked() {
            self.reload(did);
            ui.close();
        }
        ui.separator();
        if ui.button("Delete").clicked() {
            let before = self.project.clone();
            self.project.remove(id);
            self.selected = None;
            self.contour = 0;
            self.commit(before);
            ui.close();
        }
    }

    fn part_frame(&self) -> Option<PartFrame> {
        let id = self.selected?;
        let instance = self.project.instances.iter().find(|i| i.id == id)?;
        let visual = self.visuals.iter().find(|v| v.id == id)?;
        let angle =
            (self.project.definition(instance.definition).rotation + instance.angle).to_radians();
        let mut local = visual
            .lines
            .iter()
            .flatten()
            .map(|p| (*p - instance.position).rotate(-angle));
        let first = local.next()?;
        let (min, max) = local.fold((first, first), |(min, max), p| {
            (
                P::new(min.x.min(p.x), min.y.min(p.y)),
                P::new(max.x.max(p.x), max.y.max(p.y)),
            )
        });
        Some(PartFrame {
            position: instance.position,
            angle,
            min,
            max,
        })
    }
    fn rotation_handle(&self, rect: Rect) -> Option<RotationHandle> {
        let frame = self.part_frame()?;
        let screen = |p| screen_point(rect, self.camera, self.zoom, p);
        let angle = frame.angle;
        let anchor = screen(
            frame.position + P::new((frame.min.x + frame.max.x) * 0.5, frame.max.y).rotate(angle),
        );
        let knob = anchor + Vec2::new(-angle.sin() as f32, -angle.cos() as f32) * 32.;
        Some(RotationHandle {
            pivot: screen(frame.position),
            anchor,
            knob,
        })
    }

    fn scale_handles(&self, rect: Rect) -> Vec<ScaleHandle> {
        let Some(frame) = self.part_frame() else {
            return vec![];
        };
        let min = frame.min;
        let max = frame.max;
        let mid = (min + max) * 0.5;
        [
            (P::new(min.x, min.y), ScaleAxis::Both),
            (P::new(mid.x, min.y), ScaleAxis::Y),
            (P::new(max.x, min.y), ScaleAxis::Both),
            (P::new(max.x, mid.y), ScaleAxis::X),
            (P::new(max.x, max.y), ScaleAxis::Both),
            (P::new(mid.x, max.y), ScaleAxis::Y),
            (P::new(min.x, max.y), ScaleAxis::Both),
            (P::new(min.x, mid.y), ScaleAxis::X),
        ]
        .into_iter()
        .filter(|(p, axis)| match axis {
            ScaleAxis::X => p.x.abs() > geometry::EPS,
            ScaleAxis::Y => p.y.abs() > geometry::EPS,
            ScaleAxis::Both => p.norm() > geometry::EPS,
        })
        .map(|(local, axis)| {
            let direction = match axis {
                ScaleAxis::X => P::new(1., 0.),
                ScaleAxis::Y => P::new(0., 1.),
                ScaleAxis::Both => local,
            }
            .rotate(frame.angle);
            ScaleHandle {
                position: screen_point(
                    rect,
                    self.camera,
                    self.zoom,
                    frame.position + local.rotate(frame.angle),
                ),
                axis,
                cursor: resize_cursor(Vec2::new(direction.x as f32, -direction.y as f32)),
            }
        })
        .collect()
    }

    fn refresh_visuals(&mut self) {
        if !self.visuals_dirty {
            return;
        }
        self.visuals = self
            .project
            .instances
            .iter()
            .map(|i| {
                let contours = self.project.contours(i);
                let shape = self
                    .project
                    .definition(i.definition)
                    .placement_shape(&contours);
                let triangles = shape
                    .0
                    .iter()
                    .flat_map(|p| p.earcut_triangles())
                    .map(|t| [t.v1().into(), t.v2().into(), t.v3().into()])
                    .collect();
                let lines: Vec<Vec<P>> = contours
                    .iter()
                    .map(|c| {
                        let mut p = c.samples(0.03);
                        if c.closed && !p.is_empty() {
                            p.push(p[0]);
                        }
                        p
                    })
                    .collect();
                // Open/invalid outlines also need usable bounds for DRC focus.
                let mut points = lines.iter().flatten().copied();
                let (min, max) = points
                    .next()
                    .map(|first| {
                        points.fold((first, first), |(min, max), p| {
                            (
                                P::new(min.x.min(p.x), min.y.min(p.y)),
                                P::new(max.x.max(p.x), max.y.max(p.y)),
                            )
                        })
                    })
                    .unwrap_or_else(|| geometry::bounds(&shape));
                Visual {
                    id: i.id,
                    shape,
                    triangles,
                    lines,
                    min,
                    max,
                }
            })
            .collect();
        self.visuals_dirty = false;
    }
    fn contour_at(&self, point: P) -> Option<(u64, usize)> {
        let tolerance = 6. / f64::from(self.zoom);
        self.visuals
            .iter()
            .rev()
            .filter(|v| {
                point.x >= v.min.x - tolerance
                    && point.x <= v.max.x + tolerance
                    && point.y >= v.min.y - tolerance
                    && point.y <= v.max.y + tolerance
            })
            .flat_map(|v| {
                v.lines.iter().enumerate().filter_map(move |(index, line)| {
                    let distance = line
                        .windows(2)
                        .map(|edge| geometry::segment_distance(point, edge[0], edge[1]))
                        .fold(f64::INFINITY, f64::min);
                    (distance <= tolerance).then_some((distance, (v.id, index)))
                })
            })
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, hit)| hit)
    }
    fn part_at(&self, point: P) -> Option<u64> {
        self.visuals
            .iter()
            .rev()
            .find(|v| geometry::point_inside(&v.shape, point))
            .map(|v| v.id)
    }
    fn canvas(&mut self, ui: &mut egui::Ui) {
        self.refresh_visuals();
        let rect = ui.available_rect_before_wrap();
        let response = ui.allocate_rect(rect, Sense::click_and_drag());
        if let Some(target) = self.fit.take() {
            let bounds = match target {
                ViewFit::All => {
                    let mut min = P::default();
                    let mut max = P::new(self.project.width, self.project.height);
                    for v in &self.visuals {
                        min.x = min.x.min(v.min.x);
                        min.y = min.y.min(v.min.y);
                        max.x = max.x.max(v.max.x);
                        max.y = max.y.max(v.max.y);
                    }
                    Some((min, max))
                }
                ViewFit::Part(id) => self
                    .visuals
                    .iter()
                    .find(|v| v.id == id)
                    .map(|v| (v.min, v.max)),
            };
            if let Some((mut min, mut max)) = bounds {
                if let ViewFit::Part(id) = target
                    && self.plan_revision == self.revision
                    && let Some(plan) = &self.plan
                {
                    for cut in plan.cuts.iter().filter(|cut| cut.instance == id) {
                        for p in cut
                            .path
                            .samples(0.03)
                            .into_iter()
                            .chain([cut.pierce, cut.exit])
                        {
                            min.x = min.x.min(p.x);
                            min.y = min.y.min(p.y);
                            max.x = max.x.max(p.x);
                            max.y = max.y.max(p.y);
                        }
                    }
                }
                self.camera = (min + max) * 0.5;
                self.zoom = ((rect.width() - 96.).max(20.) / (max.x - min.x).max(1.) as f32)
                    .min((rect.height() - 140.).max(20.) / (max.y - min.y).max(1.) as f32)
                    .clamp(0.0001, 1000.);
            }
        }
        let to_world = |screen: Pos2, camera: P, zoom: f32| {
            camera
                + P::new(
                    (screen.x - rect.center().x) as f64 / zoom as f64,
                    -(screen.y - rect.center().y) as f64 / zoom as f64,
                )
        };
        let pointer = ui.ctx().input(|i| i.pointer.interact_pos());
        if response.hovered() {
            let scroll = ui.ctx().input(|i| i.smooth_scroll_delta.y);
            if scroll.abs() > 0.0
                && !ui.ctx().input(|i| i.modifiers.ctrl)
                && let Some(pos) = pointer
            {
                let before = to_world(pos, self.camera, self.zoom);
                self.zoom = (self.zoom * (scroll * 0.002).exp()).clamp(0.0001, 1000.);
                let after = to_world(pos, self.camera, self.zoom);
                self.camera = self.camera + (before - after);
            }
        }
        let world = pointer.map(|p| to_world(p, self.camera, self.zoom));
        let handle = self.rotation_handle(rect);
        let handles_enabled = !self.busy() && !self.pick_start && !self.mark_keepout;
        let handle_pressed = handles_enabled
            && handle.as_ref().is_some_and(|handle| {
                ui.input(|i| i.pointer.press_origin())
                    .is_some_and(|p| p.distance(handle.knob) <= 14.)
            });
        let scale_handles = if handles_enabled {
            self.scale_handles(rect)
        } else {
            vec![]
        };
        let press_origin = ui.input(|i| i.pointer.press_origin());
        let scale_pressed = press_origin.and_then(|p| {
            scale_handles
                .iter()
                .filter(|h| p.distance(h.position) <= 9.)
                .min_by(|a, b| p.distance(a.position).total_cmp(&p.distance(b.position)))
        });
        if response.secondary_clicked()
            && let Some(p) = world
            && let Some(id) = self.part_at(p)
        {
            if self.selected != Some(id) {
                self.contour = 0;
            }
            self.selected = Some(id);
            response.context_menu(|ui| self.part_context_menu(ui, id));
        } else if response.context_menu_opened()
            && let Some(id) = self.selected
        {
            response.context_menu(|ui| self.part_context_menu(ui, id));
        }
        if response.drag_started_by(egui::PointerButton::Primary)
            && !self.busy()
            && let Some(p) = world
        {
            if handle_pressed && !self.mark_keepout && !self.pick_start {
                let id = self.selected.unwrap();
                let definition = self
                    .project
                    .instances
                    .iter()
                    .find(|i| i.id == id)
                    .unwrap()
                    .definition;
                let origin = ui.input(|i| i.pointer.press_origin()).unwrap();
                let pivot = handle.as_ref().unwrap().pivot;
                self.rotate_drag = Some(RotateDrag {
                    definition,
                    last_angle: (pivot.y - origin.y).atan2(origin.x - pivot.x) as f64,
                    delta: 0.,
                    before: self.project.clone(),
                });
            } else if let Some(handle) =
                scale_pressed.filter(|_| !self.mark_keepout && !self.pick_start)
            {
                let id = self.selected.unwrap();
                let instance = self.project.instances.iter().find(|i| i.id == id).unwrap();
                let definition = self.project.definition(instance.definition);
                let angle = (definition.rotation + instance.angle).to_radians();
                let origin = to_world(press_origin.unwrap(), self.camera, self.zoom);
                self.scale_drag = Some(ScaleDrag {
                    definition: definition.id,
                    position: instance.position,
                    angle,
                    start: (origin - instance.position).rotate(-angle),
                    axis: handle.axis,
                    cursor: handle.cursor,
                    before: self.project.clone(),
                });
            } else if self.mark_keepout {
                self.keepout_start = Some(p);
            } else if !self.pick_start {
                if let Some(id) = self.part_at(p) {
                    self.selected = Some(id);
                    let i = self.project.instances.iter().find(|i| i.id == id).unwrap();
                    self.drag = Some(Drag {
                        id,
                        start: i.position,
                        pointer: p,
                        before: self.project.clone(),
                    });
                } else {
                    self.pan_start = Some(self.camera);
                }
            }
        }
        if response.dragged_by(egui::PointerButton::Primary) {
            if let Some(drag) = &mut self.rotate_drag {
                if let (Some(handle), Some(pointer)) = (&handle, pointer) {
                    let angle =
                        (handle.pivot.y - pointer.y).atan2(pointer.x - handle.pivot.x) as f64;
                    drag.delta += (angle - drag.last_angle + std::f64::consts::PI)
                        .rem_euclid(std::f64::consts::TAU)
                        - std::f64::consts::PI;
                    drag.last_angle = angle;
                    let mut delta = drag.delta.to_degrees();
                    if ui.input(|i| i.modifiers.shift) {
                        delta = (delta / 15.).round() * 15.;
                    }
                    self.project.definition_mut(drag.definition).rotation =
                        drag.before.definition(drag.definition).rotation + delta;
                    self.visuals_dirty = true;
                }
            } else if let (Some(drag), Some(p)) = (&self.scale_drag, world) {
                let local = (p - drag.position).rotate(-drag.angle);
                let initial = drag.before.definition(drag.definition).scales();
                let ratio_x = if drag.start.x.abs() > geometry::EPS {
                    local.x / drag.start.x
                } else {
                    1.
                };
                let ratio_y = if drag.start.y.abs() > geometry::EPS {
                    local.y / drag.start.y
                } else {
                    1.
                };
                let scales = match drag.axis {
                    ScaleAxis::X => P::new((initial.x * ratio_x).clamp(0.0001, 10000.), initial.y),
                    ScaleAxis::Y => P::new(initial.x, (initial.y * ratio_y).clamp(0.0001, 10000.)),
                    ScaleAxis::Both if ui.input(|i| i.modifiers.shift) => P::new(
                        (initial.x * ratio_x).clamp(0.0001, 10000.),
                        (initial.y * ratio_y).clamp(0.0001, 10000.),
                    ),
                    ScaleAxis::Both => {
                        let ratio = (local.x * drag.start.x + local.y * drag.start.y)
                            / (drag.start.x * drag.start.x + drag.start.y * drag.start.y);
                        let ratio = ratio.clamp(
                            (0.0001 / initial.x).max(0.0001 / initial.y),
                            (10000. / initial.x).min(10000. / initial.y),
                        );
                        initial * ratio
                    }
                };
                self.project
                    .definition_mut(drag.definition)
                    .set_scales(scales);
                self.visuals_dirty = true;
            } else if let (Some(d), Some(p)) = (&self.drag, world) {
                if let Some(i) = self.project.instances.iter_mut().find(|i| i.id == d.id) {
                    i.position = d.start + (p - d.pointer);
                    self.visuals_dirty = true;
                }
            } else if self.pan_start.is_some() {
                let delta = response.drag_delta();
                self.camera = self.camera
                    + P::new(
                        -delta.x as f64 / self.zoom as f64,
                        delta.y as f64 / self.zoom as f64,
                    );
            }
        }
        if response.drag_started_by(egui::PointerButton::Middle)
            || response.drag_started_by(egui::PointerButton::Secondary)
        {
            self.pan_start = Some(self.camera);
        }
        if (response.dragged_by(egui::PointerButton::Middle)
            || response.dragged_by(egui::PointerButton::Secondary))
            && self.pan_start.is_some()
        {
            let delta = response.drag_delta();
            self.camera = self.camera
                + P::new(
                    -delta.x as f64 / self.zoom as f64,
                    delta.y as f64 / self.zoom as f64,
                );
        }
        if response.drag_stopped()
            || (!ui.ctx().input(|i| i.focused)
                && (self.drag.is_some() || self.rotate_drag.is_some() || self.scale_drag.is_some()))
        {
            if let Some(drag) = self.scale_drag.take()
                && self
                    .project
                    .definition(drag.definition)
                    .scales()
                    .distance(drag.before.definition(drag.definition).scales())
                    > 1e-8
            {
                self.commit(drag.before);
            }
            if let Some(drag) = self.rotate_drag.take()
                && (self.project.definition(drag.definition).rotation
                    - drag.before.definition(drag.definition).rotation)
                    .abs()
                    > 1e-8
            {
                self.commit(drag.before);
            }
            if let Some(d) = self.drag.take()
                && self
                    .project
                    .instances
                    .iter()
                    .find(|i| i.id == d.id)
                    .is_some_and(|i| i.position.distance(d.start) > 1e-8)
            {
                self.commit(d.before);
            }
            if let (Some(a), Some(b)) = (self.keepout_start.take(), world) {
                let min = P::new(
                    a.x.min(b.x).clamp(0., self.project.width),
                    a.y.min(b.y).clamp(0., self.project.height),
                );
                let max = P::new(
                    a.x.max(b.x).clamp(0., self.project.width),
                    a.y.max(b.y).clamp(0., self.project.height),
                );
                if max.x - min.x > 0.1 && max.y - min.y > 0.1 {
                    let before = self.project.clone();
                    self.project.keepouts.push(KeepOut {
                        name: format!("Keep-out {}", self.project.keepouts.len() + 1),
                        min,
                        max,
                    });
                    self.commit(before);
                }
                self.mark_keepout = false;
            }
            self.pan_start = None;
        }
        if response.clicked()
            && !self.busy()
            && let Some(p) = world
        {
            if self.pick_start {
                if let Some(id) = self.selected
                    && let Some(i) = self.project.instances.iter().find(|i| i.id == id)
                {
                    let i = i.clone();
                    let d = self.project.definition(i.definition);
                    let mut local = (p - i.position).rotate(-(d.rotation + i.angle).to_radians());
                    let scales = d.scales();
                    local.x /= scales.x;
                    local.y /= scales.y;
                    if d.mirror {
                        local.x = -local.x;
                    }
                    local = local + d.pivot;
                    let before = self.project.clone();
                    self.project
                        .definition_mut(i.definition)
                        .overrides
                        .entry(self.contour)
                        .or_default()
                        .start = Some(local);
                    self.commit(before);
                }
                self.pick_start = false;
            } else if !self.mark_keepout {
                if let Some((id, contour)) = self.contour_at(p) {
                    self.selected = Some(id);
                    self.contour = contour;
                } else if !handle_pressed && scale_pressed.is_none() {
                    let part = self.part_at(p);
                    if part != self.selected {
                        self.selected = part;
                        self.contour = 0;
                    }
                }
            }
        }
        self.refresh_visuals();
        let (hovered_contour, hovered_part) = if response.hovered()
            && !self.busy()
            && !self.pick_start
            && !self.mark_keepout
            && !ui.input(|i| i.pointer.any_down())
            && let Some(p) = world
        {
            if let Some(contour) = self.contour_at(p) {
                (Some(contour), None)
            } else {
                (None, self.part_at(p))
            }
        } else {
            (None, None)
        };
        let camera = self.camera;
        let zoom = self.zoom;
        let screen = |p: P| {
            rect.center()
                + Vec2::new(
                    (p.x - camera.x) as f32 * zoom,
                    -(p.y - camera.y) as f32 * zoom,
                )
        };
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 0., BG);
        // Adaptive grid stays sparse at any zoom, without changing model precision.
        let desired = 60. / zoom as f64;
        let power = 10f64.powf(desired.log10().floor());
        let step = if desired / power > 5. {
            power * 10.
        } else if desired / power > 2. {
            power * 5.
        } else {
            power * 2.
        };
        let lo = to_world(rect.left_bottom(), camera, zoom);
        let hi = to_world(rect.right_top(), camera, zoom);
        let mut x = (lo.x / step).floor() * step;
        let mut count = 0;
        while x <= hi.x && count < 200 {
            painter.line_segment(
                [screen(P::new(x, lo.y)), screen(P::new(x, hi.y))],
                Stroke::new(0.5_f32, C::from_rgb(30, 38, 46)),
            );
            x += step;
            count += 1;
        }
        let mut y = (lo.y / step).floor() * step;
        count = 0;
        while y <= hi.y && count < 200 {
            painter.line_segment(
                [screen(P::new(lo.x, y)), screen(P::new(hi.x, y))],
                Stroke::new(0.5_f32, C::from_rgb(30, 38, 46)),
            );
            y += step;
            count += 1;
        }
        let sheet_rect = Rect::from_two_pos(
            screen(P::default()),
            screen(P::new(self.project.width, self.project.height)),
        );
        painter.rect_filled(sheet_rect, 0., SHEET);
        painter.rect_stroke(
            sheet_rect,
            0.,
            Stroke::new(1.0_f32, C::from_rgb(105, 123, 139)),
            egui::StrokeKind::Inside,
        );
        let m = self.project.margin;
        let margin_rect = Rect::from_two_pos(
            screen(P::new(m, m)),
            screen(P::new(self.project.width - m, self.project.height - m)),
        );
        painter.rect_stroke(
            margin_rect,
            0.,
            Stroke::new(0.5_f32, C::from_rgb(73, 88, 101)),
            egui::StrokeKind::Inside,
        );
        painter.text(
            sheet_rect.left_bottom() + Vec2::new(0., 8.),
            Align2::LEFT_TOP,
            format!("{} × {} mm", self.project.width, self.project.height),
            FontId::proportional(15.),
            MUTED,
        );
        let zero = screen(P::default());
        painter.line_segment(
            [zero - Vec2::new(7., 0.), zero + Vec2::new(7., 0.)],
            Stroke::new(1.0_f32, TEAL),
        );
        painter.line_segment(
            [zero - Vec2::new(0., 7.), zero + Vec2::new(0., 7.)],
            Stroke::new(1.0_f32, TEAL),
        );
        for k in &self.project.keepouts {
            let r = Rect::from_two_pos(screen(k.min), screen(k.max));
            painter.rect_filled(r, 0., C::from_rgb(70, 43, 46));
            painter.rect_stroke(r, 0., Stroke::new(1.0_f32, RED), egui::StrokeKind::Inside);
            let mut dx = r.left() - r.height();
            while dx < r.right() {
                let a = Pos2::new(dx.max(r.left()), r.bottom() - (r.left() - dx).max(0.));
                let b = Pos2::new(
                    (dx + r.height()).min(r.right()),
                    r.top() + (dx + r.height() - r.right()).max(0.),
                );
                if a.y >= r.top() && b.y <= r.bottom() {
                    painter.line_segment([a, b], Stroke::new(0.5_f32, C::from_rgb(117, 65, 67)));
                }
                dx += 12.;
            }
            painter.text(
                r.center(),
                Align2::CENTER_CENTER,
                &k.name,
                FontId::proportional(15.),
                RED,
            );
        }
        let mut first_contour = 1;
        for v in &self.visuals {
            let instance = self
                .project
                .instances
                .iter()
                .find(|i| i.id == v.id)
                .unwrap();
            let selected = self.selected == Some(v.id);
            let issue = self.plan_revision == self.revision
                && self
                    .plan
                    .as_ref()
                    .is_some_and(|p| p.issues.iter().any(|i| i.instance == Some(v.id)));
            let fill = if hovered_part == Some(v.id) {
                PART_HOVER
            } else if !instance.enabled {
                C::from_rgb(43, 49, 55)
            } else if selected {
                C::from_rgb(84, 77, 55)
            } else {
                C::from_rgb(49, 87, 86)
            };
            let color = if !instance.enabled {
                C::from_rgb(94, 104, 114)
            } else if selected {
                GOLD
            } else if issue {
                RED
            } else {
                TEAL
            };
            let mut mesh = egui::Mesh::default();
            for triangle in &v.triangles {
                let index = mesh.vertices.len() as u32;
                for p in triangle {
                    mesh.colored_vertex(screen(*p), fill);
                }
                mesh.add_triangle(index, index + 1, index + 2);
            }
            painter.add(egui::Shape::mesh(mesh));
            for (index, line) in v.lines.iter().enumerate() {
                let preselected = hovered_contour == Some((v.id, index))
                    && !(selected && self.contour == index);
                let stroke = if preselected {
                    Stroke::new(3.5_f32, CONTOUR_HOVER)
                } else {
                    Stroke::new(if selected { 2.0_f32 } else { 1.2_f32 }, color)
                };
                painter.add(egui::Shape::line(
                    line.iter().map(|p| screen(*p)).collect(),
                    stroke,
                ));
                if self.show_labels
                    && let Some(p) = line.first()
                {
                    painter.text(
                        screen(*p) + Vec2::new(6., -6.),
                        Align2::LEFT_BOTTOM,
                        (first_contour + index).to_string(),
                        FontId::proportional(14.),
                        color,
                    );
                }
            }
            if self.show_labels && (v.max.x - v.min.x) * zoom as f64 > 40. {
                let name = &self.project.definition(instance.definition).name;
                painter.text(
                    screen(P::new(v.min.x, v.max.y)) + Vec2::new(3., 3.),
                    Align2::LEFT_TOP,
                    format!("{}  #{}", name, instance.id),
                    FontId::proportional(15.),
                    color,
                );
            }
            if selected && let Some(frame) = self.part_frame() {
                let min = frame.min;
                let max = frame.max;
                painter.add(egui::Shape::closed_line(
                    [min, P::new(max.x, min.y), max, P::new(min.x, max.y)]
                        .into_iter()
                        .map(|p| screen(frame.position + p.rotate(frame.angle)))
                        .collect(),
                    Stroke::new(0.8_f32, GOLD),
                ));
                let scales = self.project.definition(instance.definition).scales();
                let label = painter.layout_no_wrap(
                    format!("X: {:.4}×  Y: {:.4}×", scales.x, scales.y),
                    FontId::proportional(14.),
                    GOLD,
                );
                let pos = screen(P::new(v.min.x, v.min.y)) + Vec2::new(0., 14.);
                painter.rect_filled(Rect::from_min_size(pos, label.size()).expand(3.), 2., BG);
                painter.galley(pos, label, GOLD);
            }
            first_contour += v.lines.len();
        }
        // Keep the selection wider than the toolpath so both show when they coincide.
        if let Some(v) = self.visuals.iter().find(|v| self.selected == Some(v.id))
            && let Some(line) = v.lines.get(self.contour).filter(|line| !line.is_empty())
        {
            let points: Vec<_> = line.iter().map(|p| screen(*p)).collect();
            painter.add(egui::Shape::line(points.clone(), Stroke::new(6.0_f32, BG)));
            painter.add(egui::Shape::line(points, Stroke::new(3.0_f32, CONTOUR)));
            let label = painter.layout_no_wrap(
                format!(
                    "Contour {}",
                    self.project.contour_number(v.id, self.contour)
                ),
                FontId::proportional(15.),
                CONTOUR,
            );
            let position = screen(line[0]) + Vec2::new(10., 10.);
            painter.rect_filled(
                Rect::from_min_size(position, label.size()).expand(4.),
                3.,
                BG,
            );
            painter.galley(position, label, CONTOUR);
        }
        if self.show_paths
            && self.plan_revision == self.revision
            && self.drag.is_none()
            && self.rotate_drag.is_none()
            && self.scale_drag.is_none()
            && let Some(plan) = &self.plan
        {
            let mut previous = None;
            for mark in &plan.spot_marks {
                let point = screen(mark.point);
                if self.show_travel
                    && let Some(p) = previous
                {
                    painter.line_segment(
                        [screen(p), point],
                        Stroke::new(0.7_f32, C::from_rgb(92, 129, 160)),
                    );
                }
                painter.circle_stroke(point, 5., Stroke::new(1.5_f32, TOOLPATH));
                painter.circle_filled(point, 1.5, TOOLPATH);
                previous = Some(mark.point);
            }
            for c in &plan.cuts {
                let mut samples = c.path.samples(0.03);
                if !samples.is_empty() {
                    samples.push(samples[0]);
                }
                painter.add(egui::Shape::line(
                    samples.iter().map(|p| screen(*p)).collect(),
                    Stroke::new(1.5_f32, TOOLPATH),
                ));
                let start = c.path.vertices[0].p;
                painter.line_segment(
                    [screen(c.pierce), screen(start)],
                    Stroke::new(1.5_f32, C::from_rgb(121, 181, 255)),
                );
                painter.line_segment(
                    [screen(start), screen(c.exit)],
                    Stroke::new(1.2_f32, C::from_rgb(196, 144, 233)),
                );
                painter.circle_filled(screen(c.pierce), 2.5, C::from_rgb(121, 181, 255));
                if self.show_travel
                    && let Some(p) = previous
                {
                    painter.line_segment(
                        [screen(p), screen(c.pierce)],
                        Stroke::new(0.7_f32, C::from_rgb(92, 129, 160)),
                    );
                }
                previous = Some(c.exit);
            }
        }
        let mut over_scale = None;
        if !self.busy() && !self.pick_start && !self.mark_keepout {
            for handle in self.scale_handles(rect) {
                let hovered = pointer.is_some_and(|p| p.distance(handle.position) <= 9.);
                painter.rect(
                    Rect::from_center_size(handle.position, Vec2::splat(9.)),
                    1.,
                    if hovered { GOLD } else { BG },
                    Stroke::new(1.2_f32, GOLD),
                    egui::StrokeKind::Inside,
                );
                if hovered {
                    over_scale = Some(handle.cursor);
                    response.clone().on_hover_text(match handle.axis {
                        ScaleAxis::X => "Drag to scale X · Esc cancels",
                        ScaleAxis::Y => "Drag to scale Y · Esc cancels",
                        ScaleAxis::Both => "Drag to scale proportionally · Shift scales X/Y independently · Esc cancels",
                    });
                }
            }
        }
        let mut over_rotation = false;
        if !self.busy()
            && !self.pick_start
            && !self.mark_keepout
            && let Some(handle) = self.rotation_handle(rect)
        {
            over_rotation = pointer.is_some_and(|p| p.distance(handle.knob) <= 14.);
            painter.line_segment([handle.anchor, handle.knob], Stroke::new(1.5_f32, GOLD));
            painter.circle(
                handle.knob,
                11.,
                if over_rotation { GOLD } else { BG },
                Stroke::new(1.5_f32, GOLD),
            );
            icons::paint(
                &painter,
                Icon::Rotate,
                handle.knob - Vec2::splat(7.),
                14.,
                if over_rotation { BG } else { GOLD },
            );
            if over_rotation {
                response.clone().on_hover_text(
                    "Drag to rotate linked parts · Shift snaps to 15° · Esc cancels",
                );
            }
            if let Some(drag) = &self.rotate_drag {
                painter.text(
                    handle.knob + Vec2::new(16., 0.),
                    Align2::LEFT_CENTER,
                    format!("{:.1}°", self.project.definition(drag.definition).rotation),
                    FontId::proportional(16.),
                    GOLD,
                );
            }
        }
        if let (Some(a), Some(b)) = (self.keepout_start, world) {
            let r = Rect::from_two_pos(screen(a), screen(b));
            painter.rect_stroke(r, 0., Stroke::new(2.0_f32, RED), egui::StrokeKind::Inside);
        }
        // Overlay controls stay in the canvas and don't create a separate preview screen.
        let mut overlay = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(Rect::from_min_size(
                    rect.left_top() + Vec2::new(12., 12.),
                    Vec2::new(rect.width() - 24., 25.),
                ))
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
        );
        egui::Frame::new()
            .fill(C::from_rgba_unmultiplied(19, 25, 31, 230))
            .inner_margin(6.)
            .corner_radius(4.)
            .show(&mut overlay, |ui| {
                ui.checkbox(&mut self.show_paths, "Toolpaths");
                ui.checkbox(&mut self.show_travel, "Travel");
                ui.checkbox(&mut self.show_labels, "Labels");
                if ui.small_button("Fit").clicked() {
                    self.fit = Some(ViewFit::All);
                }
            });
        let help = if self.mark_keepout {
            "Drag a rectangle to mark unavailable sheet"
        } else if self.pick_start {
            "Click near the selected contour to choose its start point"
        } else if self.project.instances.is_empty() {
            "File > Open to import STL, 3MF, DXF or SVG"
        } else {
            "Drag parts to move · drag background to pan · wheel to zoom · F to fit"
        };
        painter.text(
            rect.left_bottom() + Vec2::new(12., -12.),
            Align2::LEFT_BOTTOM,
            help,
            FontId::proportional(15.),
            MUTED,
        );
        if self.mark_keepout || self.pick_start {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
        } else if let Some(drag) = &self.scale_drag {
            ui.ctx().set_cursor_icon(drag.cursor);
        } else if self.drag.is_some() || self.rotate_drag.is_some() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        } else if let Some(cursor) = over_scale {
            ui.ctx().set_cursor_icon(cursor);
        } else if over_rotation {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
        } else if hovered_contour.is_some() || hovered_part.is_some() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
    }
    fn export_gcode(&mut self, allow_drc_errors: bool) {
        let result = self
            .settings
            .as_ref()
            .map_err(|e| format!("{e}\nOpen Tools → Settings to save new settings."))
            .and_then(|settings| {
                cam::gcode_with_settings(
                    &self.project,
                    self.plan.as_ref().unwrap(),
                    allow_drc_errors,
                    settings,
                )
                .map_err(|e| e.to_string())
            });
        match result {
            Ok(text) => self.browser(DialogKind::Export(text)),
            Err(error) => self.error = Some(error),
        }
    }

    fn settings_dialog(&mut self, ctx: &egui::Context) {
        let Some(draft) = &mut self.settings_draft else {
            return;
        };
        let mut save = false;
        let mut cancel = false;
        egui::Modal::new(egui::Id::new("user_settings")).show(ctx, |ui| {
            ui.set_width(460.);
            ui.heading("Settings");
            ui.label("These G-code settings apply to all projects.");
            if let Err(error) = &self.settings {
                ui.colored_label(RED, error);
            }
            ui.add_space(8.);
            egui::ScrollArea::vertical()
                .max_height(ctx.content_rect().height() / 2.)
                .show(ui, |ui| {
                    ui.checkbox(&mut draft.values.contour_probing, "Export contour probing requests");
                    ui.add_enabled_ui(draft.values.contour_probing, |ui| {
                        field(
                            ui,
                            "Probe spacing",
                            &mut draft.values.contour_probe_spacing,
                            " mm",
                            1.,
                            0.001..=f64::MAX,
                        );
                    });
                    ui.small("Maximum distance between plasma-wifi probe samples along each cut.");
                    ui.add_space(8.);
                    ui.strong("Torch-on G-code");
                    ui.add(
                        egui::TextEdit::multiline(&mut draft.values.torch_on)
                            .font(egui::TextStyle::Monospace)
                            .desired_width(f32::INFINITY)
                            .desired_rows(3)
                            .hint_text("M3 S{torch_power}"),
                    );
                    ui.small("{torch_power} inserts the project's torch power.");
                    ui.add_space(8.);
                    ui.strong("Torch-off G-code");
                    ui.add(
                        egui::TextEdit::multiline(&mut draft.values.torch_off)
                            .font(egui::TextStyle::Monospace)
                            .desired_width(f32::INFINITY)
                            .desired_rows(3)
                            .hint_text("M5"),
                    );
                    ui.small("Runs at the start of the job, after each cut or spot mark, and before the program ends.");
                    ui.add_space(8.);
                    ui.strong("Between-contour G-code");
                    ui.add(
                        egui::TextEdit::multiline(&mut draft.values.between_contours)
                            .font(egui::TextStyle::Monospace)
                            .desired_width(f32::INFINITY)
                            .desired_rows(3)
                            .hint_text("G4 P1"),
                    );
                    ui.small("Runs after torch-off and before the next contour's rapid move. Leave blank to skip.");
                });
            if let Some(error) = &draft.save_error {
                ui.colored_label(RED, error);
            }
            ui.add_space(8.);
            ui.horizontal(|ui| {
                save = ui.button("Save").clicked();
                cancel = ui.button("Cancel").clicked();
            });
        });
        if save {
            match draft.values.save(&UserSettings::default_path()) {
                Ok(()) => {
                    self.settings = Ok(self.settings_draft.take().unwrap().values);
                    self.message = "User settings saved".into();
                }
                Err(error) => draft.save_error = Some(format!("{error:#}")),
            }
        } else if cancel || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.settings_draft = None;
        }
    }

    fn dialogs(&mut self, ctx: &egui::Context) {
        self.settings_dialog(ctx);
        if let Some(revision) = self.export_override {
            let mut cancel = false;
            let mut export = false;
            egui::Modal::new(egui::Id::new("drc_export_override")).show(ctx, |ui| {
                ui.set_width(500.);
                ui.heading("Export with DRC issues?");
                if let Some(plan) = &self.plan {
                    ui.label(format!("{} issues · {} cuts · {} spot marks", plan.issues.len(), plan.cuts.len(), plan.spot_marks.len()));
                    egui::ScrollArea::vertical().max_height(230.).show(ui, |ui| {
                        for issue in &plan.issues {
                            if ui.selectable_label(false, RichText::new(issue_label(&self.project, issue)).color(RED)).clicked() {
                                self.selected = issue.instance;
                                self.contour = issue.contour.unwrap_or(0);
                                self.fit = Some(issue.instance.map_or(ViewFit::All, ViewFit::Part));
                                cancel = true;
                            }
                        }
                    });
                    ui.label("Export anyway writes the generated paths shown in the preview. Contours whose paths could not be generated are omitted.");
                    let parameters = self.project.require_cutting_parameters();
                    if let Err(e) = &parameters { ui.colored_label(GOLD, e.to_string()); }
                    let can_export = revision == self.revision && self.plan_revision == revision
                        && parameters.is_ok() && plan.has_operations();
                    ui.horizontal(|ui| {
                        export = ui.add_enabled(can_export, egui::Button::new("Export anyway…")).clicked();
                        cancel |= ui.button("Cancel").clicked();
                    });
                }
            });
            if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
                cancel = true;
            }
            if export {
                self.export_override = None;
                self.export_gcode(true);
            } else if cancel {
                self.export_override = None;
            }
        }
        if self.pending.is_some() {
            let mut action = ctx.input(|i| i.key_pressed(egui::Key::Escape)).then_some(2);
            egui::Modal::new(egui::Id::new("unsaved")).show(ctx, |ui| {
                ui.set_width(370.);
                ui.heading("Save changes to this project?");
                ui.label("The current project has unsaved changes.");
                ui.add_space(10.);
                ui.horizontal(|ui| {
                    if ui.button("Save").clicked() {
                        action = Some(0);
                    }
                    if ui.button("Discard").clicked() {
                        action = Some(1);
                    }
                    if ui.button("Cancel").clicked() {
                        action = Some(2);
                    }
                });
            });
            if let Some(action) = action {
                let pending = self.pending.take().unwrap();
                match action {
                    0 => self.save(Some(pending), false),
                    1 => self.perform(pending),
                    _ => {}
                }
            }
        }
        if self.nest_popup {
            let mut open = true;
            let mut start = false;
            let before = self.project.clone();
            let mut changed = false;
            egui::Window::new("Auto-nest")
                .id(egui::Id::new("nest_settings"))
                .open(&mut open)
                .collapsible(false)
                .resizable(false)
                .anchor(Align2::CENTER_TOP, Vec2::new(0., 75.))
                .show(ctx, |ui| {
                    ui.set_width(280.);
                    ui.label("Pack parts into a compact rectangular region.");
                    ui.add_space(8.);
                    changed |= field(
                        ui,
                        "Margin",
                        &mut self.project.margin,
                        " mm",
                        0.5,
                        0.0..=10000.0,
                    );
                    ui.small("Minimum gap between parts and from sheet edges.");
                    ui.add_space(10.);
                    if ui
                        .add_enabled(
                            !self.busy() && !self.project.instances.is_empty(),
                            egui::Button::new("Nest")
                                .min_size(Vec2::new(ui.available_width(), 32.)),
                        )
                        .clicked()
                    {
                        start = true;
                    }
                });
            if changed {
                self.commit(before);
            }
            self.nest_popup = open;
            if start {
                self.start_nest();
            }
        }
        if self.copies_popup {
            let mut open = true;
            let mut add = false;
            egui::Window::new("Add copies")
                .open(&mut open)
                .collapsible(false)
                .resizable(false)
                .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
                .show(ctx, |ui| {
                    ui.horizontal(|ui| {
                        ui.label("Additional copies");
                        ui.add(egui::DragValue::new(&mut self.copies).range(1..=1000));
                    });
                    ui.radio_value(
                        &mut self.linked,
                        true,
                        "Linked — share shape edits and reloads",
                    );
                    ui.radio_value(&mut self.linked, false, "Independent — edit separately");
                    if ui
                        .add_enabled(
                            self.selected.is_some() && !self.busy(),
                            egui::Button::new("Add copies"),
                        )
                        .clicked()
                    {
                        add = true;
                    }
                });
            self.copies_popup = open;
            if add {
                if let Some(id) = self.selected {
                    let before = self.project.clone();
                    for _ in 0..self.copies {
                        self.project.copy(id, self.linked);
                    }
                    self.commit(before);
                    self.fit = Some(ViewFit::All);
                }
                self.copies_popup = false;
            }
        }
        if let Some(scale) = self.transform_popup {
            let mut open = true;
            let mut changed = false;
            let before = self.project.clone();
            if let Some(id) = self.selected {
                if let Some(i) = self.project.instances.iter().find(|i| i.id == id) {
                    let did = i.definition;
                    egui::Window::new(if scale { "Scale part" } else { "Rotate part" })
                        .open(&mut open)
                        .collapsible(false)
                        .resizable(false)
                        .anchor(Align2::CENTER_TOP, Vec2::new(0., 75.))
                        .show(ctx, |ui| {
                            let d = self.project.definition_mut(did);
                            changed |= if scale {
                                scale_fields(ui, d)
                            } else {
                                field(
                                    ui,
                                    "Rotation",
                                    &mut d.rotation,
                                    "°",
                                    1.0,
                                    -36000.0..=36000.0,
                                )
                            };
                            ui.small("Applies to linked copies about their own pivots.");
                        });
                }
            } else {
                open = false;
            }
            if changed {
                self.commit(before);
            }
            if !open {
                self.transform_popup = None;
            }
        }
        self.file_dialog(ctx);
        if let Some(error) = self.error.clone() {
            let mut dismiss = false;
            egui::Window::new("Could not complete operation")
                .collapsible(false)
                .resizable(true)
                .default_width(450.)
                .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
                .show(ctx, |ui| {
                    ui.colored_label(RED, error);
                    ui.add_space(8.);
                    if ui.button("Close").clicked() {
                        dismiss = true;
                    }
                });
            if dismiss {
                self.error = None;
            }
        }
    }
    fn file_dialog(&mut self, _ctx: &egui::Context) {
        let Some(browser) = &self.browser else {
            return;
        };
        let result = match browser.rx.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => {
                Err(anyhow::anyhow!("The file picker closed unexpectedly"))
            }
        };
        let browser = self.browser.take().unwrap();
        let paths = match result {
            Ok(Some(paths)) if !paths.is_empty() => paths,
            Ok(_) => return,
            Err(e) => {
                self.error = Some(format!("{e:#}"));
                return;
            }
        };
        let path = paths[0].clone();
        self.last_folder = path.parent().unwrap_or(Path::new(".")).to_path_buf();
        match browser.kind {
            DialogKind::Open => {
                let is_project = |p: &Path| {
                    p.extension().is_some_and(|s| {
                        matches!(
                            s.to_string_lossy().to_ascii_lowercase().as_str(),
                            "plasmanest" | "pnest" | "json"
                        )
                    })
                };
                if paths.iter().any(|p| is_project(p)) {
                    if paths.len() != 1 {
                        self.error=Some("Open a project on its own, or select multiple geometry files to import.".into());
                    } else {
                        self.request(Pending::Open(path));
                    }
                } else {
                    self.import_queue.extend(paths);
                }
            }
            DialogKind::SaveProject(after) => match self.project.save(&path) {
                Ok(()) => {
                    self.dirty = false;
                    self.path = Some(path.clone());
                    self.message = format!("Saved {}", path.display());
                    if let Some(a) = after {
                        self.perform(a);
                    }
                }
                Err(e) => self.error = Some(format!("{e:#}")),
            },
            DialogKind::Export(data) => {
                match plasmanest::model::atomic_write(&path, data.as_bytes()) {
                    Ok(()) => self.message = format!("G-code written to {}", path.display()),
                    Err(e) => self.error = Some(format!("{e:#}")),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn rectangle(x: f64, y: f64, w: f64, h: f64) -> geometry::Contour {
        geometry::Contour::polygon([
            P::new(x, y),
            P::new(x + w, y),
            P::new(x + w, y + h),
            P::new(x, y + h),
        ])
    }
    fn part(app: &mut App, name: &str, contours: Vec<geometry::Contour>, position: P) -> u64 {
        let id = app.project.add_import(
            Path::new(name),
            import::Imported {
                contours,
                projection: None,
                unit_scale: 1.,
                notes: vec![],
            },
        );
        app.project
            .instances
            .iter_mut()
            .find(|i| i.id == id)
            .unwrap()
            .position = position;
        app.visuals_dirty = true;
        id
    }
    fn text_position(output: &egui::FullOutput, text: &str) -> Pos2 {
        output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(t) if t.galley.job.text == text => Some(t.pos + Vec2::splat(5.)),
                _ => None,
            })
            .unwrap_or_else(|| panic!("Missing text {text:?}"))
    }
    fn pointer(pressed: bool, pos: Pos2, button: egui::PointerButton) -> egui::Event {
        egui::Event::PointerButton {
            pos,
            button,
            pressed,
            modifiers: Default::default(),
        }
    }
    fn canvas_frame(
        ctx: &egui::Context,
        app: &mut App,
        events: Vec<egui::Event>,
    ) -> egui::FullOutput {
        ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(800., 600.))),
                events,
                ..Default::default()
            },
            |ui| {
                app.shortcuts(ui.ctx());
                app.canvas(ui);
            },
        )
    }
    #[test]
    fn canvas_previews_and_selects_outline_hits_with_a_part_already_selected() {
        let ctx = egui::Context::default();
        let mut app = App::new();
        let id = part(
            &mut app,
            "synthetic-hole-click.svg",
            vec![
                rectangle(0., 0., 60., 40.),
                rectangle(20., 10., 20., 20.),
            ],
            P::new(150., 150.),
        );
        app.fit = Some(ViewFit::Part(id));
        canvas_frame(&ctx, &mut app, vec![]);
        let rect = Rect::from_min_size(Pos2::ZERO, Vec2::new(800., 600.));
        let hole_edge = screen_point(rect, app.camera, app.zoom, P::new(140., 150.));
        let outer_edge = screen_point(rect, app.camera, app.zoom, P::new(120., 150.));
        let body_hit = hole_edge - Vec2::new(12., 0.);
        let hole_hit = hole_edge + Vec2::new(4., 0.);
        let body_highlighted = |output: &egui::FullOutput| {
            output.shapes.iter().any(|shape| matches!(
                &shape.shape,
                egui::Shape::Mesh(mesh) if mesh.vertices.iter().any(|v| v.color == PART_HOVER)
            ))
        };
        let hover = canvas_frame(&ctx, &mut app, vec![egui::Event::PointerMoved(body_hit)]);
        assert!(body_highlighted(&hover));
        assert_eq!(app.selected, None);

        app.selected = Some(id);
        let hover = canvas_frame(
            &ctx,
            &mut app,
            vec![egui::Event::PointerMoved(hole_edge - Vec2::new(4., 0.))],
        );
        assert_eq!(app.contour, 0);
        assert!(!body_highlighted(&hover));
        assert!(hover.shapes.iter().any(|shape| matches!(
            &shape.shape,
            egui::Shape::Path(path)
                if path.stroke.color == egui::epaint::ColorMode::Solid(CONTOUR_HOVER)
        )));
        for (pos, selected, contour) in [
            (hole_hit, Some(id), 1),
            (body_hit, Some(id), 1),
            (outer_edge, Some(id), 0),
            (hole_hit, Some(id), 1),
            (hole_edge + Vec2::new(8., 0.), None, 0),
        ] {
            canvas_frame(
                &ctx,
                &mut app,
                vec![
                    egui::Event::PointerMoved(pos),
                    pointer(true, pos, egui::PointerButton::Primary),
                ],
            );
            let output = canvas_frame(
                &ctx,
                &mut app,
                vec![pointer(false, pos, egui::PointerButton::Primary)],
            );
            assert_eq!(app.selected, selected);
            assert_eq!(app.contour, contour);
            if selected.is_some() {
                text_position(&output, &format!("Contour {}", contour + 1));
            } else {
                assert!(!body_highlighted(&output));
            }
        }
    }

    #[test]
    fn drc_issue_click_selects_its_contour_and_fits_only_the_affected_part() {
        let ctx = egui::Context::default();
        let mut app = App::new();
        part(
            &mut app,
            "synthetic-first.svg",
            vec![rectangle(0., 0., 10., 10.)],
            P::new(50., 50.),
        );
        let target = part(
            &mut app,
            "synthetic-drc.svg",
            vec![rectangle(0., 0., 40., 30.), rectangle(10., 10., 10., 10.)],
            P::new(2500., 1400.),
        );
        app.plan = Some(Plan {
            issues: vec![cam::Issue {
                instance: Some(target),
                contour: Some(1),
                message: "Synthetic DRC issue".into(),
            }],
            ..Default::default()
        });
        app.show_issues = true;
        let output = frame(&ctx, &mut app, vec![]);
        let old_zoom = app.zoom;
        let label = format!("Part #{target} · Contour 3 · Synthetic DRC issue");
        let pos = text_position(&output, &label);
        frame(
            &ctx,
            &mut app,
            vec![
                egui::Event::PointerMoved(pos),
                pointer(true, pos, egui::PointerButton::Primary),
            ],
        );
        let output = frame(
            &ctx,
            &mut app,
            vec![pointer(false, pos, egui::PointerButton::Primary)],
        );
        assert_eq!(app.selected, Some(target));
        assert_eq!(app.contour, 1);
        assert!(app.camera.distance(P::new(2500., 1400.)) < 1e-6);
        assert!(app.zoom > old_zoom * 5.);
        assert!(!app.dirty);
        text_position(&output, "Contour 3");
        let output = frame(&ctx, &mut app, vec![]);
        assert!(output.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Path(path) if path.stroke.width == 3. && path.stroke.color == egui::epaint::ColorMode::Solid(CONTOUR))));
    }
    #[test]
    fn rotation_handle_updates_linked_copies_and_commits_once_for_undo() {
        let ctx = egui::Context::default();
        let mut app = App::new();
        let id = part(
            &mut app,
            "synthetic-rotation.svg",
            vec![rectangle(0., 0., 100., 50.)],
            P::new(150., 150.),
        );
        app.project.copy(id, true);
        let independent = app.project.copy(id, false);
        let did = app.project.instances[0].definition;
        app.selected = Some(id);
        app.fit = Some(ViewFit::Part(id));
        canvas_frame(&ctx, &mut app, vec![]);
        let before = serde_json::to_value(&app.project).unwrap();
        let handle = app
            .rotation_handle(Rect::from_min_size(Pos2::ZERO, Vec2::new(800., 600.)))
            .unwrap();
        let radius = handle.knob.distance(handle.pivot);
        canvas_frame(
            &ctx,
            &mut app,
            vec![
                egui::Event::PointerMoved(handle.knob),
                pointer(true, handle.knob, egui::PointerButton::Primary),
            ],
        );
        let mut finish = handle.knob;
        for degrees in [45_f32, 90., 170., 190., 270., 350., 380.] {
            let angle = degrees.to_radians();
            finish = handle.pivot + Vec2::new(angle.sin(), -angle.cos()) * radius;
            canvas_frame(&ctx, &mut app, vec![egui::Event::PointerMoved(finish)]);
        }
        assert!(app.rotate_drag.is_some());
        assert!((app.project.definition(did).rotation + 380.).abs() < 0.001);
        assert_eq!(app.undo.len(), 0);
        canvas_frame(&ctx, &mut app, vec![]);
        assert!((app.project.definition(did).rotation + 380.).abs() < 0.001);
        canvas_frame(
            &ctx,
            &mut app,
            vec![pointer(false, finish, egui::PointerButton::Primary)],
        );
        assert_eq!(app.undo.len(), 1);
        assert!(app.drc_due);
        let independent = app
            .project
            .instances
            .iter()
            .find(|i| i.id == independent)
            .unwrap();
        assert_eq!(app.project.definition(independent.definition).rotation, 0.);
        assert_eq!(app.project.instances[0].position, P::new(150., 150.));
        app.undo_action(false);
        assert_eq!(serde_json::to_value(&app.project).unwrap(), before);
    }
    #[test]
    fn right_click_on_part_opens_actions_and_targets_that_part() {
        let ctx = egui::Context::default();
        let mut app = App::new();
        let id = part(
            &mut app,
            "synthetic-menu.svg",
            vec![rectangle(0., 0., 80., 40.)],
            P::new(150., 150.),
        );
        app.fit = Some(ViewFit::Part(id));
        canvas_frame(&ctx, &mut app, vec![]);
        let pos = Pos2::new(400., 300.);
        canvas_frame(
            &ctx,
            &mut app,
            vec![
                egui::Event::PointerMoved(pos),
                pointer(true, pos, egui::PointerButton::Secondary),
            ],
        );
        canvas_frame(
            &ctx,
            &mut app,
            vec![pointer(false, pos, egui::PointerButton::Secondary)],
        );
        let output = canvas_frame(&ctx, &mut app, vec![]);
        assert_eq!(app.selected, Some(id));
        for label in [
            "Scale…",
            "Rotate…",
            "Copy linked",
            "Copy independent",
            "Delete",
        ] {
            text_position(&output, label);
        }
        let mirror = text_position(&output, "Mirror horizontally");
        canvas_frame(
            &ctx,
            &mut app,
            vec![
                egui::Event::PointerMoved(mirror),
                pointer(true, mirror, egui::PointerButton::Primary),
            ],
        );
        canvas_frame(
            &ctx,
            &mut app,
            vec![pointer(false, mirror, egui::PointerButton::Primary)],
        );
        assert!(
            app.project
                .definition(app.project.instances[0].definition)
                .mirror
        );
        assert_eq!(app.undo.len(), 1);
    }

    #[test]
    fn scale_side_handle_changes_one_local_axis_and_linked_copies_with_one_undo() {
        let ctx = egui::Context::default();
        let mut app = App::new();
        let id = part(
            &mut app,
            "synthetic-axis-scaling.svg",
            vec![rectangle(0., 0., 80., 40.)],
            P::new(150., 150.),
        );
        let did = app.project.instances[0].definition;
        app.project
            .definition_mut(did)
            .set_scales(P::new(1.25, 0.8));
        app.project.definition_mut(did).rotation = 37.;
        app.project.instances[0].angle = 23.;
        app.project.copy(id, true);
        let independent = app.project.copy(id, false);
        app.selected = Some(id);
        app.fit = Some(ViewFit::Part(id));
        canvas_frame(&ctx, &mut app, vec![]);
        let before = serde_json::to_value(&app.project).unwrap();
        let rect = Rect::from_min_size(Pos2::ZERO, Vec2::new(800., 600.));
        let handle = app
            .scale_handles(rect)
            .into_iter()
            .find(|h| matches!(h.axis, ScaleAxis::X))
            .unwrap();
        let pivot = app.rotation_handle(rect).unwrap().pivot;
        let finish = pivot + (handle.position - pivot) * 1.5;
        canvas_frame(
            &ctx,
            &mut app,
            vec![
                egui::Event::PointerMoved(handle.position),
                pointer(true, handle.position, egui::PointerButton::Primary),
            ],
        );
        canvas_frame(&ctx, &mut app, vec![egui::Event::PointerMoved(finish)]);
        assert!(app.scale_drag.is_some());
        assert!(
            app.project
                .definition(did)
                .scales()
                .distance(P::new(1.875, 0.8))
                < 1e-5
        );
        assert!(app.undo.is_empty());
        canvas_frame(&ctx, &mut app, vec![]);
        assert!(
            app.project
                .definition(did)
                .scales()
                .distance(P::new(1.875, 0.8))
                < 1e-5
        );
        canvas_frame(
            &ctx,
            &mut app,
            vec![pointer(false, finish, egui::PointerButton::Primary)],
        );
        assert_eq!(app.undo.len(), 1);
        assert!(app.drc_due);
        assert_eq!(app.project.instances[0].position, P::new(150., 150.));
        let independent = app
            .project
            .instances
            .iter()
            .find(|i| i.id == independent)
            .unwrap();
        assert_eq!(
            app.project.definition(independent.definition).scales(),
            P::new(1.25, 0.8)
        );
        app.undo_action(false);
        assert_eq!(serde_json::to_value(&app.project).unwrap(), before);
    }

    #[test]
    fn corner_scaling_is_proportional_and_escape_restores_both_factors() {
        let ctx = egui::Context::default();
        let mut app = App::new();
        let id = part(
            &mut app,
            "synthetic-corner-scaling.svg",
            vec![rectangle(0., 0., 80., 40.)],
            P::new(150., 150.),
        );
        let did = app.project.instances[0].definition;
        app.selected = Some(id);
        app.fit = Some(ViewFit::Part(id));
        canvas_frame(&ctx, &mut app, vec![]);
        let rect = Rect::from_min_size(Pos2::ZERO, Vec2::new(800., 600.));
        let handle = app
            .scale_handles(rect)
            .into_iter()
            .find(|h| matches!(h.axis, ScaleAxis::Both))
            .unwrap();
        let pivot = app.rotation_handle(rect).unwrap().pivot;
        let finish = pivot + (handle.position - pivot) * 0.75;
        canvas_frame(
            &ctx,
            &mut app,
            vec![
                egui::Event::PointerMoved(handle.position),
                pointer(true, handle.position, egui::PointerButton::Primary),
            ],
        );
        canvas_frame(&ctx, &mut app, vec![egui::Event::PointerMoved(finish)]);
        assert!(
            app.project
                .definition(did)
                .scales()
                .distance(P::new(0.75, 0.75))
                < 1e-5
        );
        canvas_frame(
            &ctx,
            &mut app,
            vec![egui::Event::Key {
                key: egui::Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Default::default(),
            }],
        );
        assert_eq!(app.project.definition(did).scales(), P::new(1., 1.));
        assert!(app.scale_drag.is_none());
        assert!(app.undo.is_empty());
    }

    #[test]
    fn scale_controls_reset_either_axis_or_both_to_the_imported_size() {
        let ctx = egui::Context::default();
        let mut app = App::new();
        let id = part(
            &mut app,
            "synthetic-reset-scales.svg",
            vec![rectangle(0., 0., 80., 40.)],
            P::new(150., 150.),
        );
        let did = app.project.instances[0].definition;
        app.project.definition_mut(did).set_scales(P::new(2., 3.));
        app.selected = Some(id);
        frame(&ctx, &mut app, vec![]);
        let output = frame(&ctx, &mut app, vec![]);
        let resets: Vec<_> = output
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Text(t) if t.galley.job.text == "1.0×" => {
                    Some(t.pos + Vec2::splat(5.))
                }
                _ => None,
            })
            .collect();
        assert_eq!(resets.len(), 2);
        for (pos, expected) in [(resets[0], P::new(1., 3.)), (resets[1], P::new(1., 1.))] {
            frame(
                &ctx,
                &mut app,
                vec![
                    egui::Event::PointerMoved(pos),
                    pointer(true, pos, egui::PointerButton::Primary),
                ],
            );
            frame(
                &ctx,
                &mut app,
                vec![pointer(false, pos, egui::PointerButton::Primary)],
            );
            assert_eq!(app.project.definition(did).scales(), expected);
        }
        app.project.definition_mut(did).set_scales(P::new(2., 3.));
        app.visuals_dirty = true;
        let output = frame(&ctx, &mut app, vec![]);
        let pos = text_position(&output, "Reset both to 1.0×");
        frame(
            &ctx,
            &mut app,
            vec![
                egui::Event::PointerMoved(pos),
                pointer(true, pos, egui::PointerButton::Primary),
            ],
        );
        frame(
            &ctx,
            &mut app,
            vec![pointer(false, pos, egui::PointerButton::Primary)],
        );
        assert_eq!(app.project.definition(did).scales(), P::new(1., 1.));
    }

    #[test]
    fn manual_start_pick_inverts_independent_scales_and_ignores_hidden_handles() {
        let ctx = egui::Context::default();
        let mut app = App::new();
        let id = part(
            &mut app,
            "synthetic-start-pick.svg",
            vec![rectangle(0., 0., 80., 40.)],
            P::new(150., 150.),
        );
        let did = app.project.instances[0].definition;
        let definition = app.project.definition_mut(did);
        definition.set_scales(P::new(1.5, 0.75));
        definition.mirror = true;
        definition.rotation = 37.;
        app.project.instances[0].angle = 23.;
        app.selected = Some(id);
        app.fit = Some(ViewFit::Part(id));
        canvas_frame(&ctx, &mut app, vec![]);
        app.pick_start = true;
        let rect = Rect::from_min_size(Pos2::ZERO, Vec2::new(800., 600.));
        let world = P::new(150., 150.) + P::new(60., 0.).rotate(60_f64.to_radians());
        let pos = screen_point(rect, app.camera, app.zoom, world);
        canvas_frame(
            &ctx,
            &mut app,
            vec![
                egui::Event::PointerMoved(pos),
                pointer(true, pos, egui::PointerButton::Primary),
            ],
        );
        canvas_frame(
            &ctx,
            &mut app,
            vec![pointer(false, pos, egui::PointerButton::Primary)],
        );
        assert!(!app.pick_start);
        let start = app.project.definition(did).overrides[&0].start.unwrap();
        assert!(start.distance(P::new(0., 20.)) < 1e-4);
        assert_eq!(app.project.definition(did).scales(), P::new(1.5, 0.75));
    }

    #[test]
    fn shift_corner_drag_can_scale_x_and_y_independently() {
        let ctx = egui::Context::default();
        let mut app = App::new();
        let id = part(
            &mut app,
            "synthetic-free-corner-scaling.svg",
            vec![rectangle(0., 0., 80., 40.)],
            P::new(150., 150.),
        );
        let did = app.project.instances[0].definition;
        app.selected = Some(id);
        app.fit = Some(ViewFit::Part(id));
        canvas_frame(&ctx, &mut app, vec![]);
        let rect = Rect::from_min_size(Pos2::ZERO, Vec2::new(800., 600.));
        let handle = app
            .scale_handles(rect)
            .into_iter()
            .find(|h| matches!(h.axis, ScaleAxis::Both))
            .unwrap();
        let pivot = app.rotation_handle(rect).unwrap().pivot;
        let delta = handle.position - pivot;
        let finish = pivot + Vec2::new(delta.x * 0.5, delta.y * 0.8);
        canvas_frame(
            &ctx,
            &mut app,
            vec![
                egui::Event::PointerMoved(handle.position),
                pointer(true, handle.position, egui::PointerButton::Primary),
            ],
        );
        let _ = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(rect),
                modifiers: egui::Modifiers::SHIFT,
                events: vec![egui::Event::PointerMoved(finish)],
                ..Default::default()
            },
            |ui| app.canvas(ui),
        );
        assert!(
            app.project
                .definition(did)
                .scales()
                .distance(P::new(0.5, 0.8))
                < 1e-5
        );
        canvas_frame(
            &ctx,
            &mut app,
            vec![pointer(false, finish, egui::PointerButton::Primary)],
        );
        assert_eq!(app.undo.len(), 1);
    }

    #[test]
    fn drc_focus_includes_open_contours_and_does_not_depend_on_material_fill() {
        let ctx = egui::Context::default();
        let mut app = App::new();
        let mut open = rectangle(0., 0., 40., 30.);
        open.closed = false;
        let id = part(
            &mut app,
            "synthetic-open-outline.svg",
            vec![open],
            P::new(2500., 1400.),
        );
        app.fit = Some(ViewFit::Part(id));
        canvas_frame(&ctx, &mut app, vec![]);
        assert!(app.camera.distance(P::new(2520., 1415.)) < 1e-6);
        assert!(app.zoom > 5.);
    }

    #[test]
    fn escape_cancels_a_rotation_without_an_undo_step() {
        let ctx = egui::Context::default();
        let mut app = App::new();
        let id = part(
            &mut app,
            "synthetic-cancel-rotation.svg",
            vec![rectangle(0., 0., 80., 40.)],
            P::new(150., 150.),
        );
        app.selected = Some(id);
        app.fit = Some(ViewFit::Part(id));
        canvas_frame(&ctx, &mut app, vec![]);
        let handle = app
            .rotation_handle(Rect::from_min_size(Pos2::ZERO, Vec2::new(800., 600.)))
            .unwrap();
        let before = serde_json::to_value(&app.project).unwrap();
        canvas_frame(
            &ctx,
            &mut app,
            vec![
                egui::Event::PointerMoved(handle.knob),
                pointer(true, handle.knob, egui::PointerButton::Primary),
            ],
        );
        let finish = handle.pivot + Vec2::new(handle.pivot.distance(handle.knob), 0.);
        canvas_frame(&ctx, &mut app, vec![egui::Event::PointerMoved(finish)]);
        assert!(app.rotate_drag.is_some());
        canvas_frame(
            &ctx,
            &mut app,
            vec![egui::Event::Key {
                key: egui::Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Default::default(),
            }],
        );
        assert!(app.rotate_drag.is_none());
        assert_eq!(serde_json::to_value(&app.project).unwrap(), before);
        assert!(app.undo.is_empty());
        assert!(!app.dirty);
    }

    #[test]
    fn failed_postprocess_offers_a_one_time_override_for_the_checked_revision() {
        let ctx = egui::Context::default();
        let mut app = App::new();
        let (tx, rx) = mpsc::channel();
        tx.send((
            app.revision,
            Plan {
                issues: vec![cam::Issue {
                    instance: None,
                    contour: None,
                    message: "Synthetic check failure".into(),
                }],
                ..Default::default()
            },
            Duration::ZERO,
        ))
        .unwrap();
        app.drc = Some(rx);
        app.export_due = true;
        frame(&ctx, &mut app, vec![]);
        let output = frame(&ctx, &mut app, vec![]);
        assert_eq!(app.export_override, Some(app.revision));
        assert!(!app.export_due);
        text_position(&output, "Export with DRC issues?");
        text_position(&output, "Export anyway…");
        app.changed();
        assert!(app.export_override.is_none());
    }

    #[test]
    fn panels_paint_the_entire_window_with_long_filenames_and_after_resize() {
        use egui_software_backend::{BufferMutRef, ColorFieldOrder, EguiSoftwareRender};

        let ctx = egui::Context::default();
        ctx.global_style_mut(|style| {
            style
                .text_styles
                .insert(egui::TextStyle::Body, FontId::proportional(18.));
            style
                .text_styles
                .insert(egui::TextStyle::Button, FontId::proportional(17.));
        });
        let mut app = App::new();
        let mut renderer = EguiSoftwareRender::new(ColorFieldOrder::Rgba);
        for name in [
            "",
            "synthetic-bracket.svg",
            "synthetic-part-with-a-very-long-filename-for-layout-testing.svg",
        ] {
            if !name.is_empty() {
                app.selected = Some(app.project.add_import(
                    Path::new(name),
                    import::Imported {
                        contours: vec![geometry::Contour::polygon([
                            P::new(0., 0.),
                            P::new(30., 0.),
                            P::new(30., 20.),
                            P::new(0., 20.),
                        ])],
                        projection: None,
                        unit_scale: 1.,
                        notes: vec![],
                    },
                ));
                app.visuals_dirty = true;
            }
            for (width, height) in [(1180, 930), (960, 720), (1320, 960)] {
                // Exercise both the first layout and its settled panel sizes.
                for _ in 0..2 {
                    let output = ctx.run_ui(
                        egui::RawInput {
                            screen_rect: Some(Rect::from_min_size(
                                Pos2::ZERO,
                                Vec2::new(width as f32, height as f32),
                            )),
                            ..Default::default()
                        },
                        |ui| {
                            app.ui(ui, false);
                        },
                    );
                    let primitives = ctx.tessellate(output.shapes, output.pixels_per_point);
                    renderer.render_to_canvas(
                        width,
                        height,
                        &primitives,
                        &output.textures_delta,
                        output.pixels_per_point,
                    );
                    // An opaque desktop UI must be independent of old framebuffer contents.
                    let mut a = vec![[255, 0, 255, 255]; width * height];
                    let mut b = vec![[0, 255, 0, 255]; width * height];
                    renderer.blit_canvas_to_buffer(&mut BufferMutRef::new(&mut a, width, height));
                    renderer.blit_canvas_to_buffer(&mut BufferMutRef::new(&mut b, width, height));
                    let unpainted = a.iter().zip(&b).position(|(a, b)| a != b);
                    assert_eq!(
                        unpainted.map(|i| (i % width, i / width)),
                        None,
                        "Unpainted pixels with {name:?} at {width}×{height}"
                    );
                    let panel =
                        egui::containers::panel::PanelState::load(&ctx, egui::Id::new("files"))
                            .unwrap();
                    assert!(
                        panel.rect.width() <= 340.,
                        "Filename expanded sidebar to {}",
                        panel.rect.width()
                    );
                }
            }
        }
    }

    fn frame(ctx: &egui::Context, app: &mut App, events: Vec<egui::Event>) -> egui::FullOutput {
        ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1180., 930.))),
                events,
                ..Default::default()
            },
            |ui| {
                app.ui(ui, false);
            },
        )
    }
    fn quick_key(key: egui::Key) -> Vec<egui::Event> {
        let modifiers = egui::Modifiers {
            ctrl: true,
            command: true,
            ..Default::default()
        };
        [true, false]
            .into_iter()
            .map(|pressed| egui::Event::Key {
                key,
                physical_key: Some(key),
                pressed,
                repeat: false,
                modifiers,
            })
            .collect()
    }
    #[test]
    fn quick_shortcut_press_and_release_in_one_frame_is_handled() {
        let ctx = egui::Context::default();
        let mut app = App::new();
        frame(&ctx, &mut app, vec![]);
        let _ = ctx.run_ui(
            egui::RawInput {
                events: quick_key(egui::Key::O),
                ..Default::default()
            },
            |ui| app.shortcuts(ui.ctx()),
        );
        assert!(app.browser.is_some());
        app.browser = None;
        app.project.width = 123.;
        frame(&ctx, &mut app, quick_key(egui::Key::N));
        assert_eq!(app.project.width, Project::default().width);
    }
    #[test]
    fn escape_cancels_unsaved_replacement_without_losing_project() {
        let ctx = egui::Context::default();
        let mut app = App::new();
        app.project.width = 123.;
        app.dirty = true;
        app.request(Pending::New);
        assert!(app.pending.is_some());
        frame(&ctx, &mut app, vec![]);
        frame(
            &ctx,
            &mut app,
            vec![egui::Event::Key {
                key: egui::Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Default::default(),
            }],
        );
        assert!(app.pending.is_none());
        assert_eq!(app.project.width, 123.);
        assert!(app.dirty);
    }
    #[test]
    fn stale_background_drc_cannot_replace_current_results() {
        let mut app = App::new();
        app.revision = 5;
        app.plan_revision = 5;
        let (tx, rx) = mpsc::channel();
        tx.send((4, Plan::default(), Duration::ZERO)).unwrap();
        app.drc = Some(rx);
        app.poll(false);
        assert!(app.plan.is_none());
        assert_eq!(app.plan_revision, 5);
    }

    #[test]
    fn secondary_button_pan_accumulates_and_does_not_snap_back_when_still() {
        let ctx = egui::Context::default();
        let mut app = App::new();
        frame(&ctx, &mut app, vec![]);
        let origin = app.camera;
        let zoom = app.zoom as f64;
        let pointer = |pressed, pos| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Secondary,
            pressed,
            modifiers: Default::default(),
        };
        let start = Pos2::new(500., 300.);
        let finish = Pos2::new(550., 320.);
        frame(
            &ctx,
            &mut app,
            vec![egui::Event::PointerMoved(start), pointer(true, start)],
        );
        frame(
            &ctx,
            &mut app,
            vec![egui::Event::PointerMoved(Pos2::new(530., 310.))],
        );
        frame(&ctx, &mut app, vec![egui::Event::PointerMoved(finish)]);
        let moved = app.camera;
        assert!((moved.x - origin.x + 50. / zoom).abs() < 1e-5);
        assert!((moved.y - origin.y - 20. / zoom).abs() < 1e-5);
        frame(&ctx, &mut app, vec![]);
        assert_eq!(app.camera, moved);
        frame(&ctx, &mut app, vec![pointer(false, finish)]);
        assert_eq!(app.camera, moved);
        assert!(!app.dirty);
    }
}
