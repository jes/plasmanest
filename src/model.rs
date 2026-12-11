use crate::geometry::{self, Contour, P};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Material {
    pub name: String,
    pub kerf: Option<f64>,
    pub feed: Option<f64>,
    pub pierce_delay: Option<f64>,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Override {
    pub start: Option<P>,
    pub lead_in: Option<f64>,
    pub lead_out: Option<f64>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub spot_mark: bool,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Definition {
    pub id: u64,
    pub name: String,
    pub source: PathBuf,
    pub contours: Vec<Contour>,
    pub pivot: P,
    pub projection: Option<usize>,
    pub unit_scale: f64,
    pub scale: f64,
    // Older projects have one uniform scale. An absent Y scale follows X.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scale_y: Option<f64>,
    pub mirror: bool,
    pub rotation: f64,
    pub overrides: BTreeMap<usize, Override>,
    pub needs_review: bool,
    pub import_notes: Vec<String>,
}
impl Definition {
    pub fn is_spot_mark(&self, contour: usize) -> bool {
        self.overrides.get(&contour).is_some_and(|o| o.spot_mark)
    }
    pub fn placement_shape(&self, contours: &[Contour]) -> geo::MultiPolygon {
        let mark_count = (0..contours.len())
            .filter(|&ci| self.is_spot_mark(ci))
            .count();
        // Keep a footprint for placing mark-only imports in the nester.
        if mark_count == 0 || mark_count == contours.len() {
            return geometry::material(contours);
        }
        let cuts: Vec<_> = contours
            .iter()
            .enumerate()
            .filter(|(ci, _)| !self.is_spot_mark(*ci))
            .map(|(_, c)| c.clone())
            .collect();
        geometry::material(&cuts)
    }
    pub fn scales(&self) -> P {
        P::new(self.scale, self.scale_y.unwrap_or(self.scale))
    }
    pub fn set_scales(&mut self, scales: P) {
        self.scale = scales.x;
        self.scale_y = (scales.y != scales.x).then_some(scales.y);
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Instance {
    pub id: u64,
    pub definition: u64,
    pub position: P,
    pub angle: f64,
    pub enabled: bool,
    pub auto_excluded: bool,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct KeepOut {
    pub name: String,
    pub min: P,
    pub max: P,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Machine {
    pub origin: P,
    pub torch_power: f64,
}
impl Default for Machine {
    fn default() -> Self {
        Self {
            origin: P::default(),
            torch_power: 1000.0,
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Project {
    pub version: u32,
    pub width: f64,
    pub height: f64,
    pub margin: f64,
    #[serde(default = "default_gcode_deviation")]
    pub gcode_deviation: f64,
    #[serde(default = "default_spot_mark_dwell")]
    pub spot_mark_dwell: f64,
    #[serde(default)]
    pub lead_in: Option<f64>,
    #[serde(default)]
    pub lead_out: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pierce_z: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cutting_z: Option<f64>,
    pub material: Material,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub library: Vec<Material>,
    pub machine: Machine,
    pub definitions: Vec<Definition>,
    pub instances: Vec<Instance>,
    pub keepouts: Vec<KeepOut>,
    pub next_id: u64,
}
impl Default for Project {
    fn default() -> Self {
        Self {
            version: 1,
            width: 400.0,
            height: 300.0,
            margin: 5.0,
            gcode_deviation: default_gcode_deviation(),
            spot_mark_dwell: default_spot_mark_dwell(),
            lead_in: Some(5.0),
            lead_out: Some(1.0),
            pierce_z: None,
            cutting_z: None,
            material: Material::default(),
            library: vec![],
            machine: Machine::default(),
            definitions: vec![],
            instances: vec![],
            keepouts: vec![],
            next_id: 1,
        }
    }
}
fn default_gcode_deviation() -> f64 {
    0.1
}
fn default_spot_mark_dwell() -> f64 {
    0.25
}
impl Project {
    /// One job-wide number per contour, including invalid/disabled outlines.
    /// Moving a part or changing the cutting order does not renumber it.
    pub fn contour_number(&self, instance: u64, contour: usize) -> usize {
        1 + contour
            + self
                .instances
                .iter()
                .take_while(|i| i.id != instance)
                .map(|i| self.definition(i.definition).contours.len())
                .sum::<usize>()
    }
    pub fn id(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }
    pub fn definition(&self, id: u64) -> &Definition {
        self.definitions
            .iter()
            .find(|d| d.id == id)
            .expect("validated definition reference")
    }
    pub fn definition_mut(&mut self, id: u64) -> &mut Definition {
        self.definitions
            .iter_mut()
            .find(|d| d.id == id)
            .expect("validated definition reference")
    }
    pub fn contours(&self, i: &Instance) -> Vec<Contour> {
        let d = self.definition(i.definition);
        d.contours
            .iter()
            .map(|c| {
                c.transformed_xy(
                    d.pivot,
                    i.position,
                    d.scales(),
                    d.mirror,
                    d.rotation + i.angle,
                )
            })
            .collect()
    }
    pub fn shape(&self, i: &Instance) -> geo::MultiPolygon {
        self.definition(i.definition)
            .placement_shape(&self.contours(i))
    }
    pub fn add_import(&mut self, path: &Path, data: crate::import::Imported) -> u64 {
        let id = self.id();
        let iid = self.id();
        let (a, b) = geometry::bounds(&geometry::material(&data.contours));
        let pivot = (a + b) * 0.5;
        self.definitions.push(Definition {
            id,
            name: path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
            source: path.to_path_buf(),
            contours: data.contours,
            pivot,
            projection: data.projection,
            unit_scale: data.unit_scale,
            scale: 1.0,
            scale_y: None,
            mirror: false,
            rotation: 0.0,
            overrides: BTreeMap::new(),
            needs_review: false,
            import_notes: data.notes,
        });
        let index = self.instances.len() as f64;
        self.instances.push(Instance {
            id: iid,
            definition: id,
            position: P::new(
                self.margin + (b.x - a.x) * 0.5 + index * 10.0,
                self.margin + (b.y - a.y) * 0.5 + index * 10.0,
            ),
            angle: 0.0,
            enabled: true,
            auto_excluded: false,
        });
        iid
    }
    pub fn copy(&mut self, iid: u64, linked: bool) -> u64 {
        let mut i = self.instances.iter().find(|i| i.id == iid).unwrap().clone();
        if !linked {
            let mut d = self.definition(i.definition).clone();
            d.id = self.id();
            d.name = format!("{} (copy)", d.name);
            i.definition = d.id;
            self.definitions.push(d);
        }
        i.id = self.id();
        i.position = i.position + P::new(10.0, 10.0);
        let id = i.id;
        self.instances.push(i);
        id
    }
    pub fn unlink(&mut self, iid: u64) {
        let did = self
            .instances
            .iter()
            .find(|i| i.id == iid)
            .unwrap()
            .definition;
        let mut d = self.definition(did).clone();
        d.id = self.id();
        d.name = format!("{} (independent)", d.name);
        self.instances
            .iter_mut()
            .find(|i| i.id == iid)
            .unwrap()
            .definition = d.id;
        self.definitions.push(d);
    }
    pub fn reload(&mut self, did: u64) -> Result<()> {
        let d = self.definition(did);
        let data = crate::import::load(&d.source, d.projection, Some(d.unit_scale))?;
        let d = self.definition_mut(did);
        let correspondence = d.contours.len() == data.contours.len()
            && d.contours.iter().zip(&data.contours).all(|(a, b)| {
                a.vertices.len() == b.vertices.len()
                    && a.closed == b.closed
                    && a.samples(0.1)
                        .iter()
                        .zip(b.samples(0.1))
                        .all(|(a, b)| a.distance(b) < 0.001)
            });
        if !d.overrides.is_empty() && !correspondence {
            d.needs_review = true;
        }
        d.contours = data.contours;
        d.import_notes = data.notes;
        Ok(())
    }
    pub fn remove(&mut self, iid: u64) {
        self.instances.retain(|i| i.id != iid);
        self.definitions
            .retain(|d| self.instances.iter().any(|i| i.definition == d.id));
    }
    pub fn validate(&self) -> Result<()> {
        ensure!(
            self.version == 1,
            "Unsupported project version {}",
            self.version
        );
        ensure!(
            self.width.is_finite()
                && self.height.is_finite()
                && self.width > 0.0
                && self.height > 0.0,
            "Sheet dimensions must be positive and finite"
        );
        for v in [
            Some(self.margin),
            self.lead_in,
            self.lead_out,
            self.material.kerf,
            self.material.pierce_delay,
        ]
        .into_iter()
        .flatten()
        {
            ensure!(
                v.is_finite() && v >= 0.0,
                "Lengths and pierce delay must be finite and nonnegative"
            );
        }
        ensure!(
            self.gcode_deviation.is_finite() && self.gcode_deviation >= 0.,
            "G-code deviation must be finite and nonnegative"
        );
        ensure!(
            self.spot_mark_dwell.is_finite() && self.spot_mark_dwell >= 0.,
            "Spot mark dwell must be finite and nonnegative"
        );
        ensure!(
            [self.pierce_z, self.cutting_z]
                .into_iter()
                .flatten()
                .all(f64::is_finite),
            "Pierce and cutting Z heights must be finite"
        );
        ensure!(
            self.material
                .feed
                .is_none_or(|feed| feed.is_finite() && feed > 0.0),
            "Feed rate must be positive"
        );
        ensure!(
            self.machine.origin.finite()
                && self.machine.torch_power.is_finite()
                && self.machine.torch_power >= 0.0,
            "Invalid machine configuration"
        );
        let mut ids = std::collections::HashSet::new();
        for d in &self.definitions {
            ensure!(ids.insert(d.id), "Duplicate object ID");
            ensure!(
                d.pivot.finite()
                    && d.scale.is_finite()
                    && d.scale > 0.0
                    && d.scale_y
                        .is_none_or(|scale| scale.is_finite() && scale > 0.)
                    && d.rotation.is_finite()
                    && d.unit_scale.is_finite()
                    && d.unit_scale > 0.0,
                "Invalid part transform"
            );
            ensure!(d.projection.is_none_or(|p| p < 3), "Invalid projection");
            for c in &d.contours {
                ensure!(
                    c.vertices
                        .iter()
                        .all(|v| v.p.finite() && v.bulge.is_finite()),
                    "Nonfinite contour coordinates"
                );
            }
            for o in d.overrides.values() {
                ensure!(
                    o.start.is_none_or(P::finite)
                        && [o.lead_in, o.lead_out]
                            .into_iter()
                            .flatten()
                            .all(|n| n.is_finite() && n >= 0.0),
                    "Invalid contour override"
                );
            }
        }
        for i in &self.instances {
            ensure!(ids.insert(i.id), "Duplicate object ID");
            ensure!(
                self.definitions.iter().any(|d| d.id == i.definition),
                "Missing part definition"
            );
            ensure!(
                i.position.finite() && i.angle.is_finite(),
                "Invalid placement"
            );
        }
        ensure!(
            ids.iter().all(|id| *id < self.next_id),
            "Invalid next object ID"
        );
        for k in &self.keepouts {
            ensure!(
                k.min.finite() && k.max.finite() && k.min.x < k.max.x && k.min.y < k.max.y,
                "Invalid keep-out rectangle"
            );
        }
        Ok(())
    }
    pub fn missing_cutting_parameters(&self) -> Vec<&'static str> {
        let mut enabled = self.instances.iter().filter(|i| i.enabled).peekable();
        if enabled.peek().is_some()
            && enabled.all(|i| {
                let d = self.definition(i.definition);
                !d.contours.is_empty() && (0..d.contours.len()).all(|ci| d.is_spot_mark(ci))
            })
        {
            return vec![];
        }
        [
            ("kerf", self.material.kerf),
            ("feed rate", self.material.feed),
            ("pierce delay", self.material.pierce_delay),
            ("lead-in length", self.lead_in),
            ("lead-out length", self.lead_out),
        ]
        .into_iter()
        .filter_map(|(name, value)| value.is_none().then_some(name))
        .collect()
    }
    pub fn require_cutting_parameters(&self) -> Result<()> {
        self.validate()?;
        let missing = self.missing_cutting_parameters();
        ensure!(
            missing.is_empty(),
            "Enter cutting parameters: {}",
            missing.join(", ")
        );
        Ok(())
    }
    pub fn load(path: &Path) -> Result<Self> {
        let bytes = std::fs::read(path).context("Read project")?;
        if bytes.len() > 100_000_000 {
            bail!("Project exceeds 100 MB");
        }
        let p: Self = serde_json::from_slice(&bytes).context("Parse project")?;
        p.validate()?;
        Ok(p)
    }
    pub fn save(&self, path: &Path) -> Result<()> {
        self.validate()?;
        atomic_write(path, &serde_json::to_vec_pretty(self)?)
    }
}
pub fn atomic_write(path: &Path, data: &[u8]) -> Result<()> {
    use std::io::Write;
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let temp = parent.join(format!(
        ".{}.{}.tmp",
        path.file_name().unwrap_or_default().to_string_lossy(),
        std::process::id()
    ));
    let result = (|| -> Result<()> {
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)?;
        f.write_all(data)?;
        f.sync_all()?;
        std::fs::rename(&temp, path)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    result.with_context(|| format!("Write {}", path.display()))
}
