use crate::model::atomic_write;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(default)]
pub struct UserSettings {
    pub torch_on: String,
    pub torch_off: String,
    pub between_contours: String,
    pub contour_probing: bool,
    pub contour_probe_spacing: f64,
}

impl Default for UserSettings {
    fn default() -> Self {
        Self {
            torch_on: String::new(),
            torch_off: String::new(),
            between_contours: String::new(),
            contour_probing: true,
            contour_probe_spacing: 50.,
        }
    }
}

impl UserSettings {
    pub fn default_path() -> PathBuf {
        config_path("settings.json")
    }

    pub fn load(path: &Path) -> Result<Self> {
        let bytes = match std::fs::read(path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Self::default());
            }
            Err(error) => return Err(error).with_context(|| format!("Read {}", path.display())),
        };
        let settings: Self =
            serde_json::from_slice(&bytes).with_context(|| format!("Parse {}", path.display()))?;
        settings.validate()?;
        Ok(settings)
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        self.validate()?;
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("Create {}", parent.display()))?;
        }
        atomic_write(path, &serde_json::to_vec_pretty(self)?)
    }

    pub(crate) fn validate(&self) -> Result<()> {
        ensure!(
            self.contour_probe_spacing.is_finite() && self.contour_probe_spacing > 0.,
            "Contour probe spacing must be positive and finite"
        );
        Ok(())
    }
}

pub(crate) fn config_path(file: &str) -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| {
            std::env::var_os("HOME")
                .map(PathBuf::from)
                .unwrap_or_default()
                .join(".config")
        })
        .join("plasmanest")
        .join(file)
}
