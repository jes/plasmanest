//! Configuration-space nesting. Hole-aware triangulation makes no-fit polygons
//! describe material, rather than treating a part's outer hull as solid.
use crate::{
    geometry::{self, CURVE_TOL, P},
    model::{Instance, Project},
};
use geo::{
    Area, BooleanOps, Buffer, ConvexHull, CoordsIter, MultiPoint, MultiPolygon, Polygon, Simplify,
    TriangulateEarcut,
};
use std::{
    collections::HashMap,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::Sender,
    },
    time::{Duration, Instant},
};

#[derive(Clone, Debug)]
pub struct Progress {
    pub attempt: usize,
    pub placed: usize,
    pub total: usize,
    pub area: f64,
    pub width: f64,
    pub height: f64,
    pub utilization: f64,
    pub elapsed: f64,
    pub fraction: f32,
    pub phase: String,
}
#[derive(Clone, Debug)]
pub struct NestResult {
    pub instances: Vec<Instance>,
    pub attempts: usize,
    pub placed: usize,
    pub total: usize,
    pub area: f64,
    pub width: f64,
    pub height: f64,
    pub material_area: f64,
    pub cancelled: bool,
}
#[derive(Clone)]
struct Shape {
    pub geometry: MultiPolygon,
    pub proxy: MultiPolygon,
    pub convex: Vec<Polygon>,
    pub min: P,
    pub max: P,
}
#[derive(Clone)]
struct Placed {
    pub instance: Instance,
    pub shape: Shape,
}

fn vertices(m: &MultiPolygon) -> usize {
    m.coords_count()
}
fn conservative(m: &MultiPolygon, tolerance: f64, minimum_area: f64) -> MultiPolygon {
    let mut filled = m.clone();
    for p in &mut filled.0 {
        *p = Polygon::new(
            p.exterior().clone(),
            p.interiors()
                .iter()
                .filter(|r| {
                    Polygon::new((*r).clone(), vec![]).unsigned_area() + 1e-8 >= minimum_area
                })
                .cloned()
                .collect(),
        );
    }
    use geo::algorithm::buffer::{BufferStyle, LineJoin};
    let simplified = filled.simplify(tolerance * 0.45);
    let expanded = simplified
        .buffer_with_style(BufferStyle::new(tolerance * 0.5).line_join(LineJoin::Miter(0.1)));
    if vertices(&expanded) < vertices(&filled)
        && filled.difference(&expanded).unsigned_area() < 1e-8
    {
        return expanded;
    }
    let enclosing = filled.union(&simplified);
    if vertices(&enclosing) < vertices(&filled) {
        enclosing
    } else {
        filled
    }
}

fn convex_parts(m: &MultiPolygon) -> Vec<Polygon> {
    let mut parts = Vec::new();
    for p in &m.0 {
        let hull = p.convex_hull();
        if p.interiors().is_empty() && (hull.unsigned_area() - p.unsigned_area()).abs() < 1e-7 {
            parts.push(hull);
            continue;
        }
        parts.extend(p.earcut_triangles().iter().map(|t| t.to_polygon()));
    }
    // Only adjacent pieces can be merged; searching every pair was cubic
    // on mesh outlines and could overrun the entire search time budget.
    for _ in 0..8 {
        let mut edges = HashMap::new();
        let mut pairs = Vec::new();
        for (index, p) in parts.iter().enumerate() {
            for edge in p.exterior().0.windows(2) {
                let a = (
                    (edge[0].x * 1e6).round() as i64,
                    (edge[0].y * 1e6).round() as i64,
                );
                let b = (
                    (edge[1].x * 1e6).round() as i64,
                    (edge[1].y * 1e6).round() as i64,
                );
                let key = if a < b { (a, b) } else { (b, a) };
                if let Some(other) = edges.insert(key, index) {
                    pairs.push((other, index));
                }
            }
        }
        let mut removed = vec![false; parts.len()];
        let mut merged = false;
        for (a, b) in pairs {
            if removed[a] || removed[b] {
                continue;
            }
            let hull = MultiPolygon::new(vec![parts[a].clone(), parts[b].clone()]).convex_hull();
            let sum = parts[a].unsigned_area() + parts[b].unsigned_area();
            if (hull.unsigned_area() - sum).abs() < 1e-7 {
                parts[a] = hull;
                removed[b] = true;
                merged = true;
            }
        }
        if !merged {
            break;
        }
        parts = parts
            .into_iter()
            .enumerate()
            .filter_map(|(i, p)| (!removed[i]).then_some(p))
            .collect();
    }
    parts
}

fn no_fit(a: &[Polygon], b: &[Polygon], cancel: &AtomicBool, deadline: Instant) -> MultiPolygon {
    // A conservative hull is a bounded-cost fallback for unusually complex
    // pairs. It may miss an interlocking fit but cannot introduce a collision.
    if a.len().saturating_mul(b.len()) > 4096 {
        let ah = MultiPolygon::new(a.to_vec()).convex_hull();
        let bh = MultiPolygon::new(b.to_vec()).convex_hull();
        return no_fit(&[ah], &[bh], cancel, deadline);
    }
    let mut sums = Vec::new();
    for p in a {
        for q in b {
            if cancel.load(Ordering::Relaxed) || Instant::now() > deadline {
                return MultiPolygon::empty();
            }
            let points: Vec<_> = p
                .exterior()
                .0
                .iter()
                .flat_map(|a| {
                    q.exterior()
                        .0
                        .iter()
                        .map(move |b| geo::Point::new(a.x - b.x, a.y - b.y))
                })
                .collect();
            let hull = MultiPoint::new(points).convex_hull();
            sums.push(hull);
        }
    }
    geo::algorithm::bool_ops::unary_union(sums.iter())
}
fn envelope(placed: &[Placed], candidate: Option<(&Shape, P)>) -> (f64, f64, f64) {
    let mut x: f64 = 0.;
    let mut y: f64 = 0.;
    for p in placed {
        x = x.max(p.shape.max.x + p.instance.position.x);
        y = y.max(p.shape.max.y + p.instance.position.y);
    }
    if let Some((s, p)) = candidate {
        x = x.max(s.max.x + p.x);
        y = y.max(s.max.y + p.y);
    }
    (x * y, x, y)
}
fn placement_score(placed: &[Placed], shape: &Shape, p: P, project: &Project) -> f64 {
    let (area, x, y) = envelope(placed, Some((shape, p)));
    let remaining =
        ((project.width - x) * project.height).max((project.height - y) * project.width);
    // Minimise used envelope, with a secondary preference for a large intact strip.
    area * 1.0 - remaining * 0.08 + (x + y) * 0.001
}
type ShapeKey = (u64, i32, bool);
type NfpKey = (ShapeKey, ShapeKey);

fn seed_layout(
    project: &Project,
    active: &[Instance],
    base: &HashMap<u64, MultiPolygon>,
    edge: f64,
    gap: f64,
    cancel: &AtomicBool,
) -> Vec<Instance> {
    use geo::MapCoords;
    let mut order = active.to_vec();
    order.sort_by(|a, b| {
        let (am, ax) = geometry::bounds(&base[&a.id]);
        let (bm, bx) = geometry::bounds(&base[&b.id]);
        (bx.y - bm.y).total_cmp(&(ax.y - am.y))
    });
    let mut boxes: Vec<(P, P)> = Vec::new();
    let mut result = Vec::new();
    for mut i in order {
        let mut best_position = None;
        let mut score = f64::INFINITY;
        for angle in [i.angle, 0., 90., 180., 270.] {
            if cancel.load(Ordering::Relaxed) {
                break;
            }
            let shape = base[&i.id].map_coords(|p| P::from(p).rotate(angle.to_radians()).into());
            let (min, max) = geometry::bounds(&shape);
            let size = max - min;
            let mut xs = vec![edge];
            let mut ys = vec![edge];
            for (_, b) in &boxes {
                xs.push(b.x + gap);
                ys.push(b.y + gap);
            }
            for k in &project.keepouts {
                xs.push(k.max.x + gap);
                ys.push(k.max.y + gap);
            }
            for x in &xs {
                for y in &ys {
                    let a = P::new(*x, *y);
                    let b = a + size;
                    if b.x > project.width - edge || b.y > project.height - edge {
                        continue;
                    }
                    if boxes.iter().any(|(c, d)| {
                        a.x < d.x + gap - EPSILON
                            && b.x > c.x - gap + EPSILON
                            && a.y < d.y + gap - EPSILON
                            && b.y > c.y - gap + EPSILON
                    }) {
                        continue;
                    }
                    if project
                        .keepouts
                        .iter()
                        .any(|k| a.x < k.max.x && b.x > k.min.x && a.y < k.max.y && b.y > k.min.y)
                    {
                        continue;
                    }
                    let extent = boxes
                        .iter()
                        .fold(b, |p, (_, q)| P::new(p.x.max(q.x), p.y.max(q.y)));
                    let value = extent.x * extent.y
                        - 0.08
                            * ((project.width - extent.x) * project.height)
                                .max((project.height - extent.y) * project.width);
                    if value < score {
                        score = value;
                        best_position = Some((a - min, angle, a, b));
                    }
                }
            }
        }
        if let Some((position, angle, a, b)) = best_position {
            i.position = position;
            i.angle = angle;
            i.enabled = true;
            i.auto_excluded = false;
            boxes.push((a, b));
        } else {
            i.enabled = false;
            i.auto_excluded = true;
        }
        result.push(i);
    }
    result
}
const EPSILON: f64 = 1e-6;
fn store_best(project: &Project, mut result: Vec<Instance>, best: &mut NestResult) {
    let placed = result.iter().filter(|i| i.enabled).count();
    let mut max = P::default();
    let mut material_area = 0.;
    for i in result.iter().filter(|i| i.enabled) {
        let shape = project.shape(i);
        material_area += shape.unsigned_area();
        let (_, b) = geometry::bounds(&shape);
        max.x = max.x.max(b.x);
        max.y = max.y.max(b.y);
    }
    let area = max.x * max.y;
    if placed < best.placed || (placed == best.placed && area >= best.area) {
        return;
    }
    let mut y = project.margin;
    for i in result.iter_mut().filter(|i| !i.enabled) {
        let (a, b) = geometry::bounds(&project.shape(i));
        i.position = i.position + P::new(project.width + 20. - a.x, y - a.y);
        i.auto_excluded = true;
        y += b.y - a.y + 10.;
    }
    result.extend(
        project
            .instances
            .iter()
            .filter(|i| !i.enabled && !i.auto_excluded)
            .cloned(),
    );
    result.sort_by_key(|i| {
        project
            .instances
            .iter()
            .position(|o| o.id == i.id)
            .unwrap_or(usize::MAX)
    });
    best.instances = result;
    best.placed = placed;
    best.area = area;
    best.width = max.x;
    best.height = max.y;
    best.material_area = material_area;
}
fn report(
    tx: &Option<Sender<Progress>>,
    started: Instant,
    seconds: f64,
    best: &NestResult,
    attempt: usize,
    phase: String,
) {
    if let Some(tx) = tx {
        let elapsed = started.elapsed().as_secs_f64();
        let _ = tx.send(Progress {
            attempt,
            placed: best.placed,
            total: best.total,
            area: best.area,
            width: best.width,
            height: best.height,
            utilization: if best.area > 0. && best.area.is_finite() {
                best.material_area / best.area * 100.
            } else {
                0.
            },
            elapsed,
            fraction: (elapsed / seconds.max(0.1)).clamp(0., 1.) as f32,
            phase,
        });
    }
}

pub fn nest(
    project: &Project,
    seconds: f64,
    cancel: Arc<AtomicBool>,
    progress: Option<Sender<Progress>>,
) -> NestResult {
    let started = Instant::now();
    let deadline = started + Duration::from_secs_f64(seconds.clamp(0.1, 600.));
    let active: Vec<_> = project
        .instances
        .iter()
        .filter(|i| i.enabled || i.auto_excluded)
        .cloned()
        .collect();
    let total = active.len();
    let mut best = NestResult {
        instances: project.instances.clone(),
        attempts: 0,
        placed: 0,
        total,
        area: f64::INFINITY,
        width: 0.,
        height: 0.,
        material_area: 0.,
        cancelled: false,
    };
    if project.validate().is_err()
        || total == 0
        || project.margin * 2. >= project.width.min(project.height)
    {
        return best;
    }
    let minimum = active
        .iter()
        .map(|i| project.shape(i).unsigned_area())
        .fold(f64::INFINITY, f64::min);
    let largest_lead = project
        .definitions
        .iter()
        .flat_map(|d| d.overrides.values())
        .flat_map(|o| [o.lead_in, o.lead_out])
        .flatten()
        .fold(
            project
                .lead_in
                .unwrap_or(0.)
                .max(project.lead_out.unwrap_or(0.)),
            f64::max,
        );
    let gap = project
        .margin
        .max(project.material.kerf.unwrap_or(0.) * 2. + largest_lead)
        + CURVE_TOL * 4.;
    let edge = project
        .margin
        .max(project.material.kerf.unwrap_or(0.) + largest_lead)
        + CURVE_TOL * 2.;
    let mut shape_cache: HashMap<ShapeKey, Shape> = HashMap::new();
    let mut nfp_cache: HashMap<NfpKey, MultiPolygon> = HashMap::new();
    let mut base = HashMap::new();
    let mut areas = HashMap::new();
    for instance in &active {
        let mut i = instance.clone();
        i.position = P::default();
        i.angle = 0.;
        let shape = project.shape(&i);
        areas.insert(i.id, shape.unsigned_area());
        base.insert(i.id, shape);
    }
    // First produce a usable layout for the whole job, before spending time
    // refining orientations or computing expensive no-fit polygons.
    let seed = seed_layout(project, &active, &base, edge, gap, &cancel);
    store_best(project, seed, &mut best);
    let mut attempt = 0usize;
    report(
        &progress,
        started,
        seconds,
        &best,
        0,
        "Initial layout complete".into(),
    );

    let mut random = 0x9e3779b97f4a7c15u64;
    while Instant::now() < deadline && !cancel.load(Ordering::Relaxed) {
        let mut order = active.clone();
        order.sort_by(|a, b| areas[&b.id].total_cmp(&areas[&a.id]));
        if attempt > 0 {
            for j in (1..order.len()).rev() {
                random ^= random << 13;
                random ^= random >> 7;
                random ^= random << 17;
                let k = (random as usize) % (j + 1);
                if !attempt.is_multiple_of(3) || j < order.len() / 2 {
                    order.swap(j, k);
                }
            }
        }
        let fine = attempt % 3 == 2;
        let mut placed: Vec<Placed> = Vec::new();
        let mut unplaced = Vec::new();
        for mut instance in order {
            if cancel.load(Ordering::Relaxed) || Instant::now() > deadline {
                instance.enabled = false;
                instance.auto_excluded = true;
                unplaced.push(instance);
                continue;
            }
            let part_started = Instant::now();
            let remaining = total.saturating_sub(placed.len() + unplaced.len()).max(1);
            let part_budget = deadline
                .saturating_duration_since(part_started)
                .div_f64(remaining as f64);
            report(
                &progress,
                started,
                seconds,
                &best,
                attempt,
                format!("Trying {}", project.definition(instance.definition).name),
            );
            let d = project.definition(instance.definition);
            let mut angles = vec![instance.angle, 0., 90., 180., 270.];
            if attempt > 0 {
                let offset = (attempt as f64 * 13.750987).rem_euclid(90.);
                for angle in [0., 90., 180., 270.] {
                    angles.push(angle + offset);
                }
                let mut edges: Vec<_> = d
                    .contours
                    .iter()
                    .flat_map(|c| {
                        c.vertices
                            .iter()
                            .zip(c.vertices.iter().cycle().skip(1))
                            .take(c.vertices.len())
                    })
                    .filter(|(a, _)| a.bulge.abs() < 1e-9)
                    .map(|(a, b)| {
                        let v = b.p - a.p;
                        (
                            v.norm(),
                            (-(v.y.atan2(if d.mirror { -v.x } else { v.x }).to_degrees()
                                + d.rotation))
                                .rem_euclid(180.),
                        )
                    })
                    .collect();
                edges.sort_by(|a, b| b.0.total_cmp(&a.0));
                for (_, angle) in edges {
                    if !angles.iter().any(|a| (*a - angle).abs() < 2.) {
                        angles.push(angle);
                    }
                    if angles.len() >= 12 {
                        break;
                    }
                }
            }
            let mut unique: Vec<f64> = Vec::new();
            for angle in angles {
                if !unique.iter().any(|a| (*a - angle).abs() < 0.01) {
                    unique.push(angle);
                }
            }
            let angles = unique;
            let part_deadline = (part_started + part_budget).min(deadline);
            let mut best_place = None;
            let mut best_score = f64::INFINITY;
            for angle in angles {
                if cancel.load(Ordering::Relaxed) || Instant::now() > part_deadline {
                    break;
                }
                let key = (instance.definition, (angle * 1000.).round() as i32, fine);
                let shape = shape_cache
                    .entry(key)
                    .or_insert_with(|| {
                        use geo::MapCoords;
                        let geometry = base[&instance.id].map_coords(|p| {
                            let q = P::from(p).rotate(angle.to_radians());
                            q.into()
                        });
                        let proxy = conservative(&geometry, if fine { 0.01 } else { 0.1 }, minimum)
                            .buffer(gap / 2.);
                        let convex = convex_parts(&proxy);
                        let (min, max) = geometry::bounds(&geometry);
                        Shape {
                            geometry,
                            proxy,
                            convex,
                            min,
                            max,
                        }
                    })
                    .clone();
                if shape.geometry.0.is_empty() {
                    continue;
                }
                let min = P::new(edge - shape.min.x, edge - shape.min.y);
                let max = P::new(
                    project.width - edge - shape.max.x,
                    project.height - edge - shape.max.y,
                );
                if min.x > max.x || min.y > max.y {
                    continue;
                }
                let allowed = MultiPolygon::new(vec![geometry::rectangle(min, max)]);
                let mut forbidden = Vec::new();
                for obstacle in &placed {
                    let other = (
                        obstacle.instance.definition,
                        (obstacle.instance.angle * 1000.).round() as i32,
                        fine,
                    );
                    let cachekey = (other, key);
                    let nfp = if let Some(cached) = nfp_cache.get(&cachekey) {
                        cached.clone()
                    } else {
                        let nfp = no_fit(
                            &obstacle.shape.convex,
                            &shape.convex,
                            &cancel,
                            part_deadline,
                        );
                        if cancel.load(Ordering::Relaxed) || Instant::now() > part_deadline {
                            break;
                        }
                        nfp_cache.insert(cachekey, nfp.clone());
                        nfp
                    };
                    forbidden.push(geometry::translated(&nfp, obstacle.instance.position));
                }
                if cancel.load(Ordering::Relaxed) || Instant::now() > part_deadline {
                    break;
                }
                for keepout in &project.keepouts {
                    let p = geometry::rectangle(keepout.min, keepout.max);
                    forbidden.push(no_fit(&[p], &shape.convex, &cancel, part_deadline));
                }
                if cancel.load(Ordering::Relaxed) || Instant::now() > part_deadline {
                    break;
                }
                let blocked = geo::algorithm::bool_ops::unary_union(forbidden.iter());
                let free = allowed.difference(&blocked);
                let mut candidates: Vec<P> = free.coords_iter().map(Into::into).collect();
                // Add sheet corners explicitly, including the exact-fit case
                // where feasible positions collapse to a line or a point.
                candidates.extend([min, P::new(max.x, min.y), max, P::new(min.x, max.y)]);
                for p in candidates {
                    let candidate = geometry::translated(&shape.proxy, p);
                    if placed.iter().any(|o| {
                        candidate
                            .intersection(&geometry::translated(
                                &o.shape.proxy,
                                o.instance.position,
                            ))
                            .unsigned_area()
                            > 1e-6
                    }) {
                        continue;
                    }
                    if project.keepouts.iter().any(|k| {
                        candidate
                            .intersection(&MultiPolygon::new(vec![geometry::rectangle(
                                k.min, k.max,
                            )]))
                            .unsigned_area()
                            > 1e-6
                    }) {
                        continue;
                    }
                    let score = placement_score(&placed, &shape, p, project);
                    if score < best_score {
                        best_score = score;
                        best_place = Some((angle, p, shape.clone()));
                    }
                }
            }
            if let Some((angle, position, shape)) = best_place {
                instance.position = position;
                instance.angle = angle;
                instance.enabled = true;
                instance.auto_excluded = false;
                placed.push(Placed { instance, shape });
            } else {
                instance.enabled = false;
                instance.auto_excluded = true;
                unplaced.push(instance);
            }
        }
        let mut result: Vec<_> = placed.into_iter().map(|p| p.instance).collect();
        result.extend(unplaced);
        store_best(project, result, &mut best);
        attempt += 1;
        best.attempts = attempt;
        report(
            &progress,
            started,
            seconds,
            &best,
            attempt,
            "Improving compactness".into(),
        );
        // Prevent unbounded cache growth during a long run with many rotations.
        if nfp_cache.len() > 5000 {
            nfp_cache.clear();
        }
        if total == 1 && attempt >= 3 {
            break;
        }
    }
    best.cancelled = cancel.load(Ordering::Relaxed);
    best
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn nesting_simplification_encloses_material_and_only_discards_unusable_holes() {
        let outer = geometry::rectangle(P::default(), P::new(100., 100.));
        let hole = geometry::rectangle(P::new(40., 40.), P::new(60., 60.));
        let original = MultiPolygon::new(vec![Polygon::new(
            outer.exterior().clone(),
            vec![hole.exterior().clone()],
        )]);
        let retained = conservative(&original, 0.1, 100.);
        assert!(original.difference(&retained).unsigned_area() < 1e-7);
        assert!(!geometry::point_inside(&retained, P::new(50., 50.)));
        let filled = conservative(&original, 0.1, 500.);
        assert!(geometry::point_inside(&filled, P::new(50., 50.)));
        assert!(original.difference(&filled).unsigned_area() < 1e-7);
    }
}
