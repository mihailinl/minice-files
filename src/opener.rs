//! How Files opens things: a file with the desktop's default app (`xdg-open`), "Open with" through the desktop's own
//! chooser (the OpenURI portal), a terminal in a folder.
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub fn find_on_path(name: &str) -> Option<PathBuf> {
    std::env::split_paths(&std::env::var_os("PATH")?).map(|d| d.join(name)).find(|p| p.is_file())
}

/// Opens `path` with the desktop's default app and waits for the launcher. Returns the toast to show afterwards
/// (empty: none).
pub fn open(path: &Path) -> String {
    let ok = Command::new("xdg-open").arg(path).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status().map(|s| s.success()).unwrap_or(false);
    if ok { String::new() } else { "No app is set to open this kind of file".into() }
}

fn file_name(path: &Path) -> String {
    path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// "Open with": the desktop's own app chooser through the XDG OpenURI portal (`OpenFile` with `ask`), so KDE and
/// GNOME each show their dialog. Blocking (a D-Bus round trip): call on a worker. Returns a message for a toast, or
/// an empty string.
pub fn open_with(path: &Path) -> String {
    use std::collections::HashMap;
    use std::os::fd::AsFd;
    use zbus::zvariant::{Fd, Value};
    let Ok(file) = std::fs::File::open(path) else { return format!("Could not open {}", file_name(path)) };
    let Ok(bus) = zbus::blocking::Connection::session() else { return "No desktop portal to choose an app".into() };
    let Ok(proxy) = zbus::blocking::Proxy::new(&bus, "org.freedesktop.portal.Desktop", "/org/freedesktop/portal/desktop", "org.freedesktop.portal.OpenURI") else {
        return "No desktop portal to choose an app".into();
    };
    let mut opts: HashMap<&str, Value> = HashMap::new();
    opts.insert("ask", Value::from(true));
    match proxy.call::<_, _, zbus::zvariant::OwnedObjectPath>("OpenFile", &("", Fd::from(file.as_fd()), opts)) {
        Ok(_) => String::new(),
        Err(_) => "No desktop portal to choose an app".into(),
    }
}

/// Terminals tried in order for "Terminal" / "Open terminal here": `$TERMINAL`, then the desktops' own and common ones.
pub const TERMINALS: &[&str] = &["konsole", "gnome-terminal", "kgx", "ptyxis", "kitty", "alacritty", "foot", "wezterm", "xfce4-terminal", "xterm"];

/// The terminal command to start in `dir`: (program, args). Every terminal here starts in its working directory.
pub fn terminal_command(env_terminal: Option<&str>, find: impl Fn(&str) -> Option<PathBuf>) -> Option<PathBuf> {
    env_terminal.filter(|t| !t.is_empty()).and_then(|t| if t.contains('/') { Some(PathBuf::from(t)) } else { find(t) }).or_else(|| TERMINALS.iter().find_map(|t| find(t)))
}

pub fn open_terminal(dir: &Path) -> String {
    let env = std::env::var("TERMINAL").ok();
    match terminal_command(env.as_deref(), find_on_path) {
        Some(exe) => match Command::new(exe).current_dir(dir).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn() {
            Ok(_) => String::new(),
            Err(_) => "Could not start a terminal".into(),
        },
        None => "No terminal app found".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terminal_choice() {
        let only = |names: &'static [&'static str]| move |n: &str| names.contains(&n).then(|| PathBuf::from("/usr/bin").join(n));
        assert_eq!(terminal_command(Some("foot"), only(&["foot", "konsole"])), Some(PathBuf::from("/usr/bin/foot")));
        assert_eq!(terminal_command(None, only(&["kitty", "konsole"])), Some(PathBuf::from("/usr/bin/konsole")), "the desktop's own first");
        assert_eq!(terminal_command(Some("/opt/t/term"), only(&[])), Some(PathBuf::from("/opt/t/term")));
        assert_eq!(terminal_command(Some(""), only(&["xterm"])), Some(PathBuf::from("/usr/bin/xterm")));
        assert_eq!(terminal_command(None, only(&[])), None);
    }
}
