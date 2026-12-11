//! A single cutting plan feeds both the preview and the GRBL writer.
use crate::{
    geometry::{self, CURVE_TOL, Contour, EPS, P, Vertex},
    model::Project,
    settings::UserSettings,
};
use anyhow::{Result, bail};
use cavalier_contours::polyline::{PlineOffsetOptions, PlineSource, PlineSourceMut, Polyline};
use geo::{
    Area, BooleanOps, Buffer, Contains, Distance, Euclidean, Intersects, LineString, MultiPolygon,
    Polygon, Validation,
};
use serde::{Deserialize, Serialize};
use std::fmt::Write;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Issue {
    pub instance: Option<u64>,
    pub contour: Option<usize>,
    pub message: String,
}
#[derive(Clone, Debug)]
pub struct Cut {
    pub instance: u64,
    pub contour: usize,
    pub name: String,
    pub path: Contour,
    pub pierce: P,
    pub exit: P,
    pub depth: usize,
    pub nominal: Polygon,
}
#[derive(Clone, Debug)]
pub struct SpotMark {
    pub instance: u64,
    pub contour: usize,
    pub point: P,
}
#[derive(Clone, Debug, Default)]
pub struct Plan {
    pub cuts: Vec<Cut>,
    pub spot_marks: Vec<SpotMark>,
    pub issues: Vec<Issue>,
    pub length: f64,
}
impl Plan {
    pub fn valid(&self) -> bool {
        self.issues.is_empty() && self.has_operations()
    }
    pub fn has_operations(&self) -> bool {
        !self.cuts.is_empty() || !self.spot_marks.is_empty()
    }
}
fn issue(
    plan: &mut Plan,
    instance: Option<u64>,
    contour: Option<usize>,
    message: impl Into<String>,
) {
    plan.issues.push(Issue {
        instance,
        contour,
        message: message.into(),
    });
}

pub fn offset(c: &Contour, distance: f64) -> Vec<Contour> {
    if distance.abs() < EPS {
        return vec![c.clone()];
    }
    if c.vertices.iter().all(|v| v.bulge.abs() < EPS) {
        // Mesh projections contain almost-collinear edges at very different
        // scales. Polygon offsetting handles these without the arc offsetter's
        // unstable self-intersection stitching. Keep analytic arcs on the
        // original arc-preserving path below.
        use geo::algorithm::buffer::{BufferStyle, LineJoin};
        let clockwise = c.area() < 0.;
        let polygon = c.polygon_geo();
        let buffered = polygon.buffer_with_style(
            BufferStyle::new(if clockwise { distance } else { -distance })
                .line_join(LineJoin::Round(0.05)),
        );
        return geometry::from_material(&buffered)
            .into_iter()
            .map(|p| {
                if (p.area() < 0.) == clockwise {
                    p
                } else {
                    p.reversed()
                }
            })
            .collect();
    }
    let mut pl = Polyline::<f64>::new_closed();
    for v in &c.vertices {
        pl.add(v.p.x, v.p.y, v.bulge);
    }
    let opts = PlineOffsetOptions {
        handle_self_intersects: true,
        pos_equal_eps: 1e-8,
        offset_dist_eps: 1e-7,
        ..Default::default()
    };
    pl.parallel_offset_opt(distance, &opts)
        .iter()
        .map(|p| Contour {
            vertices: p
                .iter_vertexes()
                .map(|v| Vertex::new(P::new(v.x, v.y), v.bulge))
                .collect(),
            closed: true,
        })
        .collect()
}
fn at(c: &Contour, i: usize, t: f64) -> P {
    let a = c.vertices[i];
    let b = c.vertices[(i + 1) % c.vertices.len()];
    if let Some((center, r, delta)) = geometry::arc(a.p, b.p, a.bulge) {
        let angle = (a.p.y - center.y).atan2(a.p.x - center.x) + delta * t;
        center + P::new(angle.cos(), angle.sin()) * r
    } else {
        a.p + (b.p - a.p) * t
    }
}
fn start_at(c: &Contour, i: usize, t: f64) -> Contour {
    let n = c.vertices.len();
    let v = c.vertices[i];
    let delta = 4. * v.bulge.atan();
    let start = at(c, i, t);
    let mut vertices = vec![Vertex::new(
        start,
        if v.bulge.abs() < EPS {
            0.
        } else {
            ((1. - t) * delta / 4.).tan()
        },
    )];
    for j in 1..=n {
        let mut w = c.vertices[(i + j) % n];
        if j == n {
            w.bulge = if v.bulge.abs() < EPS {
                0.
            } else {
                (t * delta / 4.).tan()
            };
        }
        vertices.push(w);
    }
    Contour {
        vertices,
        closed: true,
    }
}
fn nearest_parameter(c: &Contour, p: P) -> (usize, f64) {
    let mut best = (0, 0.5, f64::INFINITY);
    for i in 0..c.vertices.len() {
        let a = c.vertices[i];
        let b = c.vertices[(i + 1) % c.vertices.len()];
        let t = if let Some((center, _, delta)) = geometry::arc(a.p, b.p, a.bulge) {
            let aa = (a.p.y - center.y).atan2(a.p.x - center.x);
            let ap = (p.y - center.y).atan2(p.x - center.x);
            let d = if delta > 0. {
                (ap - aa).rem_euclid(geometry::full_turn())
            } else {
                -(aa - ap).rem_euclid(geometry::full_turn())
            };
            (d / delta).clamp(0.00001, 0.99999)
        } else {
            let d = b.p - a.p;
            (((p - a.p).x * d.x + (p - a.p).y * d.y) / (d.x * d.x + d.y * d.y).max(EPS))
                .clamp(0.00001, 0.99999)
        };
        let distance = at(c, i, t).distance(p);
        if distance < best.2 {
            best = (i, t, distance);
        }
    }
    (best.0, best.1)
}
fn lead_points(c: &Contour, input: f64, output: f64) -> (P, P) {
    let a = c.vertices[0];
    let b = c.vertices[1];
    let tangent = if let Some((center, _, delta)) = geometry::arc(a.p, b.p, a.bulge) {
        (a.p - center).perp().unit() * delta.signum()
    } else {
        (b.p - a.p).unit()
    };
    let scrap = tangent.perp();
    (a.p + scrap * input, a.p + scrap * output)
}
fn lead_valid(
    a: P,
    b: P,
    good: &MultiPolygon,
    contours: &[&Contour],
    width: f64,
    sheet: &Polygon,
) -> bool {
    if a.distance(b) < EPS {
        return true;
    }
    let radius = width / 2.;
    use geo::BoundingRect;
    let rect = sheet.bounding_rect().unwrap();
    if [a, b].iter().any(|p| {
        p.x < rect.min().x + radius - EPS
            || p.x > rect.max().x - radius + EPS
            || p.y < rect.min().y + radius - EPS
            || p.y > rect.max().y - radius + EPS
    }) {
        return false;
    }
    if geometry::point_inside(good, (a + b) * 0.5) {
        return false;
    }
    if width <= EPS {
        let swept = LineString::from(vec![(a.x, a.y), (b.x, b.y)]).buffer(1e-7);
        return swept.intersection(good).unsigned_area() < 1e-10;
    }
    contours
        .iter()
        .all(|c| geometry::lead_distance(a, b, c) + EPS >= radius)
}

pub fn build(project: &Project) -> Plan {
    let mut plan = Plan::default();
    if let Err(e) = project.validate() {
        issue(&mut plan, None, None, e.to_string());
        return plan;
    }
    for name in project.missing_cutting_parameters() {
        issue(
            &mut plan,
            None,
            None,
            format!("Enter cutting parameter: {name}"),
        );
    }
    let kerf = project.material.kerf.unwrap_or(0.);
    let enabled: Vec<_> = project.instances.iter().filter(|i| i.enabled).collect();
    if enabled.is_empty() {
        issue(&mut plan, None, None, "No enabled parts");
        return plan;
    }
    let sheet = geometry::rectangle(P::default(), P::new(project.width, project.height));
    let usable = geometry::rectangle(
        P::new(project.margin, project.margin),
        P::new(
            project.width - project.margin,
            project.height - project.margin,
        ),
    );
    if project.margin * 2. >= project.width.min(project.height) {
        issue(&mut plan, None, None, "Margin leaves no usable sheet area");
        return plan;
    }
    let mut shapes = Vec::new();
    let mut cut_groups = Vec::new();
    for i in &enabled {
        let d = project.definition(i.definition);
        let contours = project.contours(i);
        if d.needs_review {
            issue(
                &mut plan,
                Some(i.id),
                None,
                "Reload changed contours: review or clear contour overrides",
            );
        }
        let mut indices: Vec<usize> = Vec::new();
        for (ci, c) in contours.iter().enumerate() {
            let spot_mark = d.is_spot_mark(ci);
            let preceding_cuts = indices.len();
            if !spot_mark {
                indices.push(ci);
            }
            if !c.closed {
                issue(
                    &mut plan,
                    Some(i.id),
                    Some(ci),
                    "Open contour; join or close it in the source file",
                );
                continue;
            }
            if c.vertices.len() < 2 || c.area().abs() < EPS {
                issue(&mut plan, Some(i.id), Some(ci), "Degenerate contour");
                continue;
            }
            let polygon = c.polygon_geo();
            if !polygon.is_valid() {
                issue(
                    &mut plan,
                    Some(i.id),
                    Some(ci),
                    "Self-intersecting or invalid contour",
                );
                if spot_mark {
                    continue;
                }
            }
            if spot_mark {
                let Some(point) = c.perimeter_centroid() else {
                    issue(
                        &mut plan,
                        Some(i.id),
                        Some(ci),
                        "Invalid spot mark centroid",
                    );
                    continue;
                };
                let p = geo::Point::new(point.x, point.y);
                if !usable.intersects(&p) {
                    issue(
                        &mut plan,
                        Some(i.id),
                        Some(ci),
                        "Spot mark violates the sheet-edge margin",
                    );
                }
                for k in &project.keepouts {
                    if geometry::rectangle(k.min, k.max).intersects(&p) {
                        issue(
                            &mut plan,
                            Some(i.id),
                            Some(ci),
                            format!("Spot mark overlaps keep-out: {}", k.name),
                        );
                    }
                }
                plan.spot_marks.push(SpotMark {
                    instance: i.id,
                    contour: ci,
                    point,
                });
                continue;
            }
            for &cj in &indices[..preceding_cuts] {
                if polygon
                    .exterior()
                    .intersects(contours[cj].polygon_geo().exterior())
                {
                    issue(
                        &mut plan,
                        Some(i.id),
                        Some(cj),
                        "Contours cross or touch within this imported part",
                    );
                }
            }
        }
        let cutting: Vec<_> = contours
            .into_iter()
            .enumerate()
            .filter_map(|(ci, c)| (!d.is_spot_mark(ci)).then_some(c))
            .collect();
        let shape = geometry::material(&cutting);
        if shape.0.is_empty() && (!cutting.is_empty() || d.contours.is_empty()) {
            issue(
                &mut plan,
                Some(i.id),
                None,
                "Part has no closed material region",
            );
        }
        if shape
            .difference(&MultiPolygon::new(vec![usable.clone()]))
            .unsigned_area()
            > 1e-7
        {
            issue(
                &mut plan,
                Some(i.id),
                None,
                "Part violates the sheet-edge margin",
            );
        }
        for k in &project.keepouts {
            if shape
                .intersection(&MultiPolygon::new(vec![geometry::rectangle(k.min, k.max)]))
                .unsigned_area()
                > 1e-7
            {
                issue(
                    &mut plan,
                    Some(i.id),
                    None,
                    format!("Part overlaps keep-out: {}", k.name),
                );
            }
        }
        shapes.push(shape);
        cut_groups.push((indices, cutting));
    }
    for a in 0..enabled.len() {
        for b in 0..a {
            if shapes[a].0.is_empty() || shapes[b].0.is_empty() {
                continue;
            }
            let overlap = shapes[a].intersection(&shapes[b]).unsigned_area() > 1e-7;
            let gap = Euclidean.distance(&shapes[a], &shapes[b]);
            let curved = cut_groups[a]
                .1
                .iter()
                .chain(&cut_groups[b].1)
                .any(|c| c.vertices.iter().any(|v| v.bulge.abs() > EPS));
            let uncertainty = if curved { 2. * CURVE_TOL } else { 0. };
            if overlap || gap + EPS < project.margin + uncertainty {
                issue(
                    &mut plan,
                    Some(enabled[a].id),
                    None,
                    format!(
                        "Overlap or insufficient gap to part #{} (measured {:.3} mm)",
                        enabled[b].id, gap
                    ),
                );
                issue(
                    &mut plan,
                    Some(enabled[b].id),
                    None,
                    format!("Overlap or insufficient gap to part #{}", enabled[a].id),
                );
            }
        }
    }
    let good = geo::algorithm::bool_ops::unary_union(shapes.iter());
    let nominal_contours: Vec<_> = cut_groups
        .iter()
        .flat_map(|(_, cuts)| cuts.iter())
        .collect();
    for (ix, i) in enabled.iter().enumerate() {
        let d = project.definition(i.definition);
        let (indices, contours) = &cut_groups[ix];
        let depths = geometry::contour_depths(contours);
        for ((&ci, c), local_depth) in indices.iter().zip(contours).zip(depths) {
            let nominal = c.polygon_geo();
            if !c.closed || c.vertices.len() < 2 || !nominal.is_valid() {
                continue;
            }
            let outer = local_depth.is_multiple_of(2);
            let oriented = if (c.area() < 0.) == outer {
                c.clone()
            } else {
                c.reversed()
            };
            let paths = offset(&oriented, kerf / 2.);
            if paths.len() != 1 {
                issue(
                    &mut plan,
                    Some(i.id),
                    Some(ci),
                    format!(
                        "Kerf compensation {} this contour",
                        if paths.is_empty() { "erases" } else { "splits" }
                    ),
                );
                continue;
            }
            let path = &paths[0];
            if path.vertices.len() < 2 {
                issue(
                    &mut plan,
                    Some(i.id),
                    Some(ci),
                    "Kerf compensation produced no usable path",
                );
                continue;
            }
            let override_ = d.overrides.get(&ci);
            let input = override_
                .and_then(|o| o.lead_in)
                .unwrap_or(project.lead_in.unwrap_or(0.));
            let output = override_
                .and_then(|o| o.lead_out)
                .unwrap_or(project.lead_out.unwrap_or(0.));
            let manual = override_.and_then(|o| o.start).map(|p| {
                Contour::polygon([p])
                    .transformed_xy(
                        d.pivot,
                        i.position,
                        d.scales(),
                        d.mirror,
                        d.rotation + i.angle,
                    )
                    .vertices[0]
                    .p
            });
            let mut candidates = Vec::new();
            if let Some(p) = manual {
                candidates.push(nearest_parameter(path, p));
            } else {
                let mut edges: Vec<_> = (0..path.vertices.len()).collect();
                edges.sort_by(|a, b| {
                    geometry::arc_length(
                        path.vertices[*b].p,
                        path.vertices[(*b + 1) % path.vertices.len()].p,
                        path.vertices[*b].bulge,
                    )
                    .total_cmp(&geometry::arc_length(
                        path.vertices[*a].p,
                        path.vertices[(*a + 1) % path.vertices.len()].p,
                        path.vertices[*a].bulge,
                    ))
                });
                for t in [0.5, 0.25, 0.75] {
                    for edge in &edges {
                        candidates.push((*edge, t));
                    }
                }
            }
            let mut chosen = None;
            for (edge, t) in candidates {
                let rotated = start_at(path, edge, t);
                let (pierce, exit) = lead_points(&rotated, input, output);
                let start = rotated.vertices[0].p;
                if lead_valid(pierce, start, &good, &nominal_contours, kerf, &sheet)
                    && lead_valid(start, exit, &good, &nominal_contours, kerf, &sheet)
                {
                    chosen = Some((rotated, pierce, exit));
                    break;
                }
            }
            let (path, pierce, exit) = if let Some(v) = chosen {
                v
            } else {
                issue(
                    &mut plan,
                    Some(i.id),
                    Some(ci),
                    "No clear lead-in/out: shorten leads, change the start point or give this contour more room",
                );
                let path = start_at(path, 0, 0.5);
                let (p, e) = lead_points(&path, input, output);
                (path, p, e)
            };
            let swept = LineString::new(
                path.samples(CURVE_TOL)
                    .into_iter()
                    .chain(std::iter::once(path.vertices[0].p))
                    .map(Into::into)
                    .collect(),
            )
            .buffer(kerf / 2.);
            if swept
                .difference(&MultiPolygon::new(vec![sheet.clone()]))
                .unsigned_area()
                > 1e-6
            {
                issue(
                    &mut plan,
                    Some(i.id),
                    Some(ci),
                    "Compensated cut extends beyond sheet edge",
                );
            }
            // A split/erased feature can also arise from two independently offset contours meeting.
            let own_interior = shapes[ix].buffer(-CURVE_TOL * 2.);
            if swept.intersection(&own_interior).unsigned_area() > 0.001 {
                issue(
                    &mut plan,
                    Some(i.id),
                    Some(ci),
                    "Kerf sweep removes retained material or invalidates a narrow feature",
                );
            }
            for (j, other) in shapes.iter().enumerate() {
                if j != ix && swept.intersection(other).unsigned_area() > 1e-7 {
                    issue(
                        &mut plan,
                        Some(i.id),
                        Some(ci),
                        format!("Kerf sweep intersects part #{}", enabled[j].id),
                    );
                }
            }
            let mut depth = local_depth;
            for (j, (_, rings)) in cut_groups.iter().enumerate() {
                if j == ix {
                    continue;
                }
                for ring in rings {
                    if ring.polygon_geo().contains(&nominal) {
                        depth += 1;
                    }
                }
            }
            plan.cuts.push(Cut {
                instance: i.id,
                contour: ci,
                name: d.name.clone(),
                path,
                pierce,
                exit,
                depth,
                nominal,
            });
        }
    }
    if plan.cuts.is_empty() {
        return plan;
    }
    // Strict containment defines a DAG; descending depth is a valid topological order.
    plan.cuts.sort_by(|a, b| {
        b.depth.cmp(&a.depth).then_with(|| {
            a.nominal
                .unsigned_area()
                .total_cmp(&b.nominal.unsigned_area())
        })
    });
    for a in 0..plan.cuts.len() {
        for b in 0..a {
            let ca = &plan.cuts[a];
            let cb = &plan.cuts[b];
            let la = closed_line(&ca.path);
            let lb = closed_line(&cb.path);
            if Euclidean.distance(&la, &lb) + EPS < kerf {
                let id = ca.instance;
                let ci = ca.contour;
                issue(
                    &mut plan,
                    Some(id),
                    Some(ci),
                    "Kerf sweeps of neighbouring cutting paths overlap",
                );
            }
        }
    }
    // Simplify the shared preview/export plan, after compensation and start/lead
    // selection. Originals have already undergone full DRC above. A candidate
    // may use the requested surface tolerance, but cannot introduce collisions
    // or change nesting relationships; in those cases retain the original.
    if project.gcode_deviation > 0. {
        let protected: Vec<_> = shapes
            .iter()
            .map(|shape| shape.buffer(-project.gcode_deviation - 2. * CURVE_TOL))
            .collect();
        let mut polygons: Vec<_> = plan.cuts.iter().map(|c| c.path.polygon_geo()).collect();
        let mut lines: Vec<_> = plan.cuts.iter().map(|c| closed_line(&c.path)).collect();
        let curved: Vec<_> = plan
            .cuts
            .iter()
            .map(|c| c.path.vertices.iter().any(|v| v.bulge != 0.))
            .collect();
        for index in 0..plan.cuts.len() {
            let cut = &plan.cuts[index];
            // Reserve the six-decimal output rounding error within the budget.
            let candidate =
                geometry::simplify_cut(&cut.path, (project.gcode_deviation - 1e-6).max(0.));
            if candidate.vertices.len() >= cut.path.vertices.len() {
                continue;
            }
            let polygon = candidate.polygon_geo();
            let line = closed_line(&candidate);
            // Include the curve approximation uncertainty in clearance checks.
            let swept = line.buffer(kerf / 2. + 2. * CURVE_TOL);
            let own = enabled.iter().position(|i| i.id == cut.instance).unwrap();
            if swept
                .difference(&MultiPolygon::new(vec![sheet.clone()]))
                .unsigned_area()
                > 1e-7
                || swept.intersection(&protected[own]).unsigned_area() > 0.001
                || shapes
                    .iter()
                    .enumerate()
                    .any(|(j, shape)| j != own && swept.intersection(shape).unsigned_area() > 1e-7)
            {
                continue;
            }
            let compatible = (0..plan.cuts.len()).filter(|&j| j != index).all(|j| {
                let uncertainty = if curved[index] || curved[j] {
                    2. * CURVE_TOL
                } else {
                    0.
                };
                !line.intersects(&lines[j])
                    && Euclidean.distance(&line, &lines[j]) + EPS >= kerf + uncertainty
                    && polygon.contains(&polygons[j]) == polygons[index].contains(&polygons[j])
                    && polygons[j].contains(&polygon) == polygons[j].contains(&polygons[index])
            });
            if compatible {
                plan.cuts[index].path = candidate;
                lines[index] = line;
                polygons[index] = polygon;
            }
        }
    }
    plan.length = plan
        .cuts
        .iter()
        .map(|c| {
            let vs = &c.path.vertices;
            (0..vs.len())
                .map(|i| geometry::arc_length(vs[i].p, vs[(i + 1) % vs.len()].p, vs[i].bulge))
                .sum::<f64>()
                + c.pierce.distance(vs[0].p)
                + c.exit.distance(vs[0].p)
        })
        .sum();
    plan
}
fn closed_line(c: &Contour) -> LineString {
    LineString::new(
        c.samples(CURVE_TOL)
            .into_iter()
            .chain(std::iter::once(c.vertices[0].p))
            .map(Into::into)
            .collect(),
    )
}
fn number(v: f64) -> String {
    let v = if v.abs() < 0.0000005 { 0. } else { v };
    let mut s = format!("{v:.6}");
    while s.ends_with('0') {
        s.pop();
    }
    if s.ends_with('.') {
        s.pop();
    }
    s
}
fn comment(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_ascii() && !c.is_control() && *c != '(' && *c != ')')
        .collect()
}

fn probe_torch_off(snippet: &str) -> bool {
    let Some(line) = snippet.trim().lines().next() else {
        return false;
    };
    let line = line.split(';').next().unwrap_or_default();
    let command = if let Some((command, tail)) = line.split_once('(') {
        if !tail
            .trim_end()
            .strip_suffix(')')
            .is_some_and(|c| !c.contains(['(', ')']))
        {
            return false;
        }
        command
    } else {
        line
    };
    command.trim().eq_ignore_ascii_case("M5")
}

fn probe_path_on_stock(project: &Project, cut: &Cut) -> bool {
    let path = cut.path.samples(CURVE_TOL);
    let clearance = if cut.path.vertices.iter().any(|v| v.bulge.abs() >= EPS) {
        CURVE_TOL + 1e-6
    } else {
        1e-6
    };
    // A straight segment between points inside the inset sheet stays inside it.
    if !path.iter().copied().chain([cut.pierce, cut.exit]).all(|p| {
        p.x >= clearance
            && p.x <= project.width - clearance
            && p.y >= clearance
            && p.y <= project.height - clearance
    }) {
        return false;
    }
    if project.keepouts.is_empty() {
        return true;
    }
    let line = LineString::new(
        std::iter::once(cut.pierce)
            .chain(path)
            .chain([cut.path.vertices[0].p, cut.exit])
            .map(Into::into)
            .collect(),
    );
    let pad = P::new(clearance, clearance);
    project
        .keepouts
        .iter()
        .all(|keepout| !line.intersects(&geometry::rectangle(keepout.min - pad, keepout.max + pad)))
}

pub fn gcode(project: &Project, plan: &Plan) -> Result<String> {
    gcode_with_drc_override(project, plan, false)
}

/// Explicit export override; missing parameters and unbuildable paths cannot be invented.
pub fn gcode_with_drc_override(
    project: &Project,
    plan: &Plan,
    allow_drc_errors: bool,
) -> Result<String> {
    gcode_with_settings(project, plan, allow_drc_errors, &UserSettings::default())
}

pub fn gcode_with_settings(
    project: &Project,
    plan: &Plan,
    allow_drc_errors: bool,
    settings: &UserSettings,
) -> Result<String> {
    project.require_cutting_parameters()?;
    settings.validate()?;
    if !allow_drc_errors && !plan.valid() {
        bail!("DRC must pass before exporting G-code");
    }
    anyhow::ensure!(plan.has_operations(), "No toolpaths could be generated");
    let power = number(project.machine.torch_power);
    let torch_on = if settings.torch_on.trim().is_empty() {
        format!("M3 S{power} (Torch on)")
    } else {
        settings
            .torch_on
            .trim_end_matches(['\r', '\n'])
            .replace("{torch_power}", &power)
    };
    let custom_off = settings.torch_off.trim_end_matches(['\r', '\n']);
    let (torch_off, final_torch_off) = if custom_off.trim().is_empty() {
        ("M5 (Torch off)", "M5")
    } else {
        (custom_off, custom_off)
    };
    let probe_step = (settings.contour_probing && probe_torch_off(torch_off)).then(|| {
        let mut step = settings.contour_probe_spacing.to_string();
        if !step.contains('.') {
            step.push_str(".0");
        }
        step
    });
    let between_contours = settings.between_contours.trim_end_matches(['\r', '\n']);
    let has_between_contours = !between_contours.trim().is_empty();
    let mut out = String::new();
    if allow_drc_errors && !plan.issues.is_empty() {
        writeln!(
            out,
            "(WARNING: exported with DRC override; {} issues)",
            plan.issues.len()
        )?;
        for issue in &plan.issues {
            writeln!(out, "(DRC: {})", comment(&issue.message))?;
        }
    }
    writeln!(
        out,
        "(Plasmanest - GRBL plasma toolpath)\n(Plasmanest {})\n(Material: {})",
        comment(crate::BUILD_INFO),
        comment(&project.material.name)
    )?;
    let feed = project.material.feed.unwrap_or(0.);
    let pierce_delay = project.material.pierce_delay.unwrap_or(0.);
    let pierce_z = project.pierce_z.map(number);
    let cutting_z = project.cutting_z.map(number);
    let lead_z = cutting_z
        .as_ref()
        .map_or_else(String::new, |z| format!(" Z{z}"));
    if !plan.cuts.is_empty() {
        writeln!(
            out,
            "(Kerf {} mm; feed {} mm/min; pierce delay {} s)\n(G-code line simplification: max deviation {} mm)",
            number(project.material.kerf.unwrap_or(0.)),
            number(feed),
            number(pierce_delay),
            number(project.gcode_deviation)
        )?;
    }
    out.push_str("G21 (Millimetres)\nG17 (XY plane)\nG90 (Absolute positions)\nG94 (Feed per minute)\nG54 (Work coordinates)\n");
    writeln!(out, "{torch_off}")?;
    let origin = project.machine.origin;
    // Mark while the plate and any future cutouts are still in place.
    for (order, mark) in plan.spot_marks.iter().enumerate() {
        if has_between_contours && order > 0 {
            writeln!(out, "{between_contours}")?;
        }
        writeln!(
            out,
            "\n(Spot mark: instance {}; contour {})",
            mark.instance,
            project.contour_number(mark.instance, mark.contour),
        )?;
        let p = mark.point + origin;
        writeln!(
            out,
            "G0 X{} Y{} (Move to spot mark)",
            number(p.x),
            number(p.y)
        )?;
        if let Some(z) = &pierce_z {
            writeln!(out, "G0 Z{z} (Spot mark height)")?;
        }
        writeln!(out, "{torch_on}")?;
        writeln!(
            out,
            "G4 P{} (Spot mark dwell, seconds)",
            number(project.spot_mark_dwell)
        )?;
        writeln!(out, "{torch_off}")?;
    }
    // GRBL always interprets I/J relative to the arc start.
    for (order, c) in plan.cuts.iter().enumerate() {
        if has_between_contours && (order > 0 || !plan.spot_marks.is_empty()) {
            writeln!(out, "{between_contours}")?;
        }
        writeln!(
            out,
            "\n(Cut {}: {}; instance {}; contour {}; containment depth {})",
            order + 1,
            comment(&c.name),
            c.instance,
            project.contour_number(c.instance, c.contour),
            c.depth
        )?;
        let p = c.pierce + origin;
        writeln!(
            out,
            "G0 X{} Y{} (Move to pierce point)",
            number(p.x),
            number(p.y)
        )?;
        if let Some(z) = &pierce_z {
            writeln!(out, "G0 Z{z} (Pierce height)")?;
        }
        writeln!(out, "{torch_on}")?;
        if pierce_delay > 0. {
            writeln!(out, "G4 P{} (Pierce dwell, seconds)", number(pierce_delay))?;
        }
        let probe = probe_step
            .as_ref()
            .filter(|_| probe_path_on_stock(project, c));
        if let Some(step) = probe {
            writeln!(out, "(PW_PROBE_CONTOUR STEP_MM={step})")?;
        }
        let vs = &c.path.vertices;
        let start = vs[0].p + origin;
        if c.pierce.distance(vs[0].p) > EPS {
            writeln!(
                out,
                "G1 X{} Y{}{lead_z} F{} (Lead in)",
                number(start.x),
                number(start.y),
                number(feed)
            )?;
        } else if let Some(z) = &cutting_z {
            writeln!(out, "G1 Z{z} F{} (Cutting height)", number(feed))?;
        } else {
            writeln!(out, "F{}", number(feed))?;
        }
        for j in 0..vs.len() {
            let a = vs[j];
            let b = vs[(j + 1) % vs.len()].p;
            let end = b + origin;
            if let Some((center, _, _)) = geometry::arc(a.p, b, a.bulge) {
                let ij = center - a.p;
                writeln!(
                    out,
                    "{} X{} Y{} I{} J{}",
                    if a.bulge > 0. { "G3" } else { "G2" },
                    number(end.x),
                    number(end.y),
                    number(ij.x),
                    number(ij.y)
                )?;
            } else {
                writeln!(out, "G1 X{} Y{}", number(end.x), number(end.y))?;
            }
        }
        if c.exit.distance(vs[0].p) > EPS {
            let p = c.exit + origin;
            writeln!(out, "G1 X{} Y{} (Lead out)", number(p.x), number(p.y))?;
        }
        if probe.is_some() {
            writeln!(out, "(PW_END_CONTOUR)")?;
        }
        writeln!(out, "{torch_off}")?;
    }
    writeln!(out, "\n{final_torch_off}\nM2 (End of job)")?;
    Ok(out)
}
