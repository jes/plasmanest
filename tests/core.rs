use geo::{Area, BooleanOps};
use plasmanest::{
    cam,
    geometry::{self, Contour, P},
    import::{self, Imported},
    model::{Override, Project},
    nesting,
};
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
};

static NEXT: AtomicU64 = AtomicU64::new(1);
struct Temp(PathBuf);
impl Temp {
    fn new(ext: &str) -> Self {
        Self(std::env::temp_dir().join(format!(
            "plasmanest-{}-{}.{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed),
            ext
        )))
    }
    fn write(ext: &str, s: &str) -> Self {
        let t = Self::new(ext);
        std::fs::write(&t.0, s).unwrap();
        t
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}
fn rect(x: f64, y: f64, w: f64, h: f64) -> Contour {
    Contour::polygon([
        P::new(x, y),
        P::new(x + w, y),
        P::new(x + w, y + h),
        P::new(x, y + h),
    ])
}
fn add(p: &mut Project, name: &str, contours: Vec<Contour>, position: P) -> u64 {
    let id = p.add_import(
        std::path::Path::new(name),
        Imported {
            contours,
            projection: None,
            unit_scale: 1.,
            notes: vec![],
        },
    );
    p.instances
        .iter_mut()
        .find(|i| i.id == id)
        .unwrap()
        .position = position;
    id
}
fn project() -> Project {
    Project {
        width: 300.,
        height: 200.,
        margin: 3.,
        material: plasmanest::model::Material {
            name: "Synthetic cutting test".into(),
            kerf: Some(1.2),
            feed: Some(1500.),
            pierce_delay: Some(0.5),
        },
        lead_in: Some(2.),
        lead_out: Some(0.),
        ..Default::default()
    }
}

fn faceted_circle(center: P, radius: f64, count: usize) -> Contour {
    Contour::polygon((0..count).map(|i| {
        let angle = std::f64::consts::TAU * i as f64 / count as f64;
        center + P::new(angle.cos(), angle.sin()) * radius
    }))
}

#[test]
fn spot_mark_replaces_a_tiny_hole_and_runs_before_the_cut() {
    let mut p = project();
    p.machine.origin = P::new(7., 9.);
    p.spot_mark_dwell = 0.37;
    let id = add(
        &mut p,
        "synthetic-spot.svg",
        vec![
            rect(0., 0., 40., 30.),
            Contour::circle(P::new(25., 17.), 0.2),
        ],
        P::new(80., 60.),
    );
    let did = p.instances[0].definition;
    p.definition_mut(did).mirror = true;
    p.instances[0].angle = 90.;
    p.definition_mut(did).overrides.insert(
        1,
        Override {
            spot_mark: true,
            start: Some(P::new(5., 5.)),
            lead_in: Some(1000.),
            ..Default::default()
        },
    );
    let plan = cam::build(&p);
    assert!(plan.valid(), "{:?}", plan.issues);
    assert_eq!(plan.cuts.len(), 1);
    assert_eq!(plan.spot_marks.len(), 1);
    assert_eq!(plan.spot_marks[0].instance, id);
    assert_eq!(plan.spot_marks[0].contour, 1);
    assert!(plan.spot_marks[0].point.distance(P::new(78., 55.)) < 1e-9);
    assert!((p.shape(&p.instances[0]).unsigned_area() - 1200.).abs() < 1e-9);
    let code = cam::gcode(&p, &plan).unwrap();
    let mark = "(Spot mark: instance 2; contour 2)\nG0 X85 Y64 (Move to spot mark)\nM3 S1000 (Torch on)\nG4 P0.37 (Spot mark dwell, seconds)\nM5 (Torch off)\n";
    assert!(code.contains(mark), "{code}");
    assert!(code.find(mark).unwrap() < code.find("(Cut 1:").unwrap());
    assert_eq!(code.matches("(Pierce dwell, seconds)").count(), 1);

    let path = Temp::new("plasmanest");
    p.save(&path.0).unwrap();
    let restored = Project::load(&path.0).unwrap();
    assert_eq!(restored.spot_mark_dwell, 0.37);
    assert!(restored.definition(did).is_spot_mark(1));
    let mut value = serde_json::to_value(&restored).unwrap();
    value.as_object_mut().unwrap().remove("spot_mark_dwell");
    value["definitions"][0]["overrides"]["1"]
        .as_object_mut()
        .unwrap()
        .remove("spot_mark");
    let legacy: Project = serde_json::from_value(value).unwrap();
    assert_eq!(legacy.spot_mark_dwell, 0.25);
    assert!(!legacy.definition(did).is_spot_mark(1));
}

#[test]
fn mark_only_job_uses_the_perimeter_centroid_and_needs_no_cutting_parameters() {
    let mut p = Project::default();
    // Extra vertices along one side must not bias the centre.
    let outline = Contour::polygon([
        P::new(0., 0.),
        P::new(1., 0.),
        P::new(2., 0.),
        P::new(4., 0.),
        P::new(4., 3.),
    ]);
    add(
        &mut p,
        "synthetic-mark-only.svg",
        vec![outline],
        P::new(30., 40.),
    );
    let did = p.instances[0].definition;
    p.definition_mut(did)
        .overrides
        .entry(0)
        .or_default()
        .spot_mark = true;
    let plan = cam::build(&p);
    assert!(plan.valid(), "{:?}", plan.issues);
    assert!(plan.cuts.is_empty());
    assert_eq!(plan.length, 0.);
    assert_eq!(plan.spot_marks[0].point, P::new(30.5, 39.5));
    let settings = plasmanest::settings::UserSettings {
        torch_on: "M3 S{torch_power}\nM8".into(),
        torch_off: "M9\nM5".into(),
        ..Default::default()
    };
    let code = cam::gcode_with_settings(&p, &plan, false, &settings).unwrap();
    assert!(code.contains("G0 X30.5 Y39.5 (Move to spot mark)\nM3 S1000\nM8\nG4 P0.25 (Spot mark dwell, seconds)\nM9\nM5"));
    assert!(
        !code
            .lines()
            .any(|line| matches!(line.split_whitespace().next(), Some("G1" | "G2" | "G3")))
    );
    p.keepouts.push(plasmanest::model::KeepOut {
        name: "Synthetic clamp".into(),
        min: P::new(29., 39.),
        max: P::new(31., 41.),
    });
    let blocked = cam::build(&p);
    assert!(!blocked.valid());
    assert!(
        blocked
            .issues
            .iter()
            .any(|issue| issue.message.contains("Spot mark overlaps keep-out"))
    );
}

#[test]
fn cut_simplification_bounds_every_skipped_vertex_without_accumulating_error() {
    use geo::Validation;
    let original = faceted_circle(P::new(30., 30.), 20., 2000);
    let simplified = geometry::simplify_cut(&original, 0.1);
    assert!(simplified.vertices.len() < original.vertices.len() / 10);
    assert!(simplified.polygon_geo().is_valid());
    assert_eq!(simplified.vertices[0].p, original.vertices[0].p);
    assert_eq!(simplified.vertices[1].p, original.vertices[1].p);
    assert_eq!(
        simplified.vertices.last().unwrap().p,
        original.vertices.last().unwrap().p
    );
    let retained: Vec<_> = simplified
        .vertices
        .iter()
        .map(|v| original.vertices.iter().position(|p| p.p == v.p).unwrap())
        .collect();
    for edge in retained.windows(2) {
        for v in &original.vertices[edge[0]..=edge[1]] {
            assert!(
                geometry::segment_distance(
                    v.p,
                    original.vertices[edge[0]].p,
                    original.vertices[edge[1]].p
                ) <= 0.1
            );
        }
    }
    assert_eq!(
        geometry::simplify_cut(&original, 0.).vertices.len(),
        original.vertices.len()
    );
    // Adjacent short segments are almost collinear, but the complete circle
    // must retain enough vertices to satisfy the global deviation bound.
    assert!(simplified.vertices.len() > 20);
}

#[test]
fn cut_simplification_keeps_arcs_corners_and_rejects_a_collapsed_loop() {
    use geometry::Vertex;
    let mut vertices: Vec<_> = (0..=100)
        .map(|i| Vertex::new(P::new(i as f64, 0.), 0.))
        .collect();
    vertices[100].bulge = 1.;
    vertices.push(Vertex::new(P::new(100., 20.), 0.));
    vertices.extend(
        (0..100)
            .rev()
            .map(|i| Vertex::new(P::new(i as f64, 20.), 0.)),
    );
    let original = Contour {
        vertices,
        closed: true,
    };
    let simplified = geometry::simplify_cut(&original, 0.1);
    assert!(simplified.vertices.len() < 15);
    let arc = simplified
        .vertices
        .iter()
        .position(|v| v.bulge != 0.)
        .unwrap();
    assert_eq!(simplified.vertices[arc].p, P::new(100., 0.));
    assert_eq!(simplified.vertices[arc].bulge, 1.);
    assert_eq!(simplified.vertices[arc + 1].p, P::new(100., 20.));
    assert!(simplified.vertices.iter().any(|v| v.p == P::new(0., 20.)));
    let loop_ = Contour::polygon([
        P::new(5., 0.),
        P::new(10., 0.),
        P::new(10., 10.),
        P::new(0., 10.),
        P::new(0., 0.),
        P::new(2., 0.),
    ]);
    assert_eq!(
        geometry::simplify_cut(&loop_, 100.).vertices.len(),
        loop_.vertices.len()
    );
}

#[test]
fn gcode_simplification_shortens_compensated_paths_but_keeps_starts_and_leads() {
    let mut p = project();
    p.machine.origin = P::new(17.123456, 23.987654);
    let source_circle = faceted_circle(P::new(0., 0.), 20., 2000);
    let manual_start = (source_circle.vertices[0].p + source_circle.vertices[1].p) * 0.5;
    let id = add(
        &mut p,
        "synthetic-dense-circle.svg",
        vec![source_circle],
        P::new(70., 70.),
    );
    let did = p.instances[0].definition;
    p.definition_mut(did).overrides.insert(
        0,
        Override {
            start: Some(manual_start),
            ..Default::default()
        },
    );
    let source = serde_json::to_value(&p.definitions).unwrap();
    p.gcode_deviation = 0.;
    let original = cam::build(&p);
    assert!(original.valid(), "{:?}", original.issues);
    let long_code = cam::gcode(&p, &original).unwrap();
    p.gcode_deviation = 0.1;
    let simplified = cam::build(&p);
    assert!(simplified.valid(), "{:?}", simplified.issues);
    assert_eq!(simplified.cuts[0].instance, id);
    assert!(simplified.cuts[0].path.vertices.len() < original.cuts[0].path.vertices.len() / 10);
    assert_eq!(
        simplified.cuts[0].path.vertices[0].p,
        original.cuts[0].path.vertices[0].p
    );
    assert_eq!(simplified.cuts[0].pierce, original.cuts[0].pierce);
    assert_eq!(simplified.cuts[0].exit, original.cuts[0].exit);
    assert_eq!(simplified.cuts[0].depth, original.cuts[0].depth);
    assert_eq!(serde_json::to_value(&p.definitions).unwrap(), source);
    let short_code = cam::gcode(&p, &simplified).unwrap();
    assert!(short_code.len() < long_code.len() / 5);
    let emitted: Vec<_> = short_code
        .lines()
        .filter(|line| line.starts_with("G1 X"))
        .map(|line| {
            let coordinate = |prefix| {
                line.split_whitespace()
                    .find_map(|word| {
                        word.strip_prefix(prefix)
                            .and_then(|n| n.parse::<f64>().ok())
                    })
                    .unwrap()
            };
            P::new(coordinate('X'), coordinate('Y'))
        })
        .collect();
    for v in &original.cuts[0].path.vertices {
        let distance = simplified.cuts[0]
            .path
            .vertices
            .iter()
            .enumerate()
            .map(|(i, a)| {
                geometry::segment_distance(
                    v.p,
                    a.p,
                    simplified.cuts[0].path.vertices
                        [(i + 1) % simplified.cuts[0].path.vertices.len()]
                    .p,
                )
            })
            .fold(f64::INFINITY, f64::min);
        assert!(distance <= 0.1);
        let encoded_distance = emitted
            .windows(2)
            .map(|edge| geometry::segment_distance(v.p + p.machine.origin, edge[0], edge[1]))
            .fold(f64::INFINITY, f64::min);
        assert!(encoded_distance <= 0.1);
    }
}

#[test]
fn gcode_simplification_retains_dense_paths_when_a_shortcut_would_hit_another_part() {
    let mut points = vec![P::new(0., 0.), P::new(100., 0.)];
    points.extend((1..=200).map(|i| {
        let y = i as f64 * 0.25;
        P::new(100. - 0.08 * (-((y - 25.) / 2.).powi(2)).exp(), y)
    }));
    points.push(P::new(0., 50.));
    let mut p = project();
    p.margin = 0.;
    p.material.kerf = Some(0.);
    p.lead_in = Some(0.);
    let id = add(
        &mut p,
        "synthetic-indented-edge.svg",
        vec![Contour::polygon(points)],
        P::new(120., 80.),
    );
    let did = p.instances[0].definition;
    p.definition_mut(did).overrides.insert(
        0,
        Override {
            start: Some(P::new(50., 0.)),
            ..Default::default()
        },
    );
    add(
        &mut p,
        "synthetic-neighbour.svg",
        vec![rect(0., 0., 0.06, 0.4)],
        P::new(169.99, 80.),
    );
    p.gcode_deviation = 0.;
    let original = cam::build(&p);
    assert!(original.valid(), "{:?}", original.issues);
    let path = &original
        .cuts
        .iter()
        .find(|cut| cut.instance == id)
        .unwrap()
        .path;
    assert!(geometry::simplify_cut(path, 0.1).vertices.len() < path.vertices.len() / 10);
    p.gcode_deviation = 0.1;
    let simplified = cam::build(&p);
    assert!(simplified.valid(), "{:?}", simplified.issues);
    assert_eq!(
        simplified
            .cuts
            .iter()
            .find(|cut| cut.instance == id)
            .unwrap()
            .path
            .vertices
            .len(),
        path.vertices.len()
    );
}

#[test]
fn gcode_deviation_is_project_specific_and_old_projects_get_the_default() {
    let mut p = project();
    assert_eq!(p.gcode_deviation, 0.1);
    let mut old = serde_json::to_value(&p).unwrap();
    old.as_object_mut().unwrap().remove("gcode_deviation");
    assert_eq!(
        serde_json::from_value::<Project>(old)
            .unwrap()
            .gcode_deviation,
        0.1
    );
    p.gcode_deviation = 0.;
    let file = Temp::new("plasmanest");
    p.save(&file.0).unwrap();
    assert_eq!(Project::load(&file.0).unwrap().gcode_deviation, 0.);
    p.gcode_deviation = -0.1;
    assert!(p.validate().is_err());
}

#[test]
fn gcode_simplification_preserves_part_inside_part_cut_order() {
    let mut p = project();
    p.material.kerf = Some(0.5);
    p.lead_in = Some(0.);
    let host = add(
        &mut p,
        "synthetic-faceted-host.svg",
        vec![
            faceted_circle(P::default(), 40., 1000),
            faceted_circle(P::default(), 20., 1000),
        ],
        P::new(100., 100.),
    );
    let child = add(
        &mut p,
        "synthetic-faceted-child.svg",
        vec![faceted_circle(P::default(), 5., 1000)],
        P::new(100., 100.),
    );
    p.gcode_deviation = 0.;
    let original = cam::build(&p);
    assert!(original.valid(), "{:?}", original.issues);
    p.gcode_deviation = 0.1;
    let simplified = cam::build(&p);
    assert!(simplified.valid(), "{:?}", simplified.issues);
    assert_eq!(
        simplified
            .cuts
            .iter()
            .map(|c| (c.instance, c.contour, c.depth))
            .collect::<Vec<_>>(),
        original
            .cuts
            .iter()
            .map(|c| (c.instance, c.contour, c.depth))
            .collect::<Vec<_>>()
    );
    assert_eq!(simplified.cuts[0].instance, child);
    assert_eq!(simplified.cuts[1].instance, host);
    assert_eq!(
        simplified.cuts.iter().map(|c| c.depth).collect::<Vec<_>>(),
        vec![2, 1, 0]
    );
    for (a, b) in original.cuts.iter().zip(&simplified.cuts) {
        assert!(b.path.vertices.len() * 5 < a.path.vertices.len());
    }
}

#[test]
fn empty_cutting_parameters_are_saved_but_never_used_for_export() {
    let mut p = Project::default();
    assert!(p.material.name.is_empty());
    assert!(p.library.is_empty());
    assert_eq!(
        p.missing_cutting_parameters(),
        ["kerf", "feed rate", "pierce delay"]
    );
    add(
        &mut p,
        "synthetic-blank.svg",
        vec![rect(0., 0., 30., 20.)],
        P::new(60., 60.),
    );
    let file = Temp::new("plasmanest");
    p.save(&file.0).unwrap();
    let loaded = Project::load(&file.0).unwrap();
    assert_eq!((loaded.lead_in, loaded.lead_out), (Some(5.), Some(1.)));
    assert_eq!(
        loaded.missing_cutting_parameters(),
        p.missing_cutting_parameters()
    );
    let plan = cam::build(&loaded);
    assert!(!plan.valid());
    assert!(plan.issues.iter().any(|i| i.message.contains("feed rate")));
    assert!(cam::gcode_with_drc_override(&loaded, &plan, true).is_err());
}

#[test]
fn saved_presets_persist_without_selecting_themselves_in_new_projects() {
    use plasmanest::presets::Store;
    let file = Temp::new("presets.json");
    let mut store = Store::load(file.0.clone()).unwrap();
    let mut configured = project();
    configured.lead_in = Some(0.);
    configured.lead_out = Some(0.);
    configured.material.pierce_delay = Some(0.);
    configured.pierce_z = Some(3.);
    configured.cutting_z = Some(1.25);
    store.save(&configured).unwrap();
    configured.material.feed = Some(1700.);
    store.save(&configured).unwrap();
    let reloaded = Store::load(file.0.clone()).unwrap();
    assert_eq!(reloaded.presets.len(), 1);
    let mut fresh = Project::default();
    assert_eq!(fresh.missing_cutting_parameters().len(), 3);
    reloaded.presets[0].apply(&mut fresh);
    fresh.require_cutting_parameters().unwrap();
    assert_eq!(fresh.material.feed, Some(1700.));
    assert_eq!(fresh.material.pierce_delay, Some(0.));
    assert_eq!((fresh.lead_in, fresh.lead_out), (Some(0.), Some(0.)));
    assert_eq!((fresh.pierce_z, fresh.cutting_z), (Some(3.), Some(1.25)));
    assert_eq!(fresh.width, 400.);
    assert!(fresh.instances.is_empty());
    let old_project_numbers = serde_json::to_vec(&configured).unwrap();
    let roundtrip: Project = serde_json::from_slice(&old_project_numbers).unwrap();
    assert_eq!(roundtrip.material.feed, Some(1700.));
    assert_eq!(roundtrip.lead_in, Some(0.));
    assert!(store.save(&Project::default()).is_err());
    assert_eq!(store.presets.len(), 1);

    configured.cutting_z = None;
    store.save(&configured).unwrap();
    let reloaded = Store::load(file.0.clone()).unwrap();
    reloaded.presets[0].apply(&mut fresh);
    assert_eq!((fresh.pierce_z, fresh.cutting_z), (Some(3.), None));
}

#[test]
fn deleting_presets_persists_and_leaves_applied_project_settings_intact() {
    use plasmanest::presets::Store;
    let file = Temp::new("presets.json");
    let mut store = Store::load(file.0.clone()).unwrap();
    let mut configured = project();
    store.save(&configured).unwrap();
    configured.material.name = "Another synthetic preset".into();
    store.save(&configured).unwrap();
    let mut current = Project::default();
    store.presets[0].apply(&mut current);
    let before = serde_json::to_value(&current).unwrap();
    store.delete(0).unwrap();
    let reloaded = Store::load(file.0.clone()).unwrap();
    assert_eq!(reloaded.presets.len(), 1);
    assert_eq!(
        reloaded.presets[0].material.name,
        "Another synthetic preset"
    );
    assert_eq!(serde_json::to_value(&current).unwrap(), before);
    store.delete(0).unwrap();
    assert!(Store::load(file.0.clone()).unwrap().presets.is_empty());
    assert!(store.delete(0).is_err());
}

#[test]
fn independent_axis_scaling_handles_arcs_and_restores_original_geometry() {
    let mut p = project();
    p.lead_in = Some(0.);
    p.material.kerf = Some(0.);
    let id = add(
        &mut p,
        "synthetic-scale-circle.svg",
        vec![Contour::circle(P::new(30., 20.), 20.)],
        P::new(100., 100.),
    );
    let did = p.instances[0].definition;
    let source = serde_json::to_value(&p.definition(did).contours).unwrap();
    p.definition_mut(did).set_scales(P::new(2., 0.5));
    p.definition_mut(did).rotation = 31.;
    p.definition_mut(did).mirror = true;
    p.definition_mut(did).overrides.insert(
        0,
        Override {
            start: Some(P::new(50., 20.)),
            ..Default::default()
        },
    );
    let transformed = p.contours(&p.instances[0]);
    assert!(transformed[0].vertices.iter().all(|v| v.bulge == 0.));
    assert!((p.shape(&p.instances[0]).unsigned_area() - std::f64::consts::PI * 400.).abs() < 1.);
    let plan = cam::build(&p);
    assert!(plan.valid(), "{:?}", plan.issues);
    assert!(
        plan.cuts[0].path.vertices[0]
            .p
            .distance(P::new(100., 100.) + P::new(-40., 0.).rotate(31_f64.to_radians()))
            < geometry::CURVE_TOL
    );
    let code = cam::gcode(&p, &plan).unwrap();
    assert!(!code.contains("G2 X") && !code.contains("G3 X"));
    let independent = p.copy(id, false);
    p.instances
        .iter_mut()
        .find(|i| i.id == independent)
        .unwrap()
        .enabled = false;
    p.definition_mut(did).set_scales(P::new(1., 1.));
    assert_eq!(
        serde_json::to_value(&p.definition(did).contours).unwrap(),
        source
    );
    assert!(
        p.contours(&p.instances[0])[0]
            .vertices
            .iter()
            .all(|v| v.bulge.abs() == 1.)
    );
    let restored = cam::build(&p);
    assert!(
        restored.cuts[0].path.vertices[0]
            .p
            .distance(P::new(100., 100.) + P::new(-20., 0.).rotate(31_f64.to_radians()))
            < geometry::CURVE_TOL
    );
    let code = cam::gcode(&p, &restored).unwrap();
    assert!(code.contains("G2 X") || code.contains("G3 X"));
    let independent = p.instances.iter().find(|i| i.id == independent).unwrap();
    assert_eq!(
        p.definition(independent.definition).scales(),
        P::new(2., 0.5)
    );
    let file = Temp::new("plasmanest");
    p.save(&file.0).unwrap();
    let loaded = Project::load(&file.0).unwrap();
    assert_eq!(
        loaded.definition(independent.definition).scales(),
        P::new(2., 0.5)
    );
}

#[test]
fn legacy_uniform_scale_and_independent_scales_survive_reload() {
    let file = Temp::write(
        "svg",
        r#"<svg xmlns="http://www.w3.org/2000/svg"><rect width="40" height="20"/></svg>"#,
    );
    let mut p = project();
    p.add_import(&file.0, import::load(&file.0, None, None).unwrap());
    let did = p.instances[0].definition;
    p.definition_mut(did).scale = 2.5;
    let legacy = serde_json::to_value(&p).unwrap();
    assert!(legacy["definitions"][0].get("scale_y").is_none());
    let mut loaded: Project = serde_json::from_value(legacy).unwrap();
    assert_eq!(loaded.definition(did).scales(), P::new(2.5, 2.5));
    loaded.definition_mut(did).set_scales(P::new(1.5, 0.75));
    let pivot = loaded.definition(did).pivot;
    std::fs::write(
        &file.0,
        r#"<svg xmlns="http://www.w3.org/2000/svg"><rect width="50" height="30"/></svg>"#,
    )
    .unwrap();
    loaded.reload(did).unwrap();
    assert_eq!(loaded.definition(did).scales(), P::new(1.5, 0.75));
    assert_eq!(loaded.definition(did).pivot, pivot);
    loaded.definition_mut(did).scale_y = Some(0.);
    assert!(loaded.validate().is_err());
}

#[test]
fn explicit_drc_override_exports_generated_paths_and_records_the_issues() {
    let mut p = project();
    p.lead_in = Some(0.);
    add(
        &mut p,
        "synthetic-overlap-a.svg",
        vec![rect(0., 0., 30., 20.)],
        P::new(60., 60.),
    );
    add(
        &mut p,
        "synthetic-overlap-b.svg",
        vec![rect(0., 0., 30., 20.)],
        P::new(70., 60.),
    );
    let plan = cam::build(&p);
    assert!(!plan.valid());
    assert!(!plan.cuts.is_empty());
    assert!(cam::gcode(&p, &plan).is_err());
    let code = cam::gcode_with_drc_override(&p, &plan, true).unwrap();
    assert!(code.contains("exported with DRC override"));
    assert!(code.contains("(DRC:"));
    assert_eq!(code.matches("(Cut ").count(), plan.cuts.len());
    assert!(!code.contains("G91.1"));
    assert!(cam::gcode_with_drc_override(&p, &cam::Plan::default(), true).is_err());
}

#[test]
fn global_torch_commands_round_trip_and_replace_all_torch_control() {
    use plasmanest::settings::UserSettings;

    let file = Temp::new("settings.json");
    assert_eq!(UserSettings::load(&file.0).unwrap(), UserSettings::default());
    let settings = UserSettings {
        torch_on: "M62 P1\nM67 E0 Q{torch_power}\n".into(),
        torch_off: "M63 P1\nM68 E0 Q0\n".into(),
        between_contours: "G4 P1".into(),
        ..Default::default()
    };
    settings.save(&file.0).unwrap();
    let saved = UserSettings::load(&file.0).unwrap();
    assert_eq!(saved, settings);

    let mut p = project();
    p.machine.torch_power = 42.5;
    add(
        &mut p,
        "synthetic-torch.svg",
        vec![rect(0., 0., 30., 20.)],
        P::new(60., 60.),
    );
    let plan = cam::build(&p);
    assert!(plan.valid(), "{:?}", plan.issues);

    let code = cam::gcode_with_settings(&p, &plan, false, &saved).unwrap();
    let off = "M63 P1\nM68 E0 Q0\n";
    assert!(code.contains(&format!("G54 (Work coordinates)\n{off}\n(Cut 1")));
    assert!(code.contains("M62 P1\nM67 E0 Q42.5\nG4 P0.5"));
    assert_eq!(code.matches(off).count(), plan.cuts.len() + 2);
    assert!(code.ends_with(&format!("{off}\n{off}M2 (End of job)\n")));
    assert!(!code.lines().any(|line| line == "G4 P1"));
    assert!(!code.contains("PW_PROBE_CONTOUR"));
    assert!(
        !code
            .lines()
            .any(|line| line.starts_with("M3") || line.starts_with("M5"))
    );

    let partial = UserSettings {
        torch_on: " \n".into(),
        ..saved
    };
    let code = cam::gcode_with_settings(&p, &plan, false, &partial).unwrap();
    assert!(code.contains("M3 S42.5 (Torch on)\nG4 P0.5"));
    assert_eq!(code.matches(off).count(), plan.cuts.len() + 2);
}

#[test]
fn contour_probe_requests_wrap_cuts_and_respect_global_settings_and_stock() {
    use plasmanest::settings::UserSettings;

    let legacy = Temp::write("json", r#"{"torch_off":"M5"}"#);
    let mut settings = UserSettings::load(&legacy.0).unwrap();
    assert!(settings.contour_probing);
    assert_eq!(settings.contour_probe_spacing, 50.);
    settings.contour_probe_spacing = 37.5;
    settings.save(&legacy.0).unwrap();
    assert_eq!(UserSettings::load(&legacy.0).unwrap(), settings);

    let mut p = project();
    add(
        &mut p,
        "synthetic-probe.svg",
        vec![
            rect(0., 0., 40., 30.),
            Contour::circle(P::new(15., 12.), 1.),
        ],
        P::new(60., 60.),
    );
    let did = p.instances[0].definition;
    p.definition_mut(did)
        .overrides
        .entry(1)
        .or_default()
        .spot_mark = true;
    add(
        &mut p,
        "synthetic-arc-probe.svg",
        vec![Contour::circle(P::new(0., 0.), 12.)],
        P::new(120., 60.),
    );
    let plan = cam::build(&p);
    assert!(plan.valid(), "{:?}", plan.issues);
    let default = cam::gcode(&p, &plan).unwrap();
    assert!(default.contains(&format!("(Plasmanest {})\n", plasmanest::BUILD_INFO)));
    assert_eq!(
        default.matches("(PW_PROBE_CONTOUR STEP_MM=50.0)").count(),
        2
    );
    let code = cam::gcode_with_settings(&p, &plan, false, &settings).unwrap();
    let marker = "(PW_PROBE_CONTOUR STEP_MM=37.5)";
    assert_eq!(code.matches(marker).count(), 2);
    assert_eq!(code.matches("(PW_END_CONTOUR)").count(), 2);
    assert!(code.contains(&format!(
        "(Move to pierce point)\nM3 S1000 (Torch on)\nG4 P0.5 (Pierce dwell, seconds)\n{marker}"
    )));
    assert!(code.contains("(PW_END_CONTOUR)\nM5"));
    assert!(!code.split("(Cut ").next().unwrap().contains(marker));

    let torch_on = "G4 P2\nM65 P3\nM3 S12\nG4 P0.2\nM64 P3\nM67 E0 Q2";
    let custom = UserSettings {
        torch_on: torch_on.into(),
        torch_off: "M5\nG0 Z12".into(),
        ..settings.clone()
    };
    let sequenced = cam::gcode_with_settings(&p, &plan, false, &custom).unwrap();
    assert_eq!(sequenced.matches(marker).count(), 2);
    assert!(sequenced.contains(&format!(
        "(Move to pierce point)\n{torch_on}\nG4 P0.5 (Pierce dwell, seconds)\n{marker}\n"
    )));
    assert!(sequenced.contains("(PW_END_CONTOUR)\nM5\nG0 Z12"));
    assert!(
        code.lines()
            .any(|line| line.starts_with("G2 ") || line.starts_with("G3 "))
    );

    let pierce = plan.cuts[0].pierce;
    let pad = P::new(0.1, 0.1);
    p.keepouts.push(plasmanest::model::KeepOut {
        name: "Synthetic gap".into(),
        min: pierce - pad,
        max: pierce + pad,
    });
    let plan = cam::build(&p);
    assert!(plan.valid(), "{:?}", plan.issues);
    let restricted = cam::gcode_with_settings(&p, &plan, false, &settings).unwrap();
    assert_eq!(restricted.matches(marker).count(), 1);

    settings.contour_probing = false;
    let disabled = cam::gcode_with_settings(&p, &plan, false, &settings).unwrap();
    assert_eq!(
        disabled,
        restricted
            .replace(&format!("{marker}\n"), "")
            .replace("(PW_END_CONTOUR)\n", "")
    );
    settings.contour_probe_spacing = 0.;
    assert!(settings.save(&legacy.0).is_err());
}

#[test]
fn z_heights_pierce_before_ignition_and_ramp_to_cutting_height_on_the_lead() {
    let mut p = project();
    add(
        &mut p,
        "synthetic-height-ramp.svg",
        vec![
            rect(0., 0., 30., 20.),
            Contour::circle(P::new(15., 10.), 1.),
        ],
        P::new(65., 70.),
    );
    let did = p.instances[0].definition;
    p.definition_mut(did)
        .overrides
        .entry(1)
        .or_default()
        .spot_mark = true;
    let default = cam::gcode(&p, &cam::build(&p)).unwrap();
    assert!(!default.contains(" Z"));
    p.pierce_z = Some(3.);
    p.cutting_z = Some(1.25);
    let project_file = Temp::new("plasmanest");
    p.save(&project_file.0).unwrap();
    let mut p = Project::load(&project_file.0).unwrap();
    assert_eq!(p.pierce_z, Some(3.));
    assert_eq!(p.cutting_z, Some(1.25));

    let plan = cam::build(&p);
    let code = cam::gcode(&p, &plan).unwrap();
    assert!(code.contains("(Move to spot mark)\nG0 Z3 (Spot mark height)\nM3 S1000"));
    assert!(code.contains(
        "(Move to pierce point)\nG0 Z3 (Pierce height)\nM3 S1000 (Torch on)\nG4 P0.5 (Pierce dwell, seconds)\n(PW_PROBE_CONTOUR STEP_MM=50.0)\nG1 X"
    ));
    let ramp = code
        .lines()
        .find(|line| line.ends_with("(Lead in)"))
        .unwrap();
    assert!(ramp.starts_with("G1 X") && ramp.contains(" Z1.25 F1500"));
    assert_eq!(code.matches("Z1.25").count(), 1);
    assert!(
        code.lines()
            .skip_while(|line| *line != ramp)
            .nth(1)
            .unwrap()
            .starts_with("G1 X")
    );

    p.lead_in = Some(0.);
    let no_lead = cam::gcode(&p, &cam::build(&p)).unwrap();
    assert!(no_lead.contains("G1 Z1.25 F1500 (Cutting height)\nG1 X"));
    assert!(!no_lead.contains("(Lead in)"));
}

#[test]
fn between_contour_gcode_runs_only_between_exported_ignitions() {
    use plasmanest::settings::UserSettings;

    let legacy = Temp::write("json", r#"{"torch_on":"M3","torch_off":"M5"}"#);
    let mut settings = UserSettings::load(&legacy.0).unwrap();
    assert!(settings.between_contours.is_empty());
    settings.between_contours = "G4 P1\n(Between operations)\r\n".into();

    let mut p = project();
    add(
        &mut p,
        "synthetic-between-contours.svg",
        vec![
            rect(0., 0., 50., 40.),
            rect(10., 10., 12., 12.),
            Contour::circle(P::new(30., 15.), 1.),
            Contour::circle(P::new(30., 25.), 1.),
        ],
        P::new(70., 70.),
    );
    let did = p.instances[0].definition;
    for ci in [2, 3] {
        p.definition_mut(did)
            .overrides
            .entry(ci)
            .or_default()
            .spot_mark = true;
    }
    let plan = cam::build(&p);
    assert!(plan.valid(), "{:?}", plan.issues);
    let code = cam::gcode_with_settings(&p, &plan, false, &settings).unwrap();
    let snippet = "G4 P1\n(Between operations)\n";
    let blocks: Vec<_> = code.split(snippet).collect();
    assert_eq!(blocks.len(), 4);
    for (block, kind) in blocks
        .iter()
        .zip(["(Spot mark:", "(Spot mark:", "(Cut 1:", "(Cut 2:"])
    {
        assert!(block.contains(kind));
        assert_eq!(block.lines().filter(|line| *line == "M3").count(), 1);
    }
    for block in &blocks[..2] {
        assert!(block.ends_with("M5\n"));
    }
    assert!(blocks[2].ends_with("(PW_END_CONTOUR)\nM5\n"));
    assert!(blocks[3].ends_with("(PW_END_CONTOUR)\nM5\n\nM5\nM2 (End of job)\n"));

    settings.between_contours = " \n\r\n".into();
    let blank = cam::gcode_with_settings(&p, &plan, false, &settings).unwrap();
    assert_eq!(blank, code.replace(snippet, ""));
}

#[test]
fn contour_numbers_are_unique_across_parts_copies_and_disabled_paths() {
    let mut p = project();
    let a = add(
        &mut p,
        "synthetic-two-contours.svg",
        vec![rect(0., 0., 40., 30.), rect(10., 10., 10., 10.)],
        P::new(60., 60.),
    );
    let b = add(
        &mut p,
        "synthetic-third-contour.svg",
        vec![rect(0., 0., 20., 20.)],
        P::new(140., 60.),
    );
    let c = p.copy(a, true);
    p.instances[0].enabled = false;
    p.instances[1].angle = 43.;
    assert_eq!(p.contour_number(a, 0), 1);
    assert_eq!(p.contour_number(a, 1), 2);
    assert_eq!(p.contour_number(b, 0), 3);
    assert_eq!(p.contour_number(c, 0), 4);
    assert_eq!(p.contour_number(c, 1), 5);
}

#[test]
fn material_preserves_holes_and_islands() {
    let cs = vec![
        rect(0., 0., 100., 100.),
        rect(10., 10., 80., 80.),
        rect(30., 30., 20., 20.),
    ];
    let m = geometry::material(&cs);
    assert!((m.unsigned_area() - 4000.).abs() < 1e-6);
    assert_eq!(geometry::contour_depths(&cs), vec![0, 1, 2]);
    assert!(!geometry::point_inside(&m, P::new(20., 20.)));
    assert!(geometry::point_inside(&m, P::new(35., 35.)));
}
#[test]
fn linked_edits_unlink_and_project_roundtrip() {
    let mut p = project();
    let a = add(
        &mut p,
        "part.svg",
        vec![rect(0., 0., 40., 20.)],
        P::new(40., 40.),
    );
    let b = p.copy(a, true);
    let c = p.copy(a, false);
    let did = p.instances[0].definition;
    p.definition_mut(did).scale = 2.;
    p.definition_mut(did).mirror = true;
    p.definition_mut(did).rotation = 37.;
    let shape_a = p.shape(&p.instances[0]);
    let shape_b = p.shape(p.instances.iter().find(|i| i.id == b).unwrap());
    let shape_c = p.shape(p.instances.iter().find(|i| i.id == c).unwrap());
    assert!((shape_a.unsigned_area() - 3200.).abs() < 1e-3);
    assert!((shape_b.unsigned_area() - 3200.).abs() < 1e-3);
    assert!((shape_c.unsigned_area() - 800.).abs() < 1e-6);
    p.unlink(b);
    let before = p.shape(p.instances.iter().find(|i| i.id == b).unwrap());
    p.definition_mut(did).scale = 3.;
    let after = p.shape(p.instances.iter().find(|i| i.id == b).unwrap());
    assert!(before.xor(&after).unsigned_area() < 1e-6);
    p.remove(a);
    p.validate().unwrap();
    let file = Temp::new("plasmanest");
    p.save(&file.0).unwrap();
    let loaded = Project::load(&file.0).unwrap();
    assert_eq!(
        serde_json::to_value(&p).unwrap(),
        serde_json::to_value(&loaded).unwrap()
    );
}
#[test]
fn reload_retains_frames_transforms_and_independent_geometry() {
    let file = Temp::write(
        "svg",
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="100mm" viewBox="0 0 100 100"><rect x="10" y="10" width="20" height="20"/></svg>"#,
    );
    let mut p = project();
    let id = p.add_import(&file.0, import::load(&file.0, None, None).unwrap());
    p.copy(id, true);
    let independent = p.copy(id, false);
    let did = p.instances[0].definition;
    p.definition_mut(did).scale = 1.5;
    p.definition_mut(did).mirror = true;
    p.instances[0].position = P::new(78., 90.);
    p.instances[0].angle = 31.;
    let pivot = p.definition(did).pivot;
    let positions: Vec<_> = p.instances.iter().map(|i| (i.position, i.angle)).collect();
    std::fs::write(&file.0,r#"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="100mm" viewBox="0 0 100 100"><rect x="10" y="10" width="30" height="20"/></svg>"#).unwrap();
    p.reload(did).unwrap();
    assert_eq!(p.definition(did).pivot, pivot);
    assert_eq!(
        positions,
        p.instances
            .iter()
            .map(|i| (i.position, i.angle))
            .collect::<Vec<_>>()
    );
    assert_eq!(p.definition(did).scale, 1.5);
    let c = p.instances.iter().find(|i| i.id == independent).unwrap();
    assert!((p.shape(c).unsigned_area() - 400.).abs() < 1e-6);
    assert!((p.shape(&p.instances[0]).unsigned_area() - 1350.).abs() < 1e-3);
    std::fs::write(&file.0, "broken").unwrap();
    let before = serde_json::to_value(&p).unwrap();
    assert!(p.reload(did).is_err());
    assert_eq!(before, serde_json::to_value(&p).unwrap());
}
#[test]
fn circular_arcs_survive_import_offset_mirror_and_export() {
    let file = Temp::write(
        "svg",
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="100mm" viewBox="0 0 100 100"><circle cx="50" cy="50" r="20"/></svg>"#,
    );
    let imported = import::load(&file.0, None, None).unwrap();
    assert!(
        imported.contours[0]
            .vertices
            .iter()
            .all(|v| v.bulge.abs() > 0.9)
    );
    let mut p = project();
    let id = p.add_import(&file.0, imported);
    p.instances[0].position = P::new(70., 70.);
    let did = p.instances[0].definition;
    p.definition_mut(did).mirror = true;
    let plan = cam::build(&p);
    assert!(plan.valid(), "{:?}", plan.issues);
    let code = cam::gcode(&p, &plan).unwrap();
    assert!(code.contains("G2 X"));
    assert!(code.contains("G90 (Absolute positions)"));
    assert!(!code.contains("G91.1"));
    assert!(!code.contains("G90.1"));
    assert!(
        code.lines()
            .filter(|line| line.starts_with("G2 X"))
            .all(|line| line.contains(" I") && line.contains(" J"))
    );
    assert!(code.contains("G4 P0.5"));
    assert!(!code.contains(" Z"));
    assert!(plan.cuts.iter().all(|c| c.instance == id));
    let expected = std::f64::consts::PI * (20.6f64).powi(2);
    assert!((plan.cuts[0].path.area().abs() - expected).abs() < 1.0);
}
#[test]
fn dxf_units_and_stitched_line_arc_preserved() {
    let text = "0\nSECTION\n2\nHEADER\n9\n$INSUNITS\n70\n1\n0\nENDSEC\n0\nSECTION\n2\nENTITIES\n0\nCIRCLE\n10\n1\n20\n1\n40\n0.5\n0\nENDSEC\n0\nEOF\n";
    let file = Temp::write("dxf", text);
    let data = import::load(&file.0, None, None).unwrap();
    assert_eq!(data.unit_scale, 25.4);
    assert!((data.contours[0].vertices[0].p.x - 38.1).abs() < 1e-8);
}
#[test]
fn dxf_open_path_is_drc_error() {
    let file = Temp::write(
        "dxf",
        "0\nSECTION\n2\nENTITIES\n0\nLINE\n10\n0\n20\n0\n11\n30\n21\n0\n0\nENDSEC\n0\nEOF\n",
    );
    let mut p = project();
    p.add_import(&file.0, import::load(&file.0, None, None).unwrap());
    let plan = cam::build(&p);
    assert!(
        plan.issues
            .iter()
            .any(|i| i.message.contains("Open contour"))
    );
    assert!(cam::gcode(&p, &plan).is_err());
}
#[test]
fn full_containment_orders_nested_part_before_host_hole() {
    let mut p = project();
    let host = add(
        &mut p,
        "host",
        vec![rect(-60., -60., 120., 120.), rect(-40., -40., 80., 80.)],
        P::new(100., 100.),
    );
    let child = add(
        &mut p,
        "child",
        vec![
            rect(-15., -15., 30., 30.),
            Contour::circle(P::default(), 5.),
        ],
        P::new(100., 100.),
    );
    let plan = cam::build(&p);
    assert!(plan.valid(), "{:?}", plan.issues);
    let order: Vec<_> = plan
        .cuts
        .iter()
        .map(|c| (c.instance, c.contour, c.depth))
        .collect();
    assert_eq!(
        order,
        vec![(child, 1, 3), (child, 0, 2), (host, 1, 1), (host, 0, 0)]
    );
}
#[test]
fn drc_detects_overlaps_keepouts_and_bad_leads() {
    let mut p = project();
    let a = add(
        &mut p,
        "a",
        vec![rect(-20., -20., 40., 40.)],
        P::new(40., 40.),
    );
    add(
        &mut p,
        "b",
        vec![rect(-20., -20., 40., 40.)],
        P::new(45., 40.),
    );
    assert!(
        cam::build(&p)
            .issues
            .iter()
            .any(|e| e.message.contains("Overlap"))
    );
    p.instances[1].enabled = false;
    p.keepouts.push(plasmanest::model::KeepOut {
        name: "Used".into(),
        min: P::new(30., 30.),
        max: P::new(50., 50.),
    });
    assert!(
        cam::build(&p)
            .issues
            .iter()
            .any(|e| e.message.contains("keep-out"))
    );
    p.keepouts.clear();
    let did = p.instances[0].definition;
    p.definition_mut(did).overrides.insert(
        0,
        Override {
            lead_in: Some(1000.),
            ..Default::default()
        },
    );
    let plan = cam::build(&p);
    assert!(
        plan.issues
            .iter()
            .any(|e| e.instance == Some(a) && e.message.contains("lead"))
    );
}
#[test]
fn kerf_erases_small_hole_and_blocks_output() {
    let mut p = project();
    add(
        &mut p,
        "tiny hole",
        vec![
            rect(-20., -20., 40., 40.),
            Contour::circle(P::default(), 0.3),
        ],
        P::new(50., 50.),
    );
    let plan = cam::build(&p);
    assert!(plan.issues.iter().any(|e| e.message.contains("erases")));
    assert!(cam::gcode(&p, &plan).is_err());
}
#[test]
fn disabled_parts_never_enter_cutting_plan() {
    let mut p = project();
    let a = add(
        &mut p,
        "enabled",
        vec![rect(-10., -10., 20., 20.)],
        P::new(40., 40.),
    );
    let b = add(
        &mut p,
        "disabled",
        vec![rect(-10., -10., 20., 20.)],
        P::new(40., 40.),
    );
    p.instances[1].enabled = false;
    let plan = cam::build(&p);
    assert!(plan.valid(), "{:?}", plan.issues);
    assert!(plan.cuts.iter().all(|c| c.instance == a && c.instance != b));
    assert!(!cam::gcode(&p, &plan).unwrap().contains("disabled"));
}
#[test]
fn nesting_fits_child_inside_host_opening() {
    let mut p = project();
    p.width = 125.;
    p.height = 125.;
    p.margin = 2.;
    p.lead_in = Some(0.);
    p.material.kerf = Some(0.5);
    let host = add(
        &mut p,
        "frame",
        vec![rect(-50., -50., 100., 100.), rect(-35., -35., 70., 70.)],
        P::new(60., 60.),
    );
    let child = add(
        &mut p,
        "insert",
        vec![rect(-20., -20., 40., 40.)],
        P::new(200., 20.),
    );
    let result = nesting::nest(&p, 3., Arc::new(AtomicBool::new(false)), None);
    assert_eq!(result.placed, 2, "{result:?}");
    p.instances = result.instances;
    let h = p.instances.iter().find(|i| i.id == host).unwrap();
    let c = p.instances.iter().find(|i| i.id == child).unwrap();
    let hole = p.contours(h)[1].polygon_geo();
    let shape = p.shape(c);
    assert!(
        shape
            .difference(&geo::MultiPolygon::new(vec![hole]))
            .unsigned_area()
            < 1e-6
    );
    let plan = cam::build(&p);
    assert!(plan.valid(), "{:?}", plan.issues);
}
#[test]
fn unplaced_parts_fully_outside_sheet_and_retryable() {
    let mut p = project();
    p.width = 50.;
    p.height = 50.;
    p.lead_in = Some(0.);
    let a = add(
        &mut p,
        "oversize",
        vec![rect(0., 0., 100., 100.)],
        P::new(50., 50.),
    );
    let r = nesting::nest(&p, 0.2, Arc::new(AtomicBool::new(false)), None);
    p.instances = r.instances;
    let i = p.instances.iter().find(|i| i.id == a).unwrap();
    assert!(!i.enabled && i.auto_excluded);
    assert!(geometry::bounds(&p.shape(i)).0.x > p.width);
    p.width = 200.;
    p.height = 200.;
    let r = nesting::nest(&p, 0.5, Arc::new(AtomicBool::new(false)), None);
    assert_eq!(r.placed, 1);
    assert!(r.instances[0].enabled);
}
#[test]
fn malformed_projects_are_rejected_before_using_references() {
    let mut p = project();
    add(
        &mut p,
        "part",
        vec![rect(0., 0., 10., 10.)],
        P::new(20., 20.),
    );
    p.instances[0].definition = 999;
    assert!(p.validate().is_err());
    p.instances[0].definition = p.definitions[0].id;
    p.margin = f64::NAN;
    assert!(p.validate().is_err());
}

fn cuboid(triangles: &mut Vec<stl_io::Triangle>, x: f32, y: f32, w: f32, h: f32, z: f32) {
    let v = [
        [x, y, 0.],
        [x + w, y, 0.],
        [x + w, y + h, 0.],
        [x, y + h, 0.],
        [x, y, z],
        [x + w, y, z],
        [x + w, y + h, z],
        [x, y + h, z],
    ];
    for f in [
        [0, 2, 1],
        [0, 3, 2],
        [4, 5, 6],
        [4, 6, 7],
        [0, 1, 5],
        [0, 5, 4],
        [1, 2, 6],
        [1, 6, 5],
        [2, 3, 7],
        [2, 7, 6],
        [3, 0, 4],
        [3, 4, 7],
    ] {
        triangles.push(stl_io::Triangle {
            normal: stl_io::Normal::new([0.; 3]),
            vertices: f.map(|i| stl_io::Vertex::new(v[i])),
        });
    }
}
#[test]
fn mesh_axis_selection_uses_union_area_and_keeps_openings() {
    let file = Temp::new("stl");
    let mut tri = Vec::new();
    cuboid(&mut tri, 0., 0., 100., 10., 2.);
    cuboid(&mut tri, 0., 50., 100., 10., 2.);
    cuboid(&mut tri, 0., 10., 10., 40., 2.);
    cuboid(&mut tri, 90., 10., 10., 40., 2.);
    stl_io::write_stl(&mut std::fs::File::create(&file.0).unwrap(), tri.iter()).unwrap();
    let data = import::load(&file.0, None, None).unwrap();
    assert_eq!(data.projection, Some(0));
    let shape = geometry::material(&data.contours);
    assert!((shape.unsigned_area() - 2800.).abs() < 1e-5);
    assert!(!geometry::point_inside(&shape, P::new(50., 30.)));
}
#[test]
fn threemf_build_transforms_and_units_are_applied() {
    use std::io::Write;
    let file = Temp::new("3mf");
    let mut zip = zip::ZipWriter::new(std::fs::File::create(&file.0).unwrap());
    let opts = zip::write::SimpleFileOptions::default();
    zip.start_file("_rels/.rels", opts).unwrap();
    zip.write_all(br#"<Relationships><Relationship Type="http://schemas.microsoft.com/3dmanufacturing/2013/01/3dmodel" Target="/3D/model.model"/></Relationships>"#).unwrap();
    zip.start_file("3D/model.model", opts).unwrap();
    zip.write_all(br#"<model unit="inch"><resources><object id="1"><mesh><vertices><vertex x="0" y="0" z="0"/><vertex x="1" y="0" z="0"/><vertex x="0" y="1" z="0"/></vertices><triangles><triangle v1="0" v2="1" v3="2"/></triangles></mesh></object><object id="2"><components><component objectid="1" transform="1 0 0 0 1 0 0 0 1 2 3 0"/></components></object></resources><build><item objectid="2" transform="1 0 0 0 1 0 0 0 1 4 5 0"/></build></model>"#).unwrap();
    zip.finish().unwrap();
    let data = import::load(&file.0, None, None).unwrap();
    let (a, b) = geometry::bounds(&geometry::material(&data.contours));
    assert!((a.x - 152.4).abs() < 1e-6);
    assert!((a.y - 203.2).abs() < 1e-6);
    assert!((b.x - a.x - 25.4).abs() < 1e-6);
}

#[test]
fn scaled_svg_ellipse_is_approximated_in_final_physical_units() {
    let file = Temp::write(
        "svg",
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="1000mm" height="1000mm" viewBox="0 0 10 10"><ellipse cx="5" cy="5" rx="3" ry="2"/></svg>"#,
    );
    let data = import::load(&file.0, None, None).unwrap();
    let polygon = data.contours[0].polygon_geo();
    use geo::{Distance, Euclidean, Point};
    for j in 0..1000 {
        let t = j as f64 * std::f64::consts::TAU / 1000.;
        let point = Point::new(500. + 300. * t.cos(), 500. + 200. * t.sin());
        assert!(Euclidean.distance(&point, polygon.exterior()) <= 0.01001);
    }
}

#[test]
fn dense_nearly_collinear_polygon_offset_stays_one_outward_contour() {
    // Synthetic analytic curve with tiny edges; no external CAD data is used.
    let mut points = Vec::new();
    for j in 0..257 {
        let t = j as f64 * std::f64::consts::TAU / 257.;
        let u = (j + 1) as f64 * std::f64::consts::TAU / 257.;
        let radius = |a: f64| 13.7 + 0.003 * (17. * a).sin() + 0.0001 * (71. * a).cos();
        let a = P::new(t.cos(), t.sin()) * radius(t);
        let b = P::new(u.cos(), u.sin()) * radius(u);
        points.push(a);
        points.push(a + (b - a) * 1e-7);
    }
    let contour = Contour::polygon(points).reversed();
    let paths = cam::offset(&contour, 0.43);
    assert_eq!(paths.len(), 1);
    assert!(paths[0].area().abs() > contour.area().abs());
    let mut p = project();
    p.material.kerf = Some(0.86);
    add(&mut p, "synthetic contour", vec![contour], P::new(40., 40.));
    let plan = cam::build(&p);
    assert!(plan.valid(), "{:?}", plan.issues);
}

#[test]
fn nesting_reports_a_complete_seed_before_refining_complex_shapes() {
    use std::sync::mpsc;
    let mut p = project();
    p.width = 400.;
    p.height = 300.;
    for j in 0..5 {
        let radius = 12. + j as f64 * 3.;
        let points = (0..333).map(|k| {
            let t = k as f64 * std::f64::consts::TAU / 333.;
            P::new(t.cos(), t.sin()) * (radius + 0.01 * (t * 23.).sin())
        });
        add(
            &mut p,
            &format!("synthetic {}", j + 1),
            vec![Contour::polygon(points)],
            P::new(50., 50.),
        );
    }
    let (tx, rx) = mpsc::channel();
    let cancel = Arc::new(AtomicBool::new(false));
    let c = cancel.clone();
    let worker = std::thread::spawn(move || nesting::nest(&p, 5., c, Some(tx)));
    let progress = rx
        .recv_timeout(std::time::Duration::from_secs(2))
        .expect("No early nesting progress");
    assert_eq!(progress.placed, 5);
    assert!(progress.width > 0. && progress.height > 0.);
    assert!(progress.utilization > 0. && progress.utilization <= 100.);
    cancel.store(true, Ordering::Relaxed);
    let result = worker.join().unwrap();
    assert_eq!(result.placed, 5);
}
