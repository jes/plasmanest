//! Ask the desktop for a native chooser without linking a GUI toolkit.
use anyhow::{Context, Result, bail};
use std::{
    path::PathBuf,
    process::Command,
    sync::mpsc::{self, Receiver},
};

#[derive(Clone, Debug)]
pub enum Purpose {
    Open,
    Project(String),
    Gcode(String),
}
impl Purpose {
    fn title(&self) -> &str {
        match self {
            Self::Open => "Open project or import parts",
            Self::Project(_) => "Save Plasmanest project",
            Self::Gcode(_) => "Save GRBL G-code",
        }
    }
    fn filename(&self) -> Option<&str> {
        match self {
            Self::Open => None,
            Self::Project(s) | Self::Gcode(s) => Some(s),
        }
    }
    fn extension(&self) -> Option<&str> {
        match self {
            Self::Open => None,
            Self::Project(_) => Some("plasmanest"),
            Self::Gcode(_) => Some("nc"),
        }
    }
}

pub fn choose(
    purpose: Purpose,
    folder: PathBuf,
    window: u32,
) -> Receiver<Result<Option<Vec<PathBuf>>>> {
    let (tx, rx) = mpsc::channel();
    #[cfg(not(test))]
    std::thread::spawn(move || {
        let _ = tx.send(run(purpose, folder, window));
    });
    #[cfg(test)]
    {
        let _ = (purpose, folder, window, tx);
    }
    rx
}

fn command(tool: &str, purpose: &Purpose, folder: &std::path::Path, window: u32) -> Command {
    let path = folder.join(purpose.filename().unwrap_or(""));
    let mut cmd = Command::new(tool);
    if tool == "zenity" {
        cmd.args(["--file-selection", "--modal"])
            .arg(format!("--title={}", purpose.title()))
            .arg("--filename")
            .arg(path);
        if window != 0 {
            cmd.arg(format!("--attach={window}"));
        }
        match purpose {
            Purpose::Open => {
                cmd.args(["--multiple","--separator=\n"]).arg("--file-filter=Projects and parts | *.plasmanest *.pnest *.json *.stl *.STL *.3mf *.3MF *.dxf *.DXF *.svg *.SVG");
            }
            Purpose::Project(_) => {
                cmd.args(["--save", "--confirm-overwrite"])
                    .arg("--file-filter=Plasmanest projects | *.plasmanest");
            }
            Purpose::Gcode(_) => {
                cmd.args(["--save", "--confirm-overwrite"])
                    .arg("--file-filter=G-code | *.nc *.gcode *.tap");
            }
        }
        cmd.arg("--file-filter=All files | *");
    } else {
        cmd.args(["--title", purpose.title()]);
        if window != 0 {
            cmd.arg("--attach").arg(window.to_string());
        }
        if matches!(purpose, Purpose::Open) {
            cmd.args(["--getopenfilename"]).arg(path).arg("Projects and parts (*.plasmanest *.pnest *.json *.stl *.3mf *.dxf *.svg);;All files (*)").args(["--multiple","--separate-output"]);
        } else {
            cmd.arg("--getsavefilename")
                .arg(path)
                .arg(if matches!(purpose, Purpose::Project(_)) {
                    "Plasmanest projects (*.plasmanest)"
                } else {
                    "G-code (*.nc *.gcode *.tap)"
                });
        }
    }
    cmd
}
fn run(purpose: Purpose, folder: PathBuf, window: u32) -> Result<Option<Vec<PathBuf>>> {
    let folder = std::fs::canonicalize(&folder).unwrap_or(folder);
    for tool in ["zenity", "kdialog"] {
        match command(tool, &purpose, &folder, window).output() {
            Ok(output) if output.status.success() => {
                let text = String::from_utf8(output.stdout)
                    .context("File picker returned a non-UTF-8 path")?;
                let mut paths: Vec<PathBuf> = text
                    .trim_end_matches(['\n', '\r'])
                    .split('\n')
                    .filter(|p| !p.is_empty())
                    .map(PathBuf::from)
                    .collect();
                if paths.is_empty() {
                    return Ok(None);
                }
                if let Some(extension) = purpose.extension() {
                    if paths.len() != 1 {
                        bail!("Save dialog returned more than one filename");
                    }
                    if paths[0].extension().is_none() {
                        paths[0].set_extension(extension);
                        if paths[0].exists() {
                            let mut confirm = Command::new(tool);
                            if tool == "zenity" {
                                confirm
                                    .args(["--question", "--no-markup", "--title=Replace file?"])
                                    .arg(format!("--text=Replace {}?", paths[0].display()));
                            } else {
                                confirm
                                    .arg("--yesno")
                                    .arg(format!("Replace {}?", paths[0].display()));
                            }
                            if !confirm.status()?.success() {
                                return Ok(None);
                            }
                        }
                    }
                }
                return Ok(Some(paths));
            }
            Ok(output) if output.status.code() == Some(1) => return Ok(None),
            Ok(_) | Err(_) => continue,
        }
    }
    bail!("No working native file picker found. Install zenity or kdialog.")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn native_picker_supports_multiple_parts_and_overwrite_confirmation() {
        let _runner = run; // Check argument construction without opening a dialog.
        let open = command("zenity", &Purpose::Open, std::path::Path::new("/tmp"), 42);
        let args: Vec<_> = open
            .get_args()
            .map(|s| s.to_string_lossy().into_owned())
            .collect();
        assert!(args.contains(&"--multiple".into()));
        assert!(args.contains(&"--attach=42".into()));
        let save = command(
            "zenity",
            &Purpose::Gcode("part.nc".into()),
            std::path::Path::new("/tmp"),
            0,
        );
        assert!(save.get_args().any(|s| s == "--confirm-overwrite"));
    }
}
