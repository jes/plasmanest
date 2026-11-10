use super::{Affine, Imported};
use crate::geometry::{CURVE_TOL, Contour, P, Vertex};
use anyhow::{Context, Result, bail, ensure};
use dxf::{Drawing, entities::EntityType as E};
use std::{f64::consts::PI, path::Path};

pub fn load(path: &Path, unit: Option<f64>) -> Result<Imported> {
    let drawing = Drawing::load_file(path)?;
    let scale = unit.unwrap_or(match drawing.header.default_drawing_units as i32 {
        0 | 4 => 1.0,
        1 => 25.4,
        2 => 304.8,
        3 => 1_609_344.0,
        5 => 10.,
        6 => 1000.,
        7 => 1_000_000.,
        8 => 0.0000254,
        9 => 0.0254,
        10 => 914.4,
        11 => 1e-7,
        12 => 1e-6,
        13 => 0.001,
        14 => 100.,
        15 => 10_000.,
        16 => 100_000.,
        u => bail!("Unsupported DXF unit code {u}"),
    });
    fn normal(x: f64, y: f64, z: f64) -> Result<()> {
        ensure!(
            x.abs() < 1e-8 && y.abs() < 1e-8 && (z - 1.).abs() < 1e-8,
            "DXF geometry must be in the XY plane with +Z extrusion; export a flat drawing"
        );
        Ok(())
    }
    fn entity(
        e: &E,
        drawing: &Drawing,
        m: Affine,
        out: &mut Vec<Contour>,
        depth: usize,
    ) -> Result<()> {
        ensure!(depth < 32, "DXF block reference nesting exceeds 32");
        let p = |p: &dxf::Point| P::new(p.x, p.y);
        let mut paths = Vec::new();
        match e {
            E::Line(l) => {
                ensure!((l.p1.z - l.p2.z).abs() < 1e-8, "Nonplanar DXF line");
                let mut c = Contour::polygon([p(&l.p1), p(&l.p2)]);
                c.closed = false;
                paths.push(c);
            }
            E::Circle(c) => {
                normal(c.normal.x, c.normal.y, c.normal.z)?;
                ensure!(c.radius > 0., "Invalid circle radius");
                paths.push(Contour::circle(p(&c.center), c.radius));
            }
            E::Arc(a) => {
                normal(a.normal.x, a.normal.y, a.normal.z)?;
                ensure!(a.radius > 0., "Invalid arc radius");
                let start = a.start_angle.to_radians();
                let delta = (a.end_angle - a.start_angle).rem_euclid(360.).to_radians();
                ensure!(delta > 1e-10, "Degenerate DXF arc");
                let count = (delta / PI).ceil().max(1.) as usize;
                let mut v = Vec::new();
                for j in 0..=count {
                    let t = start + delta * j as f64 / count as f64;
                    v.push(Vertex::new(
                        p(&a.center) + P::new(t.cos(), t.sin()) * a.radius,
                        if j < count {
                            (delta / count as f64 / 4.).tan()
                        } else {
                            0.
                        },
                    ));
                }
                paths.push(Contour {
                    vertices: v,
                    closed: false,
                });
            }
            E::LwPolyline(l) => {
                normal(
                    l.extrusion_direction.x,
                    l.extrusion_direction.y,
                    l.extrusion_direction.z,
                )?;
                paths.push(Contour {
                    vertices: l
                        .vertices
                        .iter()
                        .map(|v| Vertex::new(P::new(v.x, v.y), v.bulge))
                        .collect(),
                    closed: l.is_closed(),
                });
            }
            E::Polyline(l) => {
                paths.push(Contour {
                    vertices: l
                        .vertices()
                        .map(|v| Vertex::new(p(&v.location), v.bulge))
                        .collect(),
                    closed: l.is_closed(),
                });
            }
            E::Ellipse(e) => {
                normal(e.normal.x, e.normal.y, e.normal.z)?;
                let a = P::new(e.major_axis.x, e.major_axis.y);
                let b = a.perp() * e.minor_axis_ratio;
                let radius = a.norm().max(b.norm());
                ensure!(radius > 0., "Invalid ellipse");
                let delta = (e.end_parameter - e.start_parameter).abs();
                let closed = (delta - 2. * PI).abs() < 1e-6;
                let step = (2.
                    * (1. - CURVE_TOL / (radius * m.max_stretch()))
                        .clamp(-1., 1.)
                        .acos())
                .max(1e-4);
                let count = (delta / step).ceil().clamp(4., 100_000.) as usize;
                let vertices = (0..if closed { count } else { count + 1 })
                    .map(|j| {
                        let t = e.start_parameter + delta * j as f64 / count as f64;
                        Vertex::new(p(&e.center) + a * t.cos() + b * t.sin(), 0.)
                    })
                    .collect();
                paths.push(Contour { vertices, closed });
            }
            E::Spline(s) => {
                let degree = s.degree_of_curve as usize;
                let n = s.control_points.len();
                ensure!(
                    degree > 0
                        && degree <= 12
                        && n > degree
                        && s.knot_values.len() == n + degree + 1,
                    "Unsupported or malformed DXF spline; convert it to a polyline"
                );
                ensure!(
                    s.knot_values.windows(2).all(|w| w[0] <= w[1]),
                    "Invalid spline knots"
                );
                let knots = &s.knot_values;
                let evaluate = |t: f64| -> P {
                    let span = if t >= knots[n] {
                        n - 1
                    } else {
                        (degree..n)
                            .find(|k| t >= knots[*k] && t < knots[*k + 1])
                            .unwrap_or(degree)
                    };
                    let mut d: Vec<[f64; 3]> = (0..=degree)
                        .map(|j| {
                            let i = span - degree + j;
                            let w = s.weight_values.get(i).copied().unwrap_or(1.);
                            [s.control_points[i].x * w, s.control_points[i].y * w, w]
                        })
                        .collect();
                    for r in 1..=degree {
                        for j in (r..=degree).rev() {
                            let i = span - degree + j;
                            let den = knots[i + degree + 1 - r] - knots[i];
                            let a = if den.abs() < 1e-15 {
                                0.
                            } else {
                                (t - knots[i]) / den
                            };
                            let previous = d[j - 1];
                            for (value, previous) in d[j].iter_mut().zip(previous) {
                                *value = (1. - a) * previous + a * *value;
                            }
                        }
                    }
                    P::new(d[degree][0] / d[degree][2], d[degree][1] / d[degree][2])
                };
                // Adaptive sampling uses quarter points as well as midpoint to catch inflections.
                fn refine(
                    f: &dyn Fn(f64) -> P,
                    a: f64,
                    b: f64,
                    out: &mut Vec<Vertex>,
                    tol: f64,
                    depth: usize,
                ) {
                    let pa = f(a);
                    let pb = f(b);
                    let mut error: f64 = 0.;
                    for t in [0.25, 0.5, 0.75] {
                        error = error.max(crate::geometry::segment_distance(
                            f(a + (b - a) * t),
                            pa,
                            pb,
                        ));
                    }
                    if error < tol || depth >= 22 {
                        out.push(Vertex::new(pb, 0.));
                    } else {
                        let mid = (a + b) / 2.;
                        refine(f, a, mid, out, tol, depth + 1);
                        refine(f, mid, b, out, tol, depth + 1);
                    }
                }
                let mut v = vec![Vertex::new(evaluate(knots[degree]), 0.)];
                for j in degree..n {
                    if knots[j + 1] > knots[j] {
                        refine(
                            &evaluate,
                            knots[j],
                            knots[j + 1],
                            &mut v,
                            CURVE_TOL / m.max_stretch(),
                            0,
                        );
                    }
                }
                let closed = s.is_closed() || v[0].p.distance(v.last().unwrap().p) < 1e-7;
                if closed && v[0].p.distance(v.last().unwrap().p) < 1e-7 {
                    v.pop();
                }
                paths.push(Contour {
                    vertices: v,
                    closed,
                });
            }
            E::Insert(i) => {
                normal(
                    i.extrusion_direction.x,
                    i.extrusion_direction.y,
                    i.extrusion_direction.z,
                )?;
                let block = drawing
                    .blocks()
                    .find(|b| b.name == i.name)
                    .context("Missing DXF block")?;
                ensure!(
                    i.column_count > 0
                        && i.row_count > 0
                        && (i.column_count as i32) * (i.row_count as i32) <= 10_000,
                    "Invalid DXF insert array"
                );
                let (s, c) = i.rotation.to_radians().sin_cos();
                for row in 0..i.row_count {
                    for col in 0..i.column_count {
                        let offset =
                            P::new(col as f64 * i.column_spacing, row as f64 * i.row_spacing)
                                .rotate(i.rotation.to_radians())
                                + p(&i.location);
                        let local = Affine([c, s, -s, c, offset.x, offset.y])
                            .then(Affine([i.x_scale_factor, 0., 0., i.y_scale_factor, 0., 0.]))
                            .then(Affine([
                                1.,
                                0.,
                                0.,
                                1.,
                                -block.base_point.x,
                                -block.base_point.y,
                            ]));
                        for ent in &block.entities {
                            entity(&ent.specific, drawing, m.then(local), out, depth + 1)?;
                        }
                    }
                }
                return Ok(());
            }
            E::Seqend(_) | E::Vertex(_) => return Ok(()),
            _ => bail!(
                "Unsupported DXF entity; remove annotations or convert geometry to lines/arcs/polylines"
            ),
        }
        out.extend(paths.iter().map(|c| m.contour(c)));
        Ok(())
    }
    let mut contours = Vec::new();
    let m = Affine([scale, 0., 0., scale, 0., 0.]);
    for ent in drawing.entities() {
        entity(&ent.specific, &drawing, m, &mut contours, 0)?;
    }
    Ok(Imported {
        contours: super::stitch(contours),
        projection: None,
        unit_scale: scale,
        notes: vec![format!(
            "DXF units multiplied by {scale}; circular arcs preserved"
        )],
    })
}
