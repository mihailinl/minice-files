//! minice-files: a fast file manager in the Minice glass style. See README.md for the design and the limits.
mod app;
mod devices;
mod dnd;
mod filemanager1;
mod info;
mod keys;
mod kind;
mod lister;
mod location;
mod menus;
mod model;
mod opener;
mod ops;
mod places;
mod portal;
mod properties;
mod recent;
mod script;
mod tabs;
#[cfg(test)]
mod testbus;
mod thumbnailers;
mod thumbs;
mod lang;
mod udisks;
mod ui;
mod uri;
mod view;
mod volumes;

use iced::{window, Color, Size};
use std::path::{Path, PathBuf};

fn usage() -> ! {
    eprintln!("usage: minice-files [DIR | FILE | URI] [--select FILE]... [--service] [--size WxH] [--script FILE] [--shots DIR]");
    eprintln!("       minice-files --portal          the file chooser portal backend (D-Bus activated)");
    std::process::exit(2)
}

/// The Wayland app id (also the .desktop file's name and the icon's).
const APP_ID: &str = "org.minice.Files";
/// The app id before 2026-12-11 (its KDE Rounded Corners exclusion is replaced by the new one).
const OLD_APP_ID: &str = "minice-files";

fn main() -> iced::Result {
    // the file chooser portal: the D-Bus service, and the dialog process it starts per request (src/portal/)
    match std::env::args().nth(1).as_deref() {
        Some("--portal") => std::process::exit(portal::serve_session()),
        Some("--chooser-ui") => std::process::exit(portal::dialog_process()),
        Some("--chooser-ui-kind") => {
            println!("minice");
            return Ok(());
        }
        _ => {}
    }
    let t0 = std::time::Instant::now();
    #[cfg(feature = "profile")]
    minice_glass::profile::from_env("MINICE_FILES_PPROF");
    // The renderer: wgpu where there is a GPU (iced falls back to tiny-skia by itself; ICED_BACKEND overrides). Both
    // keep the window's alpha for the blur behind it (glass's patched iced_wgpu and softbuffer). Scrolling is what
    // decided it: see the `wgpu` feature in Cargo.toml.
    // The font database scan is the slowest part of the first frame: start it now, in parallel with the Wayland
    // connection and the window; the renderer later finds it ready.
    if std::env::var_os("MINICE_FILES_NO_PREWARM").is_none() {
        std::thread::spawn(move || {
            let a = t0.elapsed();
            let _ = iced::advanced::graphics::text::font_system();
            if std::env::var_os("MINICE_FILES_TRACE").is_some() {
                eprintln!("minice-files trace: font database {:.1} ms (from {:.1} ms)", (t0.elapsed() - a).as_secs_f64() * 1000.0, a.as_secs_f64() * 1000.0);
            }
        });
    }
    let mut dir: Option<PathBuf> = None;
    let mut select: Vec<PathBuf> = Vec::new();
    let mut service = false;
    let mut script = std::env::var_os("MINICE_FILES_SCRIPT").map(PathBuf::from);
    let mut shots = std::env::var_os("MINICE_FILES_SHOTS").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
    let mut size: Option<Size> = None;
    let mut it = std::env::args().skip(1);
    while let Some(a) = it.next() {
        match a.as_str() {
            "--script" => script = Some(it.next().map(PathBuf::from).unwrap_or_else(|| usage())),
            "--shots" => shots = it.next().map(PathBuf::from).unwrap_or_else(|| usage()),
            "--size" => {
                let s = it.next().unwrap_or_else(|| usage());
                let (w, h) = s.split_once('x').unwrap_or_else(|| usage());
                size = Some(Size::new(w.parse().unwrap_or_else(|_| usage()), h.parse().unwrap_or_else(|_| usage())));
            }
            "--select" => select.push(it.next().map(|s| arg_path(&s)).unwrap_or_else(|| usage()).unwrap_or_else(|| usage())),
            // started by D-Bus activation of org.freedesktop.FileManager1 (filemanager1.rs)
            "--service" => service = true,
            "-h" | "--help" => usage(),
            s if s.starts_with("file://") || !s.starts_with('-') => dir = arg_path(s),
            _ => usage(),
        }
    }
    let (dir, select) = start_at(dir, select, |p| p.is_dir()).unwrap_or_else(|| (ops::trash::home_dir(), Vec::new()));
    if std::env::var_os("MINICE_FILES_TRACE").is_some() {
        ui::file_view::trace_start(t0);
    }
    // the size is chosen before the window exists (resizing after it opened breaks iced, see minice_glass::screen)
    let size = size.unwrap_or_else(|| ui::first_size(minice_glass::screen::smallest_logical_size().map(|(w, h)| Size::new(w as f32, h as f32))));
    minice_glass::kwin_effects::keep_own_frame_renamed(APP_ID, &[OLD_APP_ID]);
    let args = app::Args { dir, select, service, script, shots, chooser: None };
    run(args, size, Size::new(ui::MIN_W, ui::MIN_H))
}

/// Run Files' window: the file manager, or (with `args.chooser`) the file chooser dialog.
pub fn run(args: app::Args, size: Size, min_size: Size) -> iced::Result {
    let boot = std::cell::RefCell::new(Some(args));
    let application = iced::application(move || app::App::boot(boot.borrow_mut().take().expect("boot once")), app::App::update, app::App::view)
        .title(|a: &app::App| match a.chooser_ui() {
            Some(c) => c.title(),
            None => crate::lang::trf("{place} \u{2014} Files", &[("place", &a.title())]),
        })
        .subscription(app::App::subscription)
        .style(|a: &app::App, _| iced::theme::Style { background_color: Color::TRANSPARENT, text_color: a.glass.tokens.ink })
        .default_font(minice_glass::fonts::SANS)
        .window(window::Settings {
            size,
            min_size: Some(min_size),
            decorations: false,
            transparent: true,
            // blur is ours (minice_glass::window_fx): through the protocol the compositor offers
            blur: false,
            platform_specific: window::settings::PlatformSpecific { application_id: APP_ID.into(), ..Default::default() },
            ..Default::default()
        });
    minice_glass::fonts::load(application).run()
}

/// A path or `file://` URI from the command line, made absolute.
fn arg_path(s: &str) -> Option<PathBuf> {
    let p = if s.starts_with("file://") { uri::to_path(s)? } else { PathBuf::from(s) };
    Some(std::path::absolute(&p).unwrap_or(p))
}

/// The folder to open and the names to select in it: `--select FILE` opens FILE's folder with FILE selected (every
/// `--select` in that folder too); a FILE given as the location does the same; a folder opens itself.
fn start_at(dir: Option<PathBuf>, select: Vec<PathBuf>, is_dir: impl Fn(&Path) -> bool) -> Option<(PathBuf, Vec<String>)> {
    let named = |p: &Path| p.file_name().map(|n| n.to_string_lossy().into_owned());
    if let Some(first) = select.first() {
        let parent = first.parent()?.to_path_buf();
        let names = select.iter().filter(|p| p.parent() == Some(parent.as_path())).filter_map(|p| named(p)).collect();
        return Some((parent, names));
    }
    let dir = dir?;
    if is_dir(&dir) {
        return Some((dir, Vec::new()));
    }
    match (dir.parent(), named(&dir)) {
        (Some(parent), Some(name)) => Some((parent.to_path_buf(), vec![name])),
        _ => Some((dir, Vec::new())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(s: &str) -> PathBuf {
        PathBuf::from(s)
    }

    #[test]
    fn select_opens_the_folder_with_the_file_selected() {
        let dirs = |q: &Path| q == Path::new("/home/u/Downloads") || q == Path::new("/home/u");
        assert_eq!(start_at(None, vec![p("/home/u/Downloads/a.pdf")], dirs), Some((p("/home/u/Downloads"), vec!["a.pdf".into()])));
        // more than one: those in the first one's folder
        let two = vec![p("/home/u/Downloads/a.pdf"), p("/home/u/x.txt"), p("/home/u/Downloads/b.zip")];
        assert_eq!(start_at(Some(p("/home/u")), two, dirs), Some((p("/home/u/Downloads"), vec!["a.pdf".into(), "b.zip".into()])));
    }

    #[test]
    fn a_file_as_the_location_is_selected_in_its_folder() {
        let dirs = |q: &Path| q == Path::new("/home/u/Downloads");
        assert_eq!(start_at(Some(p("/home/u/Downloads")), vec![], dirs), Some((p("/home/u/Downloads"), vec![])));
        assert_eq!(start_at(Some(p("/home/u/Downloads/a.pdf")), vec![], dirs), Some((p("/home/u/Downloads"), vec!["a.pdf".into()])));
        assert_eq!(start_at(None, vec![], dirs), None);
    }

    #[test]
    fn command_line_uris_are_paths() {
        assert_eq!(arg_path("file:///home/u/My%20Files"), Some(p("/home/u/My Files")));
        assert_eq!(arg_path("/tmp/a"), Some(p("/tmp/a")));
    }
}
