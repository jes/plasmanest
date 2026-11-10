use crate::icons::{self, Icon};
use egui::{Align2, Color32 as C, FontId, Pos2, Rect, RichText, Sense, Stroke, Vec2};
use geo::TriangulateEarcut;
use plasmanest::{
    cam::{self, Plan},
    geometry::{self, P},
    import,
    model::{KeepOut, Project},
    nesting,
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
    folder: PathBuf,
    path: String,
    overwrite: bool,
    error: String,
    focus_path: bool,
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
}
struct Visual {
    id: u64,
    shape: geo::MultiPolygon,
    triangles: Vec<[P; 3]>,
    lines: Vec<Vec<P>>,
    min: P,
    max: P,
}
struct Drag {
    id: u64,
    start: P,
    pointer: P,
    before: Project,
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
    fit: bool,
    visuals: Vec<Visual>,
    visuals_dirty: bool,
    drag: Option<Drag>,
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
}
impl App {
    pub fn new() -> Self {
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
            worker: None,
            nest: None,
            browser: None,
            pending: None,
            quit: false,
            message: "Open a part or a project to begin".into(),
            error: None,
            last_folder: std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")),
            show_issues: false,
            camera: P::new(500., 250.),
            zoom: 0.6,
            fit: true,
            visuals: vec![],
            visuals_dirty: true,
            drag: None,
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
        }
    }
    fn busy(&self) -> bool {
        self.worker.is_some() || self.nest.is_some()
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
        self.drc_due = !self.project.instances.is_empty();
        self.visuals_dirty = true;
        self.fit = true;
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
        self.browser = Some(Browser {
            kind,
            folder: self.last_folder.clone(),
            path: self.last_folder.join(name).to_string_lossy().into_owned(),
            overwrite: false,
            error: String::new(),
            focus_path: true,
        });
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
                    self.fit = true;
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
                    cancelled: true,
                });
            let _ = tx.send(result);
        });
        self.nest = Some(NestWork {
            rx,
            progress: prx,
            cancel,
            last: None,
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
                    self.fit = true;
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
        if let Some(w) = &mut self.nest {
            while let Ok(p) = w.progress.try_recv() {
                w.last = Some(p);
            }
            if let Ok(result) = w.rx.try_recv() {
                let before = self.project.clone();
                self.project.instances = result.instances;
                self.nest = None;
                self.commit(before);
                self.fit = true;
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
                        match cam::gcode(&self.project, self.plan.as_ref().unwrap()) {
                            Ok(text) => self.browser(DialogKind::Export(text)),
                            Err(e) => self.error = Some(e.to_string()),
                        }
                    } else {
                        self.show_issues = true;
                        self.message = "Resolve DRC issues before post-processing".into();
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
        if self.browser.is_some() || self.pending.is_some() || self.busy() {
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
            self.mark_keepout = false;
            self.pick_start = false;
            self.selected = None;
        }
        if !ctx.egui_wants_keyboard_input() {
            if ctx.input(|i| i.key_pressed(egui::Key::F)) {
                self.fit = true;
            }
            if ctx.input(|i| i.key_pressed(egui::Key::Delete))
                && let Some(id) = self.selected.take()
            {
                let before = self.project.clone();
                self.project.remove(id);
                self.commit(before);
            }
        }
    }
    fn undo_action(&mut self, redo: bool) {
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
                    self.fit = true;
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
                self.fit = true;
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
                    (format!("DRC clear · {} cuts", plan.cuts.len()), TEAL)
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
                    let label = format!(
                        "{}{}{}",
                        issue
                            .instance
                            .map(|i| format!("Part #{i} · "))
                            .unwrap_or_default(),
                        issue
                            .contour
                            .map(|i| format!("Contour {} · ", i + 1))
                            .unwrap_or_default(),
                        issue.message
                    );
                    if ui
                        .selectable_label(false, RichText::new(label).color(RED))
                        .clicked()
                    {
                        self.selected = issue.instance;
                        if let Some(c) = issue.contour {
                            self.contour = c;
                        }
                    }
                }
            } else {
                ui.label("Checks will run after edits. Click DRC for a full check.");
            }
        });
    }
    fn files(&mut self, ui: &mut egui::Ui) {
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
        let mut action = None;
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
                        let response=ui.selectable_label(self.selected==Some(instance.id),RichText::new(format!("{}  #{}",d.name,instance.id)).color(color));
                        if response.clicked(){self.selected=Some(instance.id);self.contour=0;}
                        response.context_menu(|ui| {
                            if ui.button("Reload from disk").clicked(){action=Some((0,d.id));ui.close();}
                            if ui.button("Add copies…").clicked(){self.selected=Some(instance.id);self.copies_popup=true;ui.close();}
                            if count>1&&ui.button("Unlink / make independent").clicked(){action=Some((1,instance.id));ui.close();}
                            if ui.button("Remove instance").clicked(){action=Some((2,instance.id));ui.close();}
                        });
                    });
                    if count>1 {ui.small(RichText::new(format!("       Linked · {count} instances")).color(TEAL));}
                    if self.plan_revision==self.revision&&self.plan.as_ref().is_some_and(|p|p.issues.iter().any(|e|e.instance==Some(instance.id))){ui.small(RichText::new("       DRC issue").color(RED));}
                });ui.add_space(3.);
            }
            if self.project.instances.is_empty(){ui.add_space(16.);ui.label(RichText::new("STL · 3MF · DXF · SVG\n\nEach file stays one part.\nDrag parts on the sheet,\nor use Nest to arrange them.").color(MUTED));}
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
        if let Some((kind, id)) = action
            && !self.busy()
        {
            match kind {
                0 => self.reload(id),
                1 => {
                    let before = self.project.clone();
                    self.project.unlink(id);
                    self.commit(before);
                }
                _ => {
                    let before = self.project.clone();
                    self.project.remove(id);
                    self.selected = None;
                    self.commit(before);
                }
            }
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
            changed |= field(ui, "Scale", &mut d.scale, "×", 0.01, 0.0001..=10000.0);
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
                .selected_text(format!("Contour {} of {n}", self.contour + 1))
                .show_ui(ui, |ui| {
                    for j in 0..n {
                        ui.selectable_value(&mut self.contour, j, format!("Contour {}", j + 1));
                    }
                });
            let before = self.project.clone();
            let mut changed = false;
            let cin = self.project.lead_in;
            let cout = self.project.lead_out;
            let d = self.project.definition_mut(did);
            let ci = self.contour;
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
            egui::ComboBox::from_id_salt("material")
                .selected_text(&self.project.material.name)
                .show_ui(ui, |ui| {
                    for (j, m) in self.project.library.iter().enumerate() {
                        if ui.selectable_label(false, &m.name).clicked() {
                            preset = Some(j);
                        }
                    }
                });
            if let Some(j) = preset {
                self.project.material = self.project.library[j].clone();
                changed = true;
            }
            changed |= ui
                .text_edit_singleline(&mut self.project.material.name)
                .changed();
            changed |= field(
                ui,
                "Kerf",
                &mut self.project.material.kerf,
                " mm",
                0.05,
                0.0..=100.0,
            );
            changed |= field(
                ui,
                "Feed",
                &mut self.project.material.feed,
                " mm/min",
                50.0,
                0.1..=100_000.0,
            );
            changed |= field(
                ui,
                "Pierce delay",
                &mut self.project.material.pierce_delay,
                " s",
                0.05,
                0.0..=300.0,
            );
            if ui.button("Store / update preset").clicked() {
                let m = self.project.material.clone();
                if let Some(i) = self.project.library.iter().position(|p| p.name == m.name) {
                    self.project.library[i] = m;
                } else {
                    self.project.library.push(m);
                }
                changed = true;
            }
            ui.add_space(10.);
            ui.strong("Default leads");
            changed |= field(
                ui,
                "Lead in",
                &mut self.project.lead_in,
                " mm",
                0.1,
                0.0..=1000.0,
            );
            changed |= field(
                ui,
                "Lead out",
                &mut self.project.lead_out,
                " mm",
                0.1,
                0.0..=1000.0,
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
                self.fit = true;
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
fn absolute(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| {
        if path.is_absolute() {
            path.to_path_buf()
        } else {
            std::env::current_dir().unwrap_or_default().join(path)
        }
    })
}

impl App {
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
                let shape = geometry::material(&contours);
                let (min, max) = geometry::bounds(&shape);
                let triangles = shape
                    .0
                    .iter()
                    .flat_map(|p| p.earcut_triangles())
                    .map(|t| [t.v1().into(), t.v2().into(), t.v3().into()])
                    .collect();
                let lines = contours
                    .iter()
                    .map(|c| {
                        let mut p = c.samples(0.03);
                        if c.closed && !p.is_empty() {
                            p.push(p[0]);
                        }
                        p
                    })
                    .collect();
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
    fn canvas(&mut self, ui: &mut egui::Ui) {
        self.refresh_visuals();
        let rect = ui.available_rect_before_wrap();
        let response = ui.allocate_rect(rect, Sense::click_and_drag());
        if self.fit {
            let mut min = P::default();
            let mut max = P::new(self.project.width, self.project.height);
            for v in &self.visuals {
                min.x = min.x.min(v.min.x);
                min.y = min.y.min(v.min.y);
                max.x = max.x.max(v.max.x);
                max.y = max.y.max(v.max.y);
            }
            self.camera = (min + max) * 0.5;
            self.zoom = ((rect.width() - 80.).max(20.) / (max.x - min.x).max(1.) as f32)
                .min((rect.height() - 90.).max(20.) / (max.y - min.y).max(1.) as f32)
                .clamp(0.0001, 1000.);
            self.fit = false;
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
        if response.drag_started_by(egui::PointerButton::Primary)
            && !self.busy()
            && let Some(p) = world
        {
            if self.mark_keepout {
                self.keepout_start = Some(p);
            } else if !self.pick_start {
                let hit = self
                    .visuals
                    .iter()
                    .rev()
                    .find(|v| geometry::point_inside(&v.shape, p))
                    .map(|v| v.id);
                if let Some(id) = hit {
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
            if let (Some(d), Some(p)) = (&self.drag, world) {
                if let Some(i) = self.project.instances.iter_mut().find(|i| i.id == d.id) {
                    i.position = d.start + (p - d.pointer);
                    self.visuals_dirty = true;
                }
            } else if let Some(start) = self.pan_start {
                let delta = response.drag_delta();
                self.camera = start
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
            && let Some(start) = self.pan_start
        {
            let delta = response.drag_delta();
            self.camera = start
                + P::new(
                    -delta.x as f64 / self.zoom as f64,
                    delta.y as f64 / self.zoom as f64,
                );
        }
        if response.drag_stopped() || (!ui.ctx().input(|i| i.focused) && self.drag.is_some()) {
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
                    let mut local = (p - i.position).rotate(-(d.rotation + i.angle).to_radians())
                        * (1. / d.scale);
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
                self.selected = self
                    .visuals
                    .iter()
                    .rev()
                    .find(|v| geometry::point_inside(&v.shape, p))
                    .map(|v| v.id);
                self.contour = 0;
            }
        }
        self.refresh_visuals();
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
            FontId::proportional(12.),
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
                FontId::proportional(11.),
                RED,
            );
        }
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
            let fill = if !instance.enabled {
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
            for line in &v.lines {
                painter.add(egui::Shape::line(
                    line.iter().map(|p| screen(*p)).collect(),
                    Stroke::new(if selected { 2.0_f32 } else { 1.2_f32 }, color),
                ));
            }
            if self.show_labels && (v.max.x - v.min.x) * zoom as f64 > 40. {
                let name = &self.project.definition(instance.definition).name;
                painter.text(
                    screen(P::new(v.min.x, v.max.y)) + Vec2::new(3., 3.),
                    Align2::LEFT_TOP,
                    format!("{}  #{}", name, instance.id),
                    FontId::proportional(11.),
                    color,
                );
            }
            if selected {
                let r = Rect::from_two_pos(screen(v.min), screen(v.max)).expand(4.);
                painter.rect_stroke(r, 0., Stroke::new(0.8_f32, GOLD), egui::StrokeKind::Outside);
            }
        }
        if self.show_paths
            && self.plan_revision == self.revision
            && self.drag.is_none()
            && let Some(plan) = &self.plan
        {
            let mut previous = None;
            for (index, c) in plan.cuts.iter().enumerate() {
                let mut samples = c.path.samples(0.03);
                if !samples.is_empty() {
                    samples.push(samples[0]);
                }
                painter.add(egui::Shape::line(
                    samples.iter().map(|p| screen(*p)).collect(),
                    Stroke::new(1.0_f32, GOLD),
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
                painter.text(
                    screen(c.pierce) + Vec2::new(4., -4.),
                    Align2::LEFT_BOTTOM,
                    (index + 1).to_string(),
                    FontId::proportional(10.),
                    GOLD,
                );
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
                    self.fit = true;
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
            FontId::proportional(12.),
            MUTED,
        );
        if self.mark_keepout || self.pick_start {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
        } else if self.drag.is_some() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        }
    }
    fn dialogs(&mut self, ctx: &egui::Context) {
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
                    self.fit = true;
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
                                field(ui, "Scale", &mut d.scale, "×", 0.01, 0.0001..=10000.0)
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
    fn file_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut b) = self.browser.take() else {
            return;
        };
        let open = !ctx.input(|i| i.key_pressed(egui::Key::Escape));
        let mut submit = false;
        let mut cancel = false;
        let save = !matches!(b.kind, DialogKind::Open);
        let title = match &b.kind {
            DialogKind::Open => "Open project or import geometry",
            DialogKind::SaveProject(_) => "Save project",
            DialogKind::Export(_) => "Save GRBL G-code",
        };
        egui::Modal::new(egui::Id::new("file_browser")).show(ctx, |ui| {
            ui.set_width(620.);
            ui.heading(title);
            ui.add_space(8.);
            ui.horizontal(|ui| {
                if ui.button("Up").clicked()
                    && let Some(p) = b.folder.parent()
                {
                    b.folder = p.to_path_buf();
                }
                if ui.button("Home").clicked()
                    && let Some(p) = std::env::var_os("HOME")
                {
                    b.folder = PathBuf::from(p);
                }
                ui.label(b.folder.to_string_lossy());
            });
            ui.separator();
            egui::ScrollArea::vertical()
                .max_height(280.)
                .min_scrolled_height(180.)
                .show(ui, |ui| match std::fs::read_dir(&b.folder) {
                    Ok(entries) => {
                        let mut entries: Vec<_> = entries
                            .filter_map(Result::ok)
                            .filter(|e| !e.file_name().to_string_lossy().starts_with('.'))
                            .collect();
                        entries.sort_by_key(|e| (!e.path().is_dir(), e.file_name()));
                        for e in entries {
                            let path = e.path();
                            let dir = path.is_dir();
                            let ext = path
                                .extension()
                                .unwrap_or_default()
                                .to_string_lossy()
                                .to_ascii_lowercase();
                            if !dir
                                && !save
                                && !matches!(
                                    ext.as_str(),
                                    "stl" | "3mf" | "dxf" | "svg" | "plasmanest" | "pnest" | "json"
                                )
                            {
                                continue;
                            }
                            let name = format!(
                                "{}{}",
                                if dir { "[+] " } else { "     " },
                                e.file_name().to_string_lossy()
                            );
                            let response =
                                ui.selectable_label(b.path == path.to_string_lossy(), name);
                            if response.clicked() {
                                b.path = path.to_string_lossy().into_owned();
                                b.overwrite = false;
                            }
                            if response.double_clicked() {
                                if dir {
                                    b.folder = path;
                                } else {
                                    b.path = path.to_string_lossy().into_owned();
                                    submit = true;
                                }
                            }
                        }
                    }
                    Err(e) => {
                        ui.colored_label(RED, e.to_string());
                    }
                });
            ui.separator();
            ui.label(if save { "Save as" } else { "File or folder" });
            let text = ui.add(egui::TextEdit::singleline(&mut b.path).desired_width(f32::INFINITY));
            if b.focus_path {
                text.request_focus();
                b.focus_path = false;
            }
            if text.changed() {
                b.overwrite = false;
            }
            if text.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                submit = true;
            }
            if !b.error.is_empty() {
                ui.colored_label(RED, &b.error);
            }
            if b.overwrite {
                ui.colored_label(GOLD, "This file exists. Click Replace to overwrite it.");
            }
            ui.horizontal(|ui| {
                if ui
                    .button(if b.overwrite {
                        "Replace"
                    } else if save {
                        "Save"
                    } else {
                        "Open"
                    })
                    .clicked()
                {
                    submit = true;
                }
                if ui.button("Cancel").clicked() {
                    cancel = true;
                }
            });
        });
        if !open || cancel {
            return;
        }
        if submit {
            let raw = PathBuf::from(&b.path);
            let mut path = if raw.is_absolute() {
                raw
            } else {
                b.folder.join(raw)
            };
            if path.is_dir() {
                b.folder = path.clone();
                b.path = path.to_string_lossy().into_owned();
                b.error.clear();
                self.browser = Some(b);
                return;
            }
            if save && path.extension().is_none() {
                path.set_extension(if matches!(b.kind, DialogKind::Export(_)) {
                    "nc"
                } else {
                    "plasmanest"
                });
            }
            if save && path.exists() && !b.overwrite {
                b.path = path.to_string_lossy().into_owned();
                b.overwrite = true;
                self.browser = Some(b);
                return;
            }
            self.last_folder = path.parent().unwrap_or(Path::new(".")).to_path_buf();
            match b.kind {
                DialogKind::Open => {
                    let ext = path
                        .extension()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .to_ascii_lowercase();
                    if matches!(ext.as_str(), "plasmanest" | "pnest" | "json") {
                        self.request(Pending::Open(path));
                    } else {
                        self.import_background(path);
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
                    Err(e) => {
                        b.kind = DialogKind::SaveProject(after);
                        b.error = format!("{e:#}");
                        self.browser = Some(b);
                    }
                },
                DialogKind::Export(ref data) => {
                    match plasmanest::model::atomic_write(&path, data.as_bytes()) {
                        Ok(()) => self.message = format!("G-code written to {}", path.display()),
                        Err(e) => {
                            b.error = format!("{e:#}");
                            self.browser = Some(b);
                        }
                    }
                }
            }
        } else {
            self.browser = Some(b);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn frame(ctx: &egui::Context, app: &mut App, events: Vec<egui::Event>) {
        let _ = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1180., 930.))),
                events,
                ..Default::default()
            },
            |ui| {
                app.ui(ui, false);
            },
        );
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
        frame(&ctx, &mut app, quick_key(egui::Key::O));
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
}
