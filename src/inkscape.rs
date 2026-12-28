//! Rasterizes the selection with Inkscape itself. Launching it is the slowest
//! step by far, so the latest renders are kept: changing a blur setting in the
//! live preview reuses the raster instead of rendering again.

use crate::Failure;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

const KEEP: usize = 4;
const MAX_AGE: Duration = Duration::from_secs(15 * 60);
const MAC_APP: &str = "/Applications/Inkscape.app/Contents/MacOS/inkscape";

pub struct Render {
    /// x, y, width, height in page pixels (96 per inch).
    pub rect: [f64; 4],
    pub png: Vec<u8>,
}

fn executable() -> PathBuf {
    if let Some(cmd) = std::env::var_os("INKSCAPE_COMMAND").filter(|c| !c.is_empty()) {
        return cmd.into();
    }
    // Normally Inkscape launched us: use that very copy.
    let parent = Command::new("/bin/ps")
        .args(["-o", "comm=", "-p", &std::os::unix::process::parent_id().to_string()])
        .output()
        .ok()
        .map(|o| PathBuf::from(String::from_utf8_lossy(&o.stdout).trim()))
        .filter(|p| p.is_absolute() && p.file_name().is_some_and(|n| n == "inkscape"));
    match parent {
        Some(p) => p,
        None if Path::new(MAC_APP).exists() => MAC_APP.into(),
        None => "inkscape".into(),
    }
}

fn load(dir: &Path, count: usize) -> Option<Vec<Render>> {
    let rects = std::fs::read_to_string(dir.join("rects")).ok()?;
    let v: Vec<f64> = rects.lines().filter_map(|l| l.parse().ok()).collect();
    if v.len() != count * 4 {
        return None;
    }
    v.chunks_exact(4)
        .enumerate()
        .map(|(i, r)| {
            Some(Render {
                rect: r.try_into().ok()?,
                png: std::fs::read(dir.join(format!("{i}.png"))).ok()?,
            })
        })
        .collect()
}

/// Drop everything but the most recent fresh renders.
fn prune(root: &Path) {
    let Ok(entries) = std::fs::read_dir(root) else { return };
    let mut dirs: Vec<_> = entries
        .flatten()
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .collect();
    dirs.sort_by(|a, b| b.0.cmp(&a.0));
    for (i, (time, path)) in dirs.into_iter().enumerate() {
        if i >= KEEP || time.elapsed().is_ok_and(|age| age > MAX_AGE) {
            let _ = std::fs::remove_dir_all(path);
        }
    }
}

pub fn render(svg: &str, ids: &[&str], dpi: f64, cache: bool) -> Result<Vec<Render>, Failure> {
    let io = |e: std::io::Error| Failure::Render(e.to_string());
    let root = std::env::temp_dir().join("blurscape-cache");
    prune(&root);
    let mut hash = DefaultHasher::new();
    (svg, dpi.to_bits(), env!("CARGO_PKG_VERSION")).hash(&mut hash);
    let dir = root.join(format!("{:016x}", hash.finish()));
    if cache && let Some(hit) = load(&dir, ids.len()) {
        return Ok(hit);
    }

    // Work in a private directory and publish it by rename, so a cancelled
    // or concurrent preview never leaves a half-written entry.
    let tmp = root.join(format!("tmp-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(&tmp).map_err(io)?;
    let result = run(svg, ids, dpi, &tmp);
    if cache && result.is_ok() {
        let _ = std::fs::remove_file(tmp.join("work.svg"));
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::rename(&tmp, &dir);
    }
    let _ = std::fs::remove_dir_all(&tmp);
    result
}

fn run(svg: &str, ids: &[&str], dpi: f64, dir: &Path) -> Result<Vec<Render>, Failure> {
    let io = |e: std::io::Error| Failure::Render(e.to_string());
    let work = dir.join("work.svg");
    std::fs::write(&work, svg).map_err(io)?;
    let mut actions = format!(
        "export-id-only;export-dpi:{dpi};export-background-opacity:0;export-png-compression:1;"
    );
    for (i, id) in ids.iter().enumerate() {
        // Relative file name: action arguments cannot contain ';' or ':'.
        actions += &format!(
            "select-clear;select-by-id:{id};query-x;query-y;query-width;query-height;\
             export-id:{id};export-filename:{i}.png;export-do;"
        );
    }
    let out = Command::new(executable())
        .arg("work.svg")
        .arg(format!("--actions={actions}"))
        .current_dir(dir)
        // Keeps the child from handing the job to the running instance.
        .env("SELF_CALL", "true")
        .stdin(Stdio::null())
        .output()
        .map_err(io)?;
    let stdout = String::from_utf8_lossy(&out.stdout);
    let rects: Vec<&str> =
        stdout.lines().map(str::trim).filter(|l| l.parse::<f64>().is_ok()).collect();
    std::fs::write(dir.join("rects"), rects.join("\n")).map_err(io)?;
    load(dir, ids.len()).ok_or_else(|| {
        let err = String::from_utf8_lossy(&out.stderr);
        Failure::Render(err.chars().take(500).collect())
    })
}
