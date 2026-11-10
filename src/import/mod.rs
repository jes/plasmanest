mod dxf;
mod meshes;
mod svg;
use crate::geometry::{Contour, P};
use anyhow::{Context, Result, bail, ensure};
use std::path::Path;

#[derive(Clone, Debug)]
pub struct Imported {
    pub contours: Vec<Contour>,
    pub projection: Option<usize>,
    pub unit_scale: f64,
    pub notes: Vec<String>,
}

pub fn load(path: &Path, projection: Option<usize>, unit_scale: Option<f64>) -> Result<Imported> {
    let size = std::fs::metadata(path)
        .with_context(|| format!("Open {}", path.display()))?
        .len();
    ensure!(size <= 200_000_000, "Input exceeds 200 MB");
    let ext = path
        .extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase();
    let mut result = match ext.as_str() {
        "stl" | "3mf" => meshes::load(path, projection, unit_scale),
        "svg" => svg::load(path, unit_scale),
        "dxf" => dxf::load(path, unit_scale),
        _ => bail!("Unsupported input: use STL, 3MF, DXF or SVG"),
    }
    .with_context(|| format!("Import {}", path.display()))?;
    for c in &mut result.contours {
        clean(c);
    }
    result.contours.retain(|c| c.vertices.len() >= 2);
    ensure!(!result.contours.is_empty(), "No usable contours in input");
    ensure!(
        result.contours.iter().all(|c| c
            .vertices
            .iter()
            .all(|v| v.p.finite() && v.bulge.is_finite())),
        "Nonfinite input coordinates"
    );
    Ok(result)
}

fn clean(c: &mut Contour) {
    // Only remove exact redundant line vertices. No gap closing or shape-changing repair.
    if c.vertices.len() > 2
        && c.vertices
            .first()
            .unwrap()
            .p
            .distance(c.vertices.last().unwrap().p)
            < 1e-8
    {
        c.vertices.pop();
        c.closed = true;
    }
    let mut changed = true;
    while changed && c.vertices.len() > 3 {
        changed = false;
        for i in 0..c.vertices.len() {
            if !c.closed && (i == 0 || i + 1 == c.vertices.len()) {
                continue;
            }
            let n = c.vertices.len();
            let a = c.vertices[(i + n - 1) % n];
            let b = c.vertices[i];
            let d = c.vertices[(i + 1) % n];
            if a.bulge == 0.0
                && b.bulge == 0.0
                && crate::geometry::segment_distance(b.p, a.p, d.p) < 1e-9
            {
                c.vertices.remove(i);
                changed = true;
                break;
            }
        }
    }
}

pub fn stitch(mut paths: Vec<Contour>) -> Vec<Contour> {
    let mut result = Vec::new();
    while let Some(mut c) = paths.pop() {
        if c.closed {
            result.push(c);
            continue;
        }
        loop {
            if c.vertices.len() < 2 {
                break;
            }
            let first = c.vertices[0].p;
            let last = c.vertices.last().unwrap().p;
            if first.distance(last) < 1e-7 {
                c.vertices.pop();
                c.closed = true;
                break;
            }
            let matches: Vec<_> = paths
                .iter()
                .enumerate()
                .filter_map(|(i, p)| {
                    if p.closed || p.vertices.is_empty() {
                        None
                    } else if p.vertices[0].p.distance(last) < 1e-7 {
                        Some((i, false))
                    } else if p.vertices.last().unwrap().p.distance(last) < 1e-7 {
                        Some((i, true))
                    } else {
                        None
                    }
                })
                .collect();
            if matches.len() != 1 {
                break;
            }
            let (i, reverse) = matches[0];
            let mut next = paths.remove(i);
            if reverse {
                // Open path reversal needs no wraparound bulge on the terminal vertex.
                let old = next.vertices.clone();
                let n = old.len();
                next.vertices = (0..n)
                    .map(|i| {
                        crate::geometry::Vertex::new(
                            old[n - 1 - i].p,
                            if i + 1 < n {
                                -old[n - 2 - i].bulge
                            } else {
                                0.0
                            },
                        )
                    })
                    .collect();
            }
            c.vertices.last_mut().unwrap().bulge = next.vertices[0].bulge;
            c.vertices.extend(next.vertices.into_iter().skip(1));
        }
        result.push(c);
    }
    result
}

#[derive(Clone, Copy)]
pub(crate) struct Affine(pub [f64; 6]);
impl Affine {
    pub fn identity() -> Self {
        Self([1.0, 0.0, 0.0, 1.0, 0.0, 0.0])
    }
    pub fn point(self, p: P) -> P {
        let [a, b, c, d, e, f] = self.0;
        P::new(a * p.x + c * p.y + e, b * p.x + d * p.y + f)
    }
    pub fn max_stretch(self) -> f64 {
        // Frobenius norm bounds the largest singular value, including skew.
        self.0[..4]
            .iter()
            .map(|v| v * v)
            .sum::<f64>()
            .sqrt()
            .max(1e-9)
    }
    pub fn then(self, rhs: Self) -> Self {
        let [a, b, c, d, e, f] = self.0;
        let [g, h, i, j, k, l] = rhs.0;
        Self([
            a * g + c * h,
            b * g + d * h,
            a * i + c * j,
            b * i + d * j,
            a * k + c * l + e,
            b * k + d * l + f,
        ])
    }
    pub fn contour(self, c: &Contour) -> Contour {
        let [a, b, k, d, _, _] = self.0;
        let conformal =
            (a * a + b * b - k * k - d * d).abs() < 1e-8 && (a * k + b * d).abs() < 1e-8;
        if conformal {
            Contour {
                vertices: c
                    .vertices
                    .iter()
                    .map(|v| {
                        crate::geometry::Vertex::new(
                            self.point(v.p),
                            v.bulge * if a * d - b * k < 0.0 { -1.0 } else { 1.0 },
                        )
                    })
                    .collect(),
                closed: c.closed,
            }
        } else {
            let mut out = Contour::polygon(
                c.samples(crate::geometry::CURVE_TOL / self.max_stretch())
                    .into_iter()
                    .map(|p| self.point(p)),
            );
            out.closed = c.closed;
            out
        }
    }
}
