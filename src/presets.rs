//! User-saved cutting settings. Loading the library never selects a preset.
use crate::{
    model::{Material, Project, atomic_write},
    settings::config_path,
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Preset {
    pub material: Material,
    pub lead_in: f64,
    pub lead_out: f64,
    pub pierce_z: Option<f64>,
    pub cutting_z: Option<f64>,
}
impl Preset {
    pub fn apply(&self, project: &mut Project) {
        project.material = self.material.clone();
        project.lead_in = Some(self.lead_in);
        project.lead_out = Some(self.lead_out);
        project.pierce_z = self.pierce_z;
        project.cutting_z = self.cutting_z;
    }
    fn validate(&self) -> Result<()> {
        ensure!(
            !self.material.name.trim().is_empty(),
            "Give the preset a name"
        );
        let mut project = Project::default();
        self.apply(&mut project);
        project.require_cutting_parameters()
    }
}

pub struct Store {
    path: PathBuf,
    pub presets: Vec<Preset>,
}
impl Store {
    pub fn default_path() -> PathBuf {
        config_path("presets.json")
    }
    pub fn empty(path: PathBuf) -> Self {
        Self {
            path,
            presets: vec![],
        }
    }
    pub fn load(path: PathBuf) -> Result<Self> {
        let bytes = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Self::empty(path)),
            Err(e) => return Err(e).context("Read cutting presets"),
        };
        let presets: Vec<Preset> =
            serde_json::from_slice(&bytes).context("Parse cutting presets")?;
        for preset in &presets {
            preset.validate().context("Invalid cutting preset")?;
        }
        Ok(Self { path, presets })
    }
    pub fn save(&mut self, project: &Project) -> Result<()> {
        project.require_cutting_parameters()?;
        let preset = Preset {
            material: project.material.clone(),
            lead_in: project.lead_in.unwrap(),
            lead_out: project.lead_out.unwrap(),
            pierce_z: project.pierce_z,
            cutting_z: project.cutting_z,
        };
        preset.validate()?;
        let mut presets = self.presets.clone();
        if let Some(i) = presets
            .iter()
            .position(|p| p.material.name == preset.material.name)
        {
            presets[i] = preset;
        } else {
            presets.push(preset);
        }
        self.persist(presets)
    }
    pub fn delete(&mut self, index: usize) -> Result<()> {
        ensure!(index < self.presets.len(), "Preset no longer exists");
        let mut presets = self.presets.clone();
        presets.remove(index);
        self.persist(presets)
    }
    fn persist(&mut self, presets: Vec<Preset>) -> Result<()> {
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent).context("Create preset directory")?;
        }
        atomic_write(&self.path, &serde_json::to_vec_pretty(&presets)?)?;
        self.presets = presets;
        Ok(())
    }
}
