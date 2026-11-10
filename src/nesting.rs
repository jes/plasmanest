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
}
#[derive(Clone, Debug)]
pub struct NestResult {
    pub instances: Vec<Instance>,
    pub attempts: usize,
    pub placed: usize,
    pub total: usize,
    pub area: f64,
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
    let simplified = filled.simplify(tolerance / 2.);
    let enclosing = filled.union(&simplified);
    let hull = filled.convex_hull();
    let hull_multi = MultiPolygon::new(vec![hull]);
    let candidate = if hull_multi
        .difference(&filled.buffer(tolerance))
        .unsigned_area()
        < 1e-8
    {
        hull_multi
    } else {
        enclosing
    };
    if vertices(&candidate) < vertices(&filled)
        && filled.difference(&candidate).unsigned_area() < 1e-8
    {
        candidate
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
    // Merge adjacent triangles when their union is convex. Fewer pieces make
    // configuration-space construction much cheaper for complex silhouettes.
    if parts.len() < 400 {
        let mut changed = true;
        while changed {
            changed = false;
            'outer: for a in 0..parts.len() {
                for b in 0..a {
                    let sum = parts[a].unsigned_area() + parts[b].unsigned_area();
                    let hull =
                        MultiPolygon::new(vec![parts[a].clone(), parts[b].clone()]).convex_hull();
                    if (hull.unsigned_area() - sum).abs() < 1e-7 {
                        parts[b] = hull;
                        parts.swap_remove(a);
                        changed = true;
                        break 'outer;
                    }
                }
            }
        }
    }
    parts
}
fn no_fit(a: &[Polygon], b: &[Polygon], cancel: &AtomicBool, deadline: Instant) -> MultiPolygon {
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
        .fold(project.lead_in.max(project.lead_out), f64::max);
    let gap = project
        .margin
        .max(project.material.kerf * 2. + largest_lead)
        + CURVE_TOL * 4.;
    let edge = project.margin.max(project.material.kerf + largest_lead) + CURVE_TOL * 2.;
    let mut shape_cache: HashMap<ShapeKey, Shape> = HashMap::new();
    let mut nfp_cache: HashMap<NfpKey, MultiPolygon> = HashMap::new();
    let mut attempt = 0usize;
    let mut random = 0x9e3779b97f4a7c15u64;
    while Instant::now() < deadline && !cancel.load(Ordering::Relaxed) {
        let mut order = active.clone();
        order.sort_by(|a, b| {
            project
                .shape(b)
                .unsigned_area()
                .total_cmp(&project.shape(a).unsigned_area())
        });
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
                unplaced.push(instance);
                continue;
            }
            let mut angles = vec![0., 90., 180., 270., instance.angle];
            // Also align actual edges with the sheet. This includes arbitrary
            // orientations from the source without restricting the UI to a grid.
            let d = project.definition(instance.definition);
            for c in &d.contours {
                for (a, b) in c
                    .vertices
                    .iter()
                    .zip(c.vertices.iter().cycle().skip(1))
                    .take(c.vertices.len())
                {
                    if a.bulge.abs() < 1e-9 {
                        let v = b.p - a.p;
                        let base = -(v.y.atan2(if d.mirror { -v.x } else { v.x }).to_degrees()
                            + d.rotation);
                        angles.push(base.rem_euclid(360.));
                        angles.push((base + 90.).rem_euclid(360.));
                    }
                }
            }
            if attempt > 0 {
                let step = if fine { 5.0 } else { 15.0 };
                let offset = (attempt as f64 * 2.399963229728653).rem_euclid(step);
                for n in 0..(360.0 / step) as usize {
                    angles.push(n as f64 * step + offset);
                }
            }
            angles.sort_by(f64::total_cmp);
            angles.dedup_by(|a, b| (*a - *b).abs() < 0.01);
            let mut best_place = None;
            let mut best_score = f64::INFINITY;
            for angle in angles {
                if cancel.load(Ordering::Relaxed) || Instant::now() > deadline {
                    break;
                }
                let key = (instance.definition, (angle * 1000.).round() as i32, fine);
                let shape = shape_cache
                    .entry(key)
                    .or_insert_with(|| {
                        let mut normalized = instance.clone();
                        normalized.position = P::default();
                        normalized.angle = angle;
                        let geometry = project.shape(&normalized);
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
                        let nfp = no_fit(&obstacle.shape.convex, &shape.convex, &cancel, deadline);
                        if cancel.load(Ordering::Relaxed) || Instant::now() > deadline {
                            break;
                        }
                        nfp_cache.insert(cachekey, nfp.clone());
                        nfp
                    };
                    forbidden.push(geometry::translated(&nfp, obstacle.instance.position));
                }
                if cancel.load(Ordering::Relaxed) || Instant::now() > deadline {
                    break;
                }
                for keepout in &project.keepouts {
                    let p = geometry::rectangle(keepout.min, keepout.max);
                    forbidden.push(no_fit(&[p], &shape.convex, &cancel, deadline));
                }
                if cancel.load(Ordering::Relaxed) || Instant::now() > deadline {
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
                unplaced.push(instance);
            }
        }
        let (area, _, _) = envelope(&placed, None);
        if placed.len() > best.placed || (placed.len() == best.placed && area < best.area) {
            let mut result: Vec<_> = project
                .instances
                .iter()
                .filter(|i| !i.enabled && !i.auto_excluded)
                .cloned()
                .collect();
            result.extend(placed.iter().map(|p| p.instance.clone()));
            let mut y = project.margin;
            for mut i in unplaced {
                let (a, b) = geometry::bounds(&project.shape(&i));
                let size = b - a;
                i.position = i.position + P::new(project.width + 20. - a.x, y - a.y);
                i.enabled = false;
                i.auto_excluded = true;
                y += size.y + 10.;
                result.push(i);
            }
            // Maintain stable list ordering even though placement order changes.
            result.sort_by_key(|i| {
                project
                    .instances
                    .iter()
                    .position(|o| o.id == i.id)
                    .unwrap_or(usize::MAX)
            });
            best.instances = result;
            best.placed = placed.len();
            best.area = area;
        }
        attempt += 1;
        best.attempts = attempt;
        if let Some(tx) = &progress {
            let _ = tx.send(Progress {
                attempt,
                placed: best.placed,
                total,
                area: best.area,
            });
        }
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
