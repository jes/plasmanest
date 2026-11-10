use super::{Affine, Imported};
use crate::geometry::{CURVE_TOL, Contour, P, Vertex, segment_distance};
use anyhow::{Context, Result, bail, ensure};
use std::{f64::consts::PI, path::Path};
use svgtypes::{PathParser, PathSegment as S, TransformListParser, TransformListToken as T};

fn length(s: &str) -> Result<f64> {
    let l: svgtypes::Length = s.parse()?;
    Ok(l.number
        * match l.unit {
            svgtypes::LengthUnit::None | svgtypes::LengthUnit::Px => 1.0,
            svgtypes::LengthUnit::Mm => 96.0 / 25.4,
            svgtypes::LengthUnit::Cm => 960.0 / 25.4,
            svgtypes::LengthUnit::In => 96.0,
            svgtypes::LengthUnit::Pt => 96.0 / 72.0,
            svgtypes::LengthUnit::Pc => 16.0,
            _ => bail!("Relative SVG dimensions require explicit physical units"),
        })
}
fn attr(n: roxmltree::Node, name: &str, default: f64) -> Result<f64> {
    n.attribute(name).map_or(Ok(default), length)
}
fn transform(s: Option<&str>) -> Result<Affine> {
    let mut m = Affine::identity();
    for token in TransformListParser::from(s.unwrap_or("")) {
        let t = match token? {
            T::Matrix { a, b, c, d, e, f } => Affine([a, b, c, d, e, f]),
            T::Translate { tx, ty } => Affine([1., 0., 0., 1., tx, ty]),
            T::Scale { sx, sy } => Affine([sx, 0., 0., sy, 0., 0.]),
            T::Rotate { angle } => {
                let (s, c) = angle.to_radians().sin_cos();
                Affine([c, s, -s, c, 0., 0.])
            }
            T::SkewX { angle } => Affine([1., 0., angle.to_radians().tan(), 1., 0., 0.]),
            T::SkewY { angle } => Affine([1., angle.to_radians().tan(), 0., 1., 0., 0.]),
        };
        m = m.then(t);
    }
    Ok(m)
}

pub fn load(path: &Path, unit: Option<f64>) -> Result<Imported> {
    let text = std::fs::read_to_string(path)?;
    let doc = roxmltree::Document::parse(&text)?;
    let root = doc.root_element();
    ensure!(root.tag_name().name() == "svg", "Not an SVG document");
    let vb: Vec<f64> = root
        .attribute("viewBox")
        .unwrap_or("")
        .split(|c: char| c.is_whitespace() || c == ',')
        .filter(|s| !s.is_empty())
        .map(str::parse)
        .collect::<std::result::Result<_, _>>()?;
    ensure!(
        vb.is_empty() || (vb.len() == 4 && vb[2] > 0.0 && vb[3] > 0.0),
        "Invalid SVG viewBox"
    );
    let width = attr(root, "width", vb.get(2).copied().unwrap_or(300.0))?;
    let height = attr(root, "height", vb.get(3).copied().unwrap_or(150.0))?;
    ensure!(
        width > 0.0 && height > 0.0,
        "SVG dimensions must be positive"
    );
    let scale = unit.unwrap_or(25.4 / 96.0);
    let mut map = Affine([scale, 0., 0., -scale, 0., height * scale]);
    if !vb.is_empty() {
        let mut sx = width / vb[2];
        let mut sy = height / vb[3];
        let align = root
            .attribute("preserveAspectRatio")
            .unwrap_or("xMidYMid meet");
        let (mut dx, mut dy) = (0., 0.);
        if !align.starts_with("none") {
            let s = if align.contains("slice") {
                sx.max(sy)
            } else {
                sx.min(sy)
            };
            sx = s;
            sy = s;
            dx = (width - vb[2] * s)
                * if align.contains("xMax") {
                    1.0
                } else if align.contains("xMin") {
                    0.0
                } else {
                    0.5
                };
            dy = (height - vb[3] * s)
                * if align.contains("YMax") {
                    1.0
                } else if align.contains("YMin") {
                    0.0
                } else {
                    0.5
                };
        }
        map = map.then(Affine([sx, 0., 0., sy, dx - vb[0] * sx, dy - vb[1] * sy]));
    }
    fn walk(n: roxmltree::Node, m: Affine, out: &mut Vec<Contour>, depth: usize) -> Result<()> {
        ensure!(depth < 64, "SVG nesting/reference depth exceeds 64");
        if !n.is_element() {
            return Ok(());
        }
        let style = n.attribute("style").unwrap_or("").replace(' ', "");
        if n.attribute("display") == Some("none")
            || n.attribute("visibility") == Some("hidden")
            || style.contains("display:none")
            || style.contains("visibility:hidden")
        {
            return Ok(());
        }
        ensure!(
            n.attribute("clip-path").is_none() && n.attribute("mask").is_none(),
            "SVG clipping/masks must be converted to paths before import"
        );
        let m = m.then(transform(n.attribute("transform"))?);
        let mut paths = Vec::new();
        match n.tag_name().name() {
            "svg" | "g" | "a" => {
                for c in n.children() {
                    walk(c, m, out, depth + 1)?;
                }
                return Ok(());
            }
            "defs" | "metadata" | "title" | "desc" | "namedview" => return Ok(()),
            "style" => {
                ensure!(
                    n.text().unwrap_or("").trim().is_empty(),
                    "SVG stylesheets must be resolved to inline attributes before import"
                );
                return Ok(());
            }
            "use" => {
                let href = n
                    .attribute("href")
                    .or_else(|| n.attribute(("http://www.w3.org/1999/xlink", "href")))
                    .context("SVG use has no reference")?;
                ensure!(
                    href.starts_with('#'),
                    "External SVG references are not supported"
                );
                let target = n
                    .document()
                    .descendants()
                    .find(|x| x.attribute("id") == Some(&href[1..]))
                    .context("SVG reference not found")?;
                return walk(
                    target,
                    m.then(Affine([
                        1.,
                        0.,
                        0.,
                        1.,
                        attr(n, "x", 0.)?,
                        attr(n, "y", 0.)?,
                    ])),
                    out,
                    depth + 1,
                );
            }
            "path" => {
                paths = path_data(n.attribute("d").unwrap_or(""), CURVE_TOL / m.max_stretch())?
            }
            "circle" => {
                let r = attr(n, "r", 0.)?;
                ensure!(r > 0., "Invalid SVG circle");
                paths.push(Contour::circle(
                    P::new(attr(n, "cx", 0.)?, attr(n, "cy", 0.)?),
                    r,
                ));
            }
            "ellipse" => {
                let c = P::new(attr(n, "cx", 0.)?, attr(n, "cy", 0.)?);
                let rx = attr(n, "rx", 0.)?;
                let ry = attr(n, "ry", 0.)?;
                ensure!(rx > 0. && ry > 0., "Invalid SVG ellipse");
                out.push(
                    m.then(Affine([rx, 0., 0., ry, c.x, c.y]))
                        .contour(&Contour::circle(P::default(), 1.0)),
                );
                return Ok(());
            }
            "rect" => {
                let x = attr(n, "x", 0.)?;
                let y = attr(n, "y", 0.)?;
                let w = attr(n, "width", 0.)?;
                let h = attr(n, "height", 0.)?;
                ensure!(w > 0. && h > 0., "Invalid SVG rectangle");
                let rx = attr(n, "rx", attr(n, "ry", 0.)?)?.min(w / 2.);
                let ry = attr(n, "ry", rx)?.min(h / 2.);
                if rx > 0. && ry > 0. {
                    let d = format!(
                        "M {} {} H {} A {rx} {ry} 0 0 1 {} {} V {} A {rx} {ry} 0 0 1 {} {} H {} A {rx} {ry} 0 0 1 {} {} V {} A {rx} {ry} 0 0 1 {} {} Z",
                        x + rx,
                        y,
                        x + w - rx,
                        x + w,
                        y + ry,
                        y + h - ry,
                        x + w - rx,
                        y + h,
                        x + rx,
                        x,
                        y + h - ry,
                        y + ry,
                        x + rx,
                        y
                    );
                    paths = path_data(&d, CURVE_TOL / m.max_stretch())?;
                } else {
                    paths.push(Contour::polygon([
                        P::new(x, y),
                        P::new(x + w, y),
                        P::new(x + w, y + h),
                        P::new(x, y + h),
                    ]));
                }
            }
            "polygon" | "polyline" => {
                let points: Vec<_> =
                    svgtypes::PointsParser::from(n.attribute("points").unwrap_or(""))
                        .map(|(x, y)| P::new(x, y))
                        .collect();
                let mut c = Contour::polygon(points);
                c.closed = n.tag_name().name() == "polygon";
                paths.push(c);
            }
            "line" => {
                let mut c = Contour::polygon([
                    P::new(attr(n, "x1", 0.)?, attr(n, "y1", 0.)?),
                    P::new(attr(n, "x2", 0.)?, attr(n, "y2", 0.)?),
                ]);
                c.closed = false;
                paths.push(c);
            }
            tag => bail!("Unsupported SVG element <{tag}>; convert it to paths first"),
        }
        out.extend(paths.iter().map(|c| m.contour(c)));
        Ok(())
    }
    let mut contours = Vec::new();
    walk(root, map, &mut contours, 0)?;
    Ok(Imported {
        contours: super::stitch(contours),
        projection: None,
        unit_scale: scale,
        notes: vec![
            "SVG physical units and viewBox applied; Y axis converted to machine coordinates"
                .into(),
        ],
    })
}

pub(crate) fn cubic(out: &mut Vec<Vertex>, a: P, b: P, c: P, d: P, tol: f64, depth: usize) {
    if depth >= 24 || segment_distance(b, a, d).max(segment_distance(c, a, d)) <= tol {
        out.push(Vertex::new(d, 0.));
        return;
    }
    let ab = (a + b) * 0.5;
    let bc = (b + c) * 0.5;
    let cd = (c + d) * 0.5;
    let abc = (ab + bc) * 0.5;
    let bcd = (bc + cd) * 0.5;
    let mid = (abc + bcd) * 0.5;
    cubic(out, a, ab, abc, mid, tol, depth + 1);
    cubic(out, mid, bcd, cd, d, tol, depth + 1);
}
#[allow(clippy::too_many_arguments)] // SVG endpoint-arc parameters.
fn ellipse_arc(
    out: &mut Vec<Vertex>,
    a: P,
    b: P,
    mut rx: f64,
    mut ry: f64,
    phi: f64,
    large: bool,
    sweep: bool,
    tol: f64,
) {
    rx = rx.abs();
    ry = ry.abs();
    if rx < 1e-12 || ry < 1e-12 || a.distance(b) < 1e-12 {
        out.push(Vertex::new(b, 0.));
        return;
    }
    let phi = phi.to_radians();
    let q = ((a - b) * 0.5).rotate(-phi);
    let lambda = q.x * q.x / (rx * rx) + q.y * q.y / (ry * ry);
    if lambda > 1. {
        rx *= lambda.sqrt();
        ry *= lambda.sqrt();
    }
    let num = (rx * rx * ry * ry - rx * rx * q.y * q.y - ry * ry * q.x * q.x).max(0.);
    let den = (rx * rx * q.y * q.y + ry * ry * q.x * q.x).max(1e-30);
    let factor = (num / den).sqrt() * if large == sweep { -1. } else { 1. };
    let cp = P::new(factor * rx * q.y / ry, -factor * ry * q.x / rx);
    let center = cp.rotate(phi) + (a + b) * 0.5;
    let u = P::new((q.x - cp.x) / rx, (q.y - cp.y) / ry);
    let v = P::new((-q.x - cp.x) / rx, (-q.y - cp.y) / ry);
    let start = u.y.atan2(u.x);
    let mut delta = (u.x * v.y - u.y * v.x).atan2(u.x * v.x + u.y * v.y);
    if sweep && delta < 0. {
        delta += 2. * PI;
    }
    if !sweep && delta > 0. {
        delta -= 2. * PI;
    }
    if (rx - ry).abs() < 1e-8 {
        // Split arcs above a half turn to keep offsetting and GRBL interpolation well conditioned.
        let count = (delta.abs() / PI).ceil().max(1.) as usize;
        for j in 1..=count {
            if let Some(last) = out.last_mut() {
                last.bulge = (delta / count as f64 / 4.).tan();
            }
            let angle = start + delta * j as f64 / count as f64;
            out.push(Vertex::new(
                if j == count {
                    b
                } else {
                    center + P::new(rx * angle.cos(), ry * angle.sin()).rotate(phi)
                },
                0.,
            ));
        }
    } else {
        let step = (2. * (1. - tol.min(rx.max(ry)) / rx.max(ry)).acos()).max(0.0001);
        let count = (delta.abs() / step).ceil().clamp(1., 100_000.) as usize;
        for j in 1..=count {
            let t = start + delta * j as f64 / count as f64;
            out.push(Vertex::new(
                if j == count {
                    b
                } else {
                    center + P::new(rx * t.cos(), ry * t.sin()).rotate(phi)
                },
                0.,
            ));
        }
    }
}
fn path_data(data: &str, tol: f64) -> Result<Vec<Contour>> {
    let mut out = Vec::new();
    let mut v = Vec::new();
    let mut current = P::default();
    let mut first = current;
    let mut last_cubic = None;
    let mut last_quad = None;
    for segment in PathParser::from(data) {
        let seg = segment?;
        let base = if seg.is_abs() { P::default() } else { current };
        let old_c = last_cubic.take();
        let old_q = last_quad.take();
        match seg {
            S::MoveTo { x, y, .. } => {
                if !v.is_empty() {
                    out.push(Contour {
                        vertices: std::mem::take(&mut v),
                        closed: false,
                    });
                }
                current = base + P::new(x, y);
                first = current;
                v.push(Vertex::new(current, 0.));
            }
            S::LineTo { x, y, .. } => {
                current = base + P::new(x, y);
                v.push(Vertex::new(current, 0.));
            }
            S::HorizontalLineTo { x, .. } => {
                current.x = base.x + x;
                v.push(Vertex::new(current, 0.));
            }
            S::VerticalLineTo { y, .. } => {
                current.y = base.y + y;
                v.push(Vertex::new(current, 0.));
            }
            S::CurveTo {
                x1,
                y1,
                x2,
                y2,
                x,
                y,
                ..
            } => {
                let b = base + P::new(x1, y1);
                let c = base + P::new(x2, y2);
                let d = base + P::new(x, y);
                cubic(&mut v, current, b, c, d, tol, 0);
                last_cubic = Some(c);
                current = d;
            }
            S::SmoothCurveTo { x2, y2, x, y, .. } => {
                let b = old_c.map_or(current, |p| current * 2. - p);
                let c = base + P::new(x2, y2);
                let d = base + P::new(x, y);
                cubic(&mut v, current, b, c, d, tol, 0);
                last_cubic = Some(c);
                current = d;
            }
            S::Quadratic { x1, y1, x, y, .. } => {
                let q = base + P::new(x1, y1);
                let d = base + P::new(x, y);
                cubic(
                    &mut v,
                    current,
                    current + (q - current) * (2. / 3.),
                    d + (q - d) * (2. / 3.),
                    d,
                    tol,
                    0,
                );
                last_quad = Some(q);
                current = d;
            }
            S::SmoothQuadratic { x, y, .. } => {
                let q = old_q.map_or(current, |p| current * 2. - p);
                let d = base + P::new(x, y);
                cubic(
                    &mut v,
                    current,
                    current + (q - current) * (2. / 3.),
                    d + (q - d) * (2. / 3.),
                    d,
                    tol,
                    0,
                );
                last_quad = Some(q);
                current = d;
            }
            S::EllipticalArc {
                rx,
                ry,
                x_axis_rotation,
                large_arc,
                sweep,
                x,
                y,
                ..
            } => {
                let d = base + P::new(x, y);
                ellipse_arc(
                    &mut v,
                    current,
                    d,
                    rx,
                    ry,
                    x_axis_rotation,
                    large_arc,
                    sweep,
                    tol,
                );
                current = d;
            }
            S::ClosePath { .. } => {
                if v.len() > 1 && v.last().unwrap().p.distance(first) < 1e-8 {
                    v.pop();
                }
                out.push(Contour {
                    vertices: std::mem::take(&mut v),
                    closed: true,
                });
                current = first;
            }
        }
        ensure!(v.len() < 1_000_000, "SVG path exceeds one million vertices");
    }
    if !v.is_empty() {
        out.push(Contour {
            vertices: v,
            closed: false,
        });
    }
    Ok(out)
}
