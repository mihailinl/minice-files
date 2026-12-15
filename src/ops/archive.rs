//! Compress: the selected items into one archive next to them, with the system's `zip` (links kept as links), or
//! `tar` + gzip when there is no `zip`. The archive gets a free name ("name.zip", "name 2.zip"); a cancelled or failed
//! run removes only the archive it was writing.
use crate::lang::tr;
use super::{naming, Ctx, Report, Undo};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    Zip,
    TarGz,
}

/// The archive's path for these items (all in one folder): "<stem>.zip" for one item, "Archive.zip" for several.
pub fn archive_path(items: &[PathBuf], tool: Tool) -> Option<PathBuf> {
    let dir = items.first()?.parent()?;
    let ext = match tool {
        Tool::Zip => ".zip",
        Tool::TarGz => ".tar.gz",
    };
    let stem = if items.len() == 1 {
        let name = items[0].file_name()?.to_string_lossy().into_owned();
        let is_dir = std::fs::symlink_metadata(&items[0]).map(|m| m.is_dir()).unwrap_or(false);
        naming::split_ext(&name, is_dir).0.to_string()
    } else {
        tr("Archive").to_string()
    };
    let name = format!("{stem}{ext}");
    let first = dir.join(&name);
    Some(if std::fs::symlink_metadata(&first).is_err() { first } else { naming::keep_both_name(dir, &name, false) })
}

fn tool(find: impl Fn(&str) -> Option<PathBuf>) -> Option<(Tool, PathBuf)> {
    find("zip").map(|p| (Tool::Zip, p)).or_else(|| find("tar").map(|p| (Tool::TarGz, p)))
}

pub fn compress(items: &[PathBuf], ctx: &mut Ctx) -> Report {
    let mut report = Report::default();
    let Some((tool, exe)) = tool(crate::opener::find_on_path) else {
        report.errors.push((items.first().cloned().unwrap_or_default(), tr("no zip or tar on this system").into()));
        return report;
    };
    let Some(dest) = archive_path(items, tool) else { return report };
    let dir = dest.parent().map(Path::to_path_buf).unwrap_or_default();
    let names: Vec<_> = items.iter().filter(|p| p.parent() == Some(dir.as_path())).filter_map(|p| p.file_name().map(|n| n.to_os_string())).collect();
    let mut cmd = Command::new(exe);
    match tool {
        Tool::Zip => cmd.args(["-q", "-r", "-y"]).arg(&dest).arg("--"),
        Tool::TarGz => cmd.arg("-czf").arg(&dest).arg("--"),
    };
    ctx.progress.preparing.store(true, std::sync::atomic::Ordering::Relaxed);
    let child = cmd.args(&names).current_dir(&dir).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
    let mut child = match child {
        Ok(c) => c,
        Err(e) => {
            report.errors.push((dest, super::io_msg(&e)));
            return report;
        }
    };
    loop {
        match child.try_wait() {
            Ok(Some(st)) if st.success() => {
                report.done.push(dest.clone());
                report.undo = Some(Undo::Created(vec![dest]));
                return report;
            }
            Ok(Some(_)) | Err(_) => break,
            Ok(None) if ctx.cancelled() => {
                let _ = child.kill();
                let _ = child.wait();
                report.cancelled = true;
                break;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(40)),
        }
    }
    let _ = std::fs::remove_file(&dest);
    if !report.cancelled {
        report.errors.push((dest, tr("could not compress").into()));
    }
    report
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ops::testutil::tempdir;
    use crate::ops::trash::Trash;

    #[test]
    fn names() {
        let d = tempdir("archname");
        std::fs::create_dir(d.join("Geist")).unwrap();
        std::fs::write(d.join("a.txt"), "x").unwrap();
        assert_eq!(archive_path(&[d.join("Geist")], Tool::Zip), Some(d.join("Geist.zip")));
        assert_eq!(archive_path(&[d.join("a.txt")], Tool::TarGz), Some(d.join("a.tar.gz")));
        assert_eq!(archive_path(&[d.join("a.txt"), d.join("Geist")], Tool::Zip), Some(d.join("Archive.zip")));
        std::fs::write(d.join("Geist.zip"), "taken").unwrap();
        assert_eq!(archive_path(&[d.join("Geist")], Tool::Zip), Some(d.join("Geist 2.zip")));
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn compresses_next_to_the_items() {
        if tool(crate::opener::find_on_path).is_none() {
            return; // neither zip nor tar here
        }
        let d = tempdir("archive");
        std::fs::create_dir(d.join("docs")).unwrap();
        std::fs::write(d.join("docs/readme"), "hello").unwrap();
        let mut ctx = Ctx::new(Trash::at(d.join(".trash")), Box::new(|_: &crate::ops::Conflict| crate::ops::Answer { choice: crate::ops::Choice::Skip, apply_to_all: false }));
        let r = compress(&[d.join("docs")], &mut ctx);
        assert!(r.errors.is_empty(), "{:?}", r.errors);
        let made = r.done.first().unwrap();
        assert!(made.starts_with(&d) && std::fs::metadata(made).unwrap().len() > 0);
        assert!(d.join("docs/readme").exists(), "the originals stay");
        std::fs::remove_dir_all(d).unwrap();
    }
}
