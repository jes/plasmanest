use super::Imported;
use crate::geometry;
use anyhow::{Context, Result, bail, ensure};
use geo::{Area, LineString, Polygon};
use std::{
    collections::{HashMap, HashSet},
    io::Read,
    path::Path,
};
type Triangle = [[f64; 3]; 3];
type Matrix = [f64; 12];
const ID: Matrix = [1., 0., 0., 0., 1., 0., 0., 0., 1., 0., 0., 0.];
fn transform(p: [f64; 3], m: Matrix) -> [f64; 3] {
    [
        m[0] * p[0] + m[3] * p[1] + m[6] * p[2] + m[9],
        m[1] * p[0] + m[4] * p[1] + m[7] * p[2] + m[10],
        m[2] * p[0] + m[5] * p[1] + m[8] * p[2] + m[11],
    ]
}
fn matrix(s: Option<&str>) -> Result<Matrix> {
    if let Some(s) = s {
        let v: Vec<f64> = s
            .split_whitespace()
            .map(str::parse)
            .collect::<std::result::Result<_, _>>()?;
        ensure!(
            v.len() == 12 && v.iter().all(|x| x.is_finite()),
            "Invalid 3MF transform"
        );
        Ok(v.try_into().unwrap())
    } else {
        Ok(ID)
    }
}
fn multiply(a: Matrix, b: Matrix) -> Matrix {
    let origin = transform([b[9], b[10], b[11]], a);
    let mut out = ID;
    for j in 0..3 {
        let p = transform([b[3 * j], b[3 * j + 1], b[3 * j + 2]], a);
        for k in 0..3 {
            out[3 * j + k] = p[k] - a[9 + k];
        }
    }
    out[9..12].copy_from_slice(&origin);
    out
}
pub fn load(path: &Path, projection: Option<usize>, unit: Option<f64>) -> Result<Imported> {
    let is_stl = path
        .extension()
        .unwrap_or_default()
        .eq_ignore_ascii_case("stl");
    let (mut triangles, scale) = if is_stl {
        let mesh = stl_io::read_stl(&mut std::fs::File::open(path)?)?;
        ensure!(
            mesh.faces.len() <= 2_000_000,
            "Mesh exceeds two million triangles"
        );
        let tri = mesh
            .faces
            .iter()
            .map(|f| {
                f.vertices.map(|i| {
                    let v = mesh.vertices[i];
                    [v[0] as f64, v[1] as f64, v[2] as f64]
                })
            })
            .collect();
        (tri, unit.unwrap_or(1.0))
    } else {
        threemf(path, unit)?
    };
    ensure!(!triangles.is_empty(), "Mesh is empty");
    for t in &mut triangles {
        for p in t {
            for x in p {
                ensure!(x.is_finite(), "Nonfinite mesh vertex");
                *x *= scale;
            }
        }
    }
    let axes = if let Some(p) = projection {
        ensure!(p < 3, "Invalid mesh projection");
        vec![p]
    } else {
        vec![0, 1, 2]
    };
    let mut best = None;
    for axis in axes {
        let (x, y) = match axis {
            0 => (0, 1),
            1 => (0, 2),
            _ => (1, 2),
        };
        let polys: Vec<Polygon> = triangles
            .iter()
            .filter_map(|t| {
                let area = (t[1][x] - t[0][x]) * (t[2][y] - t[0][y])
                    - (t[1][y] - t[0][y]) * (t[2][x] - t[0][x]);
                if area.abs() < 1e-12 {
                    return None;
                }
                let (b, c) = if area > 0. { (1, 2) } else { (2, 1) };
                Some(Polygon::new(
                    LineString::from(vec![
                        (t[0][x], t[0][y]),
                        (t[b][x], t[b][y]),
                        (t[c][x], t[c][y]),
                        (t[0][x], t[0][y]),
                    ]),
                    vec![],
                ))
            })
            .collect();
        if polys.is_empty() {
            continue;
        }
        let union = geo::algorithm::bool_ops::unary_union(polys.iter());
        let area = union.unsigned_area();
        if best.as_ref().is_none_or(|(_, a, _)| area > *a) {
            best = Some((axis, area, union));
        }
    }
    let (axis, _, shape) = best.context("Mesh has no nondegenerate axis-aligned silhouette")?;
    let mut notes = vec![format!(
        "{} projection; mesh arcs remain faceted",
        ["XY", "XZ", "YZ"][axis]
    )];
    if is_stl {
        notes.push("STL has no units; interpreted as millimetres".into());
    }
    Ok(Imported {
        contours: geometry::from_material(&shape),
        projection: Some(axis),
        unit_scale: scale,
        notes,
    })
}
fn threemf(path: &Path, unit: Option<f64>) -> Result<(Vec<Triangle>, f64)> {
    let mut zip = zip::ZipArchive::new(std::fs::File::open(path)?)?;
    let mut rels = String::new();
    zip.by_name("_rels/.rels")
        .context("3MF package relationships missing")?
        .take(2_000_000)
        .read_to_string(&mut rels)?;
    let rd = roxmltree::Document::parse(&rels)?;
    let target = rd
        .descendants()
        .find(|n| {
            n.tag_name().name() == "Relationship"
                && n.attribute("Type").is_some_and(|t| t.ends_with("/3dmodel"))
        })
        .and_then(|n| n.attribute("Target"))
        .context("3MF model relationship missing")?;
    let mut xml = String::new();
    let file = zip.by_name(target.trim_start_matches('/'))?;
    ensure!(file.size() < 150_000_000, "3MF model exceeds 150 MB");
    file.take(150_000_001).read_to_string(&mut xml)?;
    let doc = roxmltree::Document::parse(&xml)?;
    let root = doc.root_element();
    ensure!(
        root.attribute("requiredextensions")
            .unwrap_or("")
            .is_empty(),
        "3MF required extensions are not supported"
    );
    let scale = unit.unwrap_or(match root.attribute("unit").unwrap_or("millimeter") {
        "micron" => 0.001,
        "millimeter" => 1.0,
        "centimeter" => 10.0,
        "inch" => 25.4,
        "foot" => 304.8,
        "meter" => 1000.0,
        u => bail!("Unknown 3MF unit {u}"),
    });
    let objects: HashMap<_, _> = doc
        .descendants()
        .filter(|n| n.tag_name().name() == "object")
        .filter_map(|n| Some((n.attribute("id")?.to_string(), n)))
        .collect();
    fn walk(
        id: &str,
        m: Matrix,
        objects: &HashMap<String, roxmltree::Node>,
        active: &mut HashSet<String>,
        out: &mut Vec<Triangle>,
    ) -> Result<()> {
        ensure!(
            active.len() < 64 && active.insert(id.to_string()),
            "Cyclic or deeply nested 3MF components"
        );
        let obj = objects.get(id).context("Missing 3MF object")?;
        if let Some(mesh) = obj.children().find(|n| n.tag_name().name() == "mesh") {
            let mut vertices = Vec::new();
            for v in mesh
                .descendants()
                .filter(|n| n.tag_name().name() == "vertex")
            {
                vertices.push(transform(
                    [
                        v.attribute("x").context("Missing x")?.parse()?,
                        v.attribute("y").context("Missing y")?.parse()?,
                        v.attribute("z").context("Missing z")?.parse()?,
                    ],
                    m,
                ));
            }
            for t in mesh
                .descendants()
                .filter(|n| n.tag_name().name() == "triangle")
            {
                let mut tri = [[0.; 3]; 3];
                for (j, key) in ["v1", "v2", "v3"].iter().enumerate() {
                    let i: usize = t
                        .attribute(*key)
                        .context("Missing triangle index")?
                        .parse()?;
                    tri[j] = *vertices.get(i).context("Invalid triangle index")?;
                }
                out.push(tri);
                ensure!(out.len() <= 2_000_000, "3MF exceeds two million triangles");
            }
        }
        for c in obj
            .descendants()
            .filter(|n| n.tag_name().name() == "component")
        {
            ensure!(
                !c.attributes().any(|a| a.name() == "path"),
                "External 3MF components not supported"
            );
            walk(
                c.attribute("objectid").context("Missing component ID")?,
                multiply(m, matrix(c.attribute("transform"))?),
                objects,
                active,
                out,
            )?;
        }
        active.remove(id);
        Ok(())
    }
    let mut out = Vec::new();
    for item in doc.descendants().filter(|n| {
        n.tag_name().name() == "item" && n.parent().is_some_and(|p| p.tag_name().name() == "build")
    }) {
        if item.attribute("printable") == Some("0") {
            continue;
        }
        walk(
            item.attribute("objectid").context("Missing build object")?,
            matrix(item.attribute("transform"))?,
            &objects,
            &mut HashSet::new(),
            &mut out,
        )?;
    }
    Ok((out, scale))
}
