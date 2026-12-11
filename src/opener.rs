//! How Files opens a file. An Android app (`.apk`) goes to the system's installer, `minice-apk-install` (phone
//! images: it installs the app into Android and opens it), and its one-line answer becomes the toast. Everything
//! else goes to `minice-bridge open` when it is installed: the one "Open with" sheet for Linux and Android apps
//! (docs/android-bridge.md), which keeps the desktop's default app when no Android app handles the type. Without it,
//! `xdg-open`.
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

#[derive(Debug, PartialEq)]
pub enum Opener {
    /// Install an Android app with this program.
    Install(PathBuf),
    /// Linux or Android app, through the bridge's sheet (this program).
    Bridge(PathBuf),
    /// The desktop's default app for the file.
    Default,
}

pub const APK_INSTALLER: &str = "minice-apk-install";
pub const BRIDGE: &str = "minice-bridge";

/// The opener for `path`; `find` looks a program up on `PATH`.
pub fn opener_for(path: &Path, find: impl Fn(&str) -> Option<PathBuf>) -> Opener {
    let apk = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("apk"));
    if let Some(p) = apk.then(|| find(APK_INSTALLER)).flatten() {
        return Opener::Install(p);
    }
    match find(BRIDGE) {
        Some(p) => Opener::Bridge(p),
        None => Opener::Default,
    }
}

pub fn find_on_path(name: &str) -> Option<PathBuf> {
    std::env::split_paths(&std::env::var_os("PATH")?).map(|d| d.join(name)).find(|p| p.is_file())
}

/// The toast shown while the opener runs, if any.
pub fn busy_text(opener: &Opener, path: &Path) -> Option<String> {
    match opener {
        Opener::Install(_) => Some(format!("Installing {}…", file_name(path))),
        Opener::Bridge(_) | Opener::Default => None,
    }
}

/// Runs the opener and waits for it. Returns the toast to show afterwards (empty: none).
pub fn open(opener: &Opener, path: &Path) -> String {
    match opener {
        Opener::Install(exe) => {
            let out = Command::new(exe).arg(path).stdin(Stdio::null()).stderr(Stdio::null()).output();
            match out {
                Ok(o) => install_result(o.status.success(), &String::from_utf8_lossy(&o.stdout), path),
                Err(_) => format!("Could not install {}", file_name(path)),
            }
        }
        Opener::Bridge(exe) => {
            // 0 opened, 2 the user closed the sheet, else one line saying what went wrong
            let out = Command::new(exe).arg("open").arg(path).stdin(Stdio::null()).stderr(Stdio::null()).output();
            match out {
                Ok(o) if o.status.success() || o.status.code() == Some(2) => String::new(),
                Ok(o) => String::from_utf8_lossy(&o.stdout).lines().map(str::trim).filter(|l| !l.is_empty()).last().map(str::to_string).unwrap_or_else(|| format!("Could not open {}", file_name(path))),
                Err(_) => format!("Could not open {}", file_name(path)),
            }
        }
        Opener::Default => {
            let ok = Command::new("xdg-open").arg(path).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status().map(|s| s.success()).unwrap_or(false);
            if ok { String::new() } else { "No app is set to open this kind of file".into() }
        }
    }
}

/// The installer prints one line, "Installed <app>" or what went wrong; a silent failure still says something.
fn install_result(success: bool, stdout: &str, path: &Path) -> String {
    let line = stdout.lines().map(str::trim).filter(|l| !l.is_empty()).last().unwrap_or("");
    match (success, line.is_empty()) {
        (_, false) => line.to_string(),
        (true, true) => format!("Installed {}", file_name(path)),
        (false, true) => format!("Could not install {}", file_name(path)),
    }
}

fn file_name(path: &Path) -> String {
    path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(name: &str) -> Option<PathBuf> {
        Some(PathBuf::from("/usr/bin").join(name))
    }

    #[test]
    fn apk_goes_to_the_installer_when_there_is_one() {
        assert_eq!(opener_for(Path::new("/home/u/Downloads/app.apk"), found), Opener::Install("/usr/bin/minice-apk-install".into()));
        assert_eq!(opener_for(Path::new("/x/App.APK"), found), Opener::Install("/usr/bin/minice-apk-install".into()));
        // no Android on this system (the desktop image): the default app, like any file
        assert_eq!(opener_for(Path::new("/x/app.apk"), |_| None), Opener::Default);
        // anything else: the bridge's sheet when it is installed, else the default app
        assert_eq!(opener_for(Path::new("/x/notes.txt"), found), Opener::Bridge("/usr/bin/minice-bridge".into()));
        assert_eq!(opener_for(Path::new("/x/apk"), found), Opener::Bridge("/usr/bin/minice-bridge".into()));
        assert_eq!(opener_for(Path::new("/x/notes.txt"), |_| None), Opener::Default);
    }

    #[test]
    fn busy_toast_only_for_installs() {
        let p = Path::new("/x/F-Droid.apk");
        assert_eq!(busy_text(&opener_for(p, found), p).as_deref(), Some("Installing F-Droid.apk…"));
        assert_eq!(busy_text(&Opener::Default, p), None);
    }

    #[test]
    fn install_result_is_the_last_line_or_a_fallback() {
        let p = Path::new("/x/a.apk");
        assert_eq!(install_result(true, "Installed Wikipedia\n", p), "Installed Wikipedia");
        assert_eq!(install_result(false, "Android is not running\n", p), "Android is not running");
        assert_eq!(install_result(false, "", p), "Could not install a.apk");
        assert_eq!(install_result(true, "\n", p), "Installed a.apk");
    }
}
