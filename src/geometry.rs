//! Millimetre geometry. Analytic circular arcs remain separate from collision meshes.
use geo::{
    Area, BooleanOps, BoundingRect, Contains, Coord, LineString, MultiPolygon, Point, Polygon,
};
use serde::{Deserialize, Serialize};
use std::{
    f64::consts::PI,
    ops::{Add, Mul, Sub},
};

pub const CURVE_TOL: f64 = 0.01;
pub const EPS: f64 = 1e-7;

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct P {
    pub x: f64,
    pub y: f64,
}
impl P {
    pub fn new(x: f64, y: f64) -> Self {
        Self { x, y }
    }
    pub fn norm(self) -> f64 {
        self.x.hypot(self.y)
    }
    pub fn distance(self, rhs: Self) -> f64 {
        (self - rhs).norm()
    }
    pub fn perp(self) -> Self {
        Self::new(-self.y, self.x)
    }
    pub fn unit(self) -> Self {
        self * (1.0 / self.norm().max(EPS))
    }
    pub fn rotate(self, radians: f64) -> Self {
        let (s, c) = radians.sin_cos();
        Self::new(c * self.x - s * self.y, s * self.x + c * self.y)
    }
    pub fn finite(self) -> bool {
        self.x.is_finite() && self.y.is_finite()
    }
}
impl Add for P {
    type Output = Self;
    fn add(self, b: Self) -> Self {
        Self::new(self.x + b.x, self.y + b.y)
    }
}
impl Sub for P {
    type Output = Self;
    fn sub(self, b: Self) -> Self {
        Self::new(self.x - b.x, self.y - b.y)
    }
}
impl Mul<f64> for P {
    type Output = Self;
    fn mul(self, b: f64) -> Self {
        Self::new(self.x * b, self.y * b)
    }
}
impl From<P> for Coord {
    fn from(p: P) -> Self {
        Coord { x: p.x, y: p.y }
    }
}
impl From<Coord> for P {
    fn from(p: Coord) -> Self {
        Self::new(p.x, p.y)
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct Vertex {
    pub p: P,
    pub bulge: f64,
}
impl Vertex {
    pub fn new(p: P, bulge: f64) -> Self {
        Self { p, bulge }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Contour {
    pub vertices: Vec<Vertex>,
    pub closed: bool,
}
impl Contour {
    pub fn polygon(points: impl IntoIterator<Item = P>) -> Self {
        Self {
            vertices: points.into_iter().map(|p| Vertex::new(p, 0.0)).collect(),
            closed: true,
        }
    }
    pub fn circle(center: P, radius: f64) -> Self {
        Self {
            vertices: vec![
                Vertex::new(center + P::new(radius, 0.0), 1.0),
                Vertex::new(center - P::new(radius, 0.0), 1.0),
            ],
            closed: true,
        }
    }
    pub fn samples(&self, tolerance: f64) -> Vec<P> {
        let mut out = Vec::new();
        for (i, v) in self.vertices.iter().enumerate() {
            out.push(v.p);
            if i + 1 == self.vertices.len() && !self.closed {
                break;
            }
            let next = self.vertices[(i + 1) % self.vertices.len()].p;
            if let Some((center, r, delta)) = arc(v.p, next, v.bulge) {
                let step = (2.0 * (1.0 - tolerance.min(r) / r).clamp(-1.0, 1.0).acos()).max(0.0001);
                let count = (delta.abs() / step).ceil().clamp(1.0, 100_000.0) as usize;
                let a = (v.p.y - center.y).atan2(v.p.x - center.x);
                for j in 1..count {
                    let t = a + delta * j as f64 / count as f64;
                    out.push(center + P::new(t.cos() * r, t.sin() * r));
                }
            }
        }
        out
    }
    pub fn polygon_geo(&self) -> Polygon {
        let mut p: Vec<Coord> = self
            .samples(CURVE_TOL)
            .into_iter()
            .map(Into::into)
            .collect();
        if let Some(first) = p.first().copied() {
            p.push(first);
        }
        Polygon::new(LineString::new(p), vec![])
    }
    pub fn area(&self) -> f64 {
        self.polygon_geo().signed_area()
    }
    /// Length-weighted centroid of the nominal perimeter, including circular arcs.
    pub fn perimeter_centroid(&self) -> Option<P> {
        let origin = self.vertices.first()?.p;
        let mut length = 0.;
        let mut moment = P::default();
        let edges = self.vertices.len() - usize::from(!self.closed);
        for (i, v) in self.vertices.iter().take(edges).enumerate() {
            let next = self.vertices[(i + 1) % self.vertices.len()].p;
            let a = v.p - origin;
            let b = next - origin;
            let (len, centroid) = if let Some((center, r, sweep)) = arc(a, b, v.bulge) {
                let half = sweep * 0.5;
                let mean_radius = (a - center).rotate(half) * (half.sin() / half);
                (r * sweep.abs(), center + mean_radius)
            } else {
                (a.distance(b), (a + b) * 0.5)
            };
            length += len;
            moment = moment + centroid * len;
        }
        let centroid = origin + moment * length.recip();
        (length > EPS && centroid.finite()).then_some(centroid)
    }
    pub fn reversed(&self) -> Self {
        let n = self.vertices.len();
        let vertices = (0..n)
            .map(|i| {
                let j = n - 1 - i;
                Vertex::new(self.vertices[j].p, -self.vertices[(j + n - 1) % n].bulge)
            })
            .collect();
        Self {
            vertices,
            closed: self.closed,
        }
    }
    pub fn transformed(&self, pivot: P, position: P, scale: f64, mirror: bool, angle: f64) -> Self {
        Self {
            vertices: self
                .vertices
                .iter()
                .map(|v| {
                    let mut p = (v.p - pivot) * scale;
                    if mirror {
                        p.x = -p.x;
                    }
                    Vertex::new(
                        p.rotate(angle.to_radians()) + position,
                        if mirror { -v.bulge } else { v.bulge },
                    )
                })
                .collect(),
            closed: self.closed,
        }
    }
    pub fn translated(&self, delta: P) -> Self {
        self.transformed(P::default(), delta, 1.0, false, 0.0)
    }
    pub fn transformed_xy(
        &self,
        pivot: P,
        position: P,
        scale: P,
        mirror: bool,
        angle: f64,
    ) -> Self {
        if scale.x == scale.y {
            return self.transformed(pivot, position, scale.x, mirror, angle);
        }
        // A nonuniformly scaled circle is an ellipse, not a circular arc.
        // Sample the original at a tolerance bounded in final millimetres;
        // keep source arcs untouched so resetting to uniform scale restores them.
        let points = self.samples(CURVE_TOL / scale.x.max(scale.y));
        Self {
            vertices: points
                .into_iter()
                .map(|p| {
                    let delta = p - pivot;
                    let x = delta.x * scale.x * if mirror { -1. } else { 1. };
                    Vertex::new(
                        P::new(x, delta.y * scale.y).rotate(angle.to_radians()) + position,
                        0.,
                    )
                })
                .collect(),
            closed: self.closed,
        }
    }
    pub fn nearest_vertex(&self, p: P) -> usize {
        self.vertices
            .iter()
            .enumerate()
            .min_by(|(_, a), (_, b)| a.p.distance(p).total_cmp(&b.p.distance(p)))
            .map_or(0, |(i, _)| i)
    }
}

pub fn arc(a: P, b: P, bulge: f64) -> Option<(P, f64, f64)> {
    if bulge.abs() < EPS || a.distance(b) < EPS {
        return None;
    }
    let center = (a + b) * 0.5 + (b - a).perp() * ((1.0 - bulge * bulge) / (4.0 * bulge));
    Some((center, a.distance(center), 4.0 * bulge.atan()))
}

pub fn material(contours: &[Contour]) -> MultiPolygon {
    let mut result = MultiPolygon::empty();
    for c in contours
        .iter()
        .filter(|c| c.closed && c.vertices.len() >= 2)
    {
        let polygon = c.polygon_geo();
        if polygon.unsigned_area() > EPS {
            result = result.xor(&MultiPolygon::new(vec![polygon]));
        }
    }
    result
}
pub fn from_material(m: &MultiPolygon) -> Vec<Contour> {
    let mut out = Vec::new();
    for p in &m.0 {
        for ring in std::iter::once(p.exterior()).chain(p.interiors()) {
            let mut points: Vec<P> = ring.0.iter().copied().map(Into::into).collect();
            if points.len() > 1 && points.first() == points.last() {
                points.pop();
            }
            out.push(Contour::polygon(points));
        }
    }
    out
}
pub fn bounds(m: &MultiPolygon) -> (P, P) {
    m.bounding_rect()
        .map(|r| (r.min().into(), r.max().into()))
        .unwrap_or_default()
}
pub fn rectangle(a: P, b: P) -> Polygon {
    Polygon::new(
        LineString::new(vec![
            a.into(),
            P::new(b.x, a.y).into(),
            b.into(),
            P::new(a.x, b.y).into(),
            a.into(),
        ]),
        vec![],
    )
}
pub fn point_inside(m: &MultiPolygon, p: P) -> bool {
    m.contains(&Point::new(p.x, p.y))
}
pub fn contour_depths(contours: &[Contour]) -> Vec<usize> {
    let polys: Vec<_> = contours.iter().map(Contour::polygon_geo).collect();
    polys
        .iter()
        .enumerate()
        .map(|(i, p)| {
            polys
                .iter()
                .enumerate()
                .filter(|(j, q)| {
                    i != *j && q.unsigned_area() > p.unsigned_area() + EPS && q.contains(p)
                })
                .count()
        })
        .collect()
}
pub fn translated(m: &MultiPolygon, delta: P) -> MultiPolygon {
    use geo::MapCoords;
    m.map_coords(|p| Coord {
        x: p.x + delta.x,
        y: p.y + delta.y,
    })
}
pub fn segment_distance(p: P, a: P, b: P) -> f64 {
    let d = b - a;
    let t = ((p.x - a.x) * d.x + (p.y - a.y) * d.y) / (d.x * d.x + d.y * d.y).max(EPS * EPS);
    p.distance(a + d * t.clamp(0.0, 1.0))
}

/// Simplify straight runs with a non-accumulating distance bound. Keep the
/// start, its incident segments and all analytic arcs exactly as supplied.
pub fn simplify_cut(c: &Contour, tolerance: f64) -> Contour {
    use geo::{Area, Validation};
    let n = c.vertices.len();
    if tolerance <= 0. || !tolerance.is_finite() || n < 4 {
        return c.clone();
    }
    let mut keep = vec![false; n];
    for i in [0, 1, n - 1] {
        keep[i] = true;
    }
    for (i, v) in c.vertices.iter().enumerate() {
        if v.bulge != 0. && (c.closed || i + 1 < n) {
            // Also pin adjacent line endpoints, so no new chord is incident
            // on an arc and the arc's tangents remain unchanged.
            for offset in [-1_isize, 0, 1, 2] {
                let j = i as isize + offset;
                if c.closed {
                    keep[j.rem_euclid(n as isize) as usize] = true;
                } else if (0..n as isize).contains(&j) {
                    keep[j as usize] = true;
                }
            }
        }
    }
    let anchors: Vec<_> = (0..n).filter(|&i| keep[i]).collect();
    let mut stack: Vec<_> = anchors.windows(2).map(|w| (w[0], w[1])).collect();
    while let Some((a, b)) = stack.pop() {
        if b <= a + 1 {
            continue;
        }
        let (farthest, distance) = (a + 1..b)
            .map(|i| {
                (
                    i,
                    segment_distance(c.vertices[i].p, c.vertices[a].p, c.vertices[b].p),
                )
            })
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .unwrap();
        if distance > tolerance {
            keep[farthest] = true;
            stack.extend([(a, farthest), (farthest, b)]);
        }
    }
    let indices: Vec<_> = (0..n).filter(|&i| keep[i]).collect();
    if indices.len() == n {
        return c.clone();
    }
    let result = Contour {
        vertices: indices.iter().map(|&i| c.vertices[i]).collect(),
        closed: c.closed,
    };
    if c.closed {
        let original = c.polygon_geo();
        let polygon = result.polygon_geo();
        if !polygon.is_valid()
            || polygon.unsigned_area() < EPS
            || polygon.signed_area().signum() != original.signed_area().signum()
        {
            return c.clone();
        }
    }
    // Polygon validation samples arcs. Check new chords against the original
    // analytic arcs too, to catch intersections smaller than that sampling error.
    for edge in indices.windows(2).filter(|w| w[1] > w[0] + 1) {
        let a = c.vertices[edge[0]].p;
        let b = c.vertices[edge[1]].p;
        for (i, vertex) in c.vertices.iter().enumerate().filter(|(_, v)| v.bulge != 0.) {
            if !c.closed && i + 1 == n {
                continue;
            }
            let end = c.vertices[(i + 1) % n].p;
            let arc = Contour {
                vertices: vec![*vertex, Vertex::new(end, -vertex.bulge)],
                closed: true,
            };
            if lead_distance(a, b, &arc) <= EPS {
                return c.clone();
            }
        }
    }
    result
}
pub fn arc_length(a: P, b: P, bulge: f64) -> f64 {
    arc(a, b, bulge).map_or(a.distance(b), |(_, r, d)| r * d.abs())
}
pub fn full_turn() -> f64 {
    2.0 * PI
}

fn on_arc(a: P, b: P, bulge: f64, p: P) -> bool {
    let Some((center, _, delta)) = arc(a, b, bulge) else {
        return false;
    };
    let start = (a.y - center.y).atan2(a.x - center.x);
    let angle = (p.y - center.y).atan2(p.x - center.x);
    let travelled = if delta > 0. {
        (angle - start).rem_euclid(full_turn())
    } else {
        (start - angle).rem_euclid(full_turn())
    };
    travelled <= delta.abs() + 1e-8 || (travelled - full_turn()).abs() < 1e-8
}
fn point_arc_distance(p: P, a: P, b: P, bulge: f64) -> f64 {
    let Some((center, r, _)) = arc(a, b, bulge) else {
        return segment_distance(p, a, b);
    };
    let radial = center + (p - center).unit() * r;
    let endpoints = p.distance(a).min(p.distance(b));
    if on_arc(a, b, bulge, radial) {
        endpoints.min((p.distance(center) - r).abs())
    } else {
        endpoints
    }
}
/// Minimum distance from a straight lead segment to an analytic contour.
pub fn lead_distance(start: P, end: P, c: &Contour) -> f64 {
    use geo::{Distance, Euclidean, Line};
    let line = Line::new(Coord::from(start), Coord::from(end));
    let mut minimum = f64::INFINITY;
    for i in 0..c.vertices.len() {
        let a = c.vertices[i];
        let b = c.vertices[(i + 1) % c.vertices.len()].p;
        let Some((center, r, _)) = arc(a.p, b, a.bulge) else {
            minimum = minimum
                .min(Euclidean.distance(&line, &Line::new(Coord::from(a.p), Coord::from(b))));
            continue;
        };
        minimum = minimum
            .min(point_arc_distance(start, a.p, b, a.bulge))
            .min(point_arc_distance(end, a.p, b, a.bulge))
            .min(segment_distance(a.p, start, end))
            .min(segment_distance(b, start, end));
        let d = end - start;
        let len2 = d.x * d.x + d.y * d.y;
        if len2 < EPS * EPS {
            continue;
        }
        let t = ((center - start).x * d.x + (center - start).y * d.y) / len2;
        let foot = start + d * t;
        if (0.0..=1.0).contains(&t) {
            let normal = d.perp().unit();
            for sign in [-1., 1.] {
                let p = center + normal * (r * sign);
                if on_arc(a.p, b, a.bulge, p) {
                    minimum = minimum.min(p.distance(foot));
                }
            }
        }
        let q = start - center;
        let bb = 2. * (q.x * d.x + q.y * d.y);
        let cc = q.x * q.x + q.y * q.y - r * r;
        let disc = bb * bb - 4. * len2 * cc;
        if disc >= 0. {
            for t in [
                (-bb - disc.sqrt()) / (2. * len2),
                (-bb + disc.sqrt()) / (2. * len2),
            ] {
                if (0.0..=1.0).contains(&t) && on_arc(a.p, b, a.bulge, start + d * t) {
                    minimum = 0.;
                }
            }
        }
    }
    minimum
}
