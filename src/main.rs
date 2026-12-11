mod app;
mod desktop;
mod file_picker;
mod icons;
use anyhow::{Context, Result, bail};
use plasmanest::{cam, import, model::Project, nesting, settings::UserSettings};
use std::{
    path::PathBuf,
    sync::{Arc, atomic::AtomicBool},
};

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    if args == ["--version"] {
        println!("Plasmanest {}", plasmanest::BUILD_INFO);
        return Ok(());
    }
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!(
            "Plasmanest\nUsage: plasmanest [PROJECT.plasmanest | PART.stl/3mf/dxf/svg ...]\n       plasmanest --check PROJECT\n       plasmanest --export PROJECT OUTPUT.nc [--ignore-drc]\n       plasmanest --nest PROJECT OUTPUT.plasmanest [SECONDS]\n       plasmanest --import INPUT OUTPUT.plasmanest\n\nPortable, software-rendered X11 plasma CAM. Projects embed imported geometry."
        );
        return Ok(());
    }
    match args.first().map(String::as_str) {
        Some("--check") => {
            let p = Project::load(&PathBuf::from(
                args.get(1).context("Expected project path")?,
            ))?;
            let plan = cam::build(&p);
            for i in &plan.issues {
                println!(
                    "Part {:?}, contour {:?}: {}",
                    i.instance,
                    i.contour
                        .map(|c| i.instance.map_or(c + 1, |id| p.contour_number(id, c))),
                    i.message
                );
            }
            println!(
                "{} cuts; {} spot marks; {:.1} mm cutting; {} DRC issues",
                plan.cuts.len(),
                plan.spot_marks.len(),
                plan.length,
                plan.issues.len()
            );
            if !plan.valid() {
                bail!("DRC failed");
            }
            return Ok(());
        }
        Some("--export") => {
            let p = Project::load(&PathBuf::from(
                args.get(1).context("Expected project path")?,
            ))?;
            let plan = cam::build(&p);
            let output = args.get(2).context("Expected output G-code path")?;
            if !plan.valid() {
                for i in &plan.issues {
                    eprintln!("{}", i.message);
                }
            }
            let override_drc = match args.get(3).map(String::as_str) {
                None => false,
                Some("--ignore-drc") => true,
                Some(flag) => bail!("Unknown export option {flag}"),
            };
            let settings = UserSettings::load(&UserSettings::default_path())?;
            let code = cam::gcode_with_settings(&p, &plan, override_drc, &settings)?;
            plasmanest::model::atomic_write(&PathBuf::from(output), code.as_bytes())?;
            println!("Wrote {output}");
            return Ok(());
        }
        Some("--nest") => {
            let mut p = Project::load(&PathBuf::from(
                args.get(1).context("Expected project path")?,
            ))?;
            let output = args.get(2).context("Expected output project path")?;
            let seconds = args.get(3).map(|s| s.parse()).transpose()?.unwrap_or(10.);
            let r = nesting::nest(&p, seconds, Arc::new(AtomicBool::new(false)), None);
            p.instances = r.instances;
            p.save(&PathBuf::from(output))?;
            println!(
                "Placed {}/{} in {} attempts; envelope {:.1} mm²",
                r.placed, r.total, r.attempts, r.area
            );
            return Ok(());
        }
        Some("--import") => {
            let input = PathBuf::from(args.get(1).context("Expected input path")?);
            let output = PathBuf::from(args.get(2).context("Expected output project path")?);
            let mut p = Project::default();
            p.add_import(&input, import::load(&input, None, None)?);
            p.save(&output)?;
            println!("Wrote {}", output.display());
            return Ok(());
        }
        Some(a) if a.starts_with('-') => bail!("Unknown option {a}; use --help"),
        _ => {}
    }
    let mut app = app::App::new();
    for arg in args {
        app.open_path(PathBuf::from(arg));
    }
    desktop::run(|ui, close_requested| app.ui(ui, close_requested))
}
