use std::{env, path::Path, process::Command};

fn output(program: &str, args: &[&str]) -> Option<String> {
    let output = Command::new(program).args(args).output().ok()?;
    output.status.success().then_some(())?;
    String::from_utf8(output.stdout).ok()
}

fn git(args: &[&str]) -> Option<String> {
    output("git", args)
}

fn watch(path: &str) {
    if !path.is_empty() {
        println!("cargo:rerun-if-changed={path}");
    }
}

fn main() {
    println!("cargo:rerun-if-env-changed=PLASMANEST_BUILD_TIME");
    watch("build.rs");
    if let Some(paths) = git(&[
        "ls-files",
        "--cached",
        "--others",
        "--exclude-standard",
        "-z",
    ]) {
        for path in paths.split('\0').filter(|path| Path::new(path).exists()) {
            watch(path);
        }
    } else {
        watch("src");
        watch("Cargo.toml");
    }
    for name in ["HEAD", "index", "packed-refs"] {
        if let Some(path) = git(&["rev-parse", "--git-path", name])
            && Path::new(path.trim_end()).exists()
        {
            watch(path.trim_end());
        }
    }
    if let Some(reference) = git(&["symbolic-ref", "-q", "HEAD"])
        && let Some(path) = git(&["rev-parse", "--git-path", reference.trim_end()])
        && Path::new(path.trim_end()).exists()
    {
        watch(path.trim_end());
    }

    let mut revision = git(&["rev-parse", "--verify", "HEAD"])
        .map(|s| s.trim_end().to_owned())
        .unwrap_or_else(|| "unknown".into());
    if git(&[
        "--no-optional-locks",
        "status",
        "--porcelain=v1",
        "--untracked-files=normal",
    ])
    .is_some_and(|status| !status.is_empty())
    {
        revision.push('*');
    }
    let time = env::var("PLASMANEST_BUILD_TIME")
        .ok()
        .or_else(|| output("date", &["-u", "+%Y-%m-%dT%H:%M:%SZ"]))
        .unwrap_or_else(|| "unknown".into());
    println!("cargo:rustc-env=PLASMANEST_GIT_REVISION={revision}");
    println!("cargo:rustc-env=PLASMANEST_BUILD_TIME={}", time.trim_end());
}
