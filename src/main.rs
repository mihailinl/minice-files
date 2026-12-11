//! minice-files: the MiniceOS file manager. See README.md for the design and the limits.
mod app;
mod kind;
mod lister;
mod model;
mod opener;
mod ops;
mod places;
mod sidebar;
mod thumbs;
mod ui;
mod view;

use iced::{window, Color, Size};
use std::path::PathBuf;

fn usage() -> ! {
    eprintln!("usage: minice-files [DIR] [--root DIR] [--script FILE] [--shots DIR] [--size WxH]");
    std::process::exit(2)
}

fn main() -> iced::Result {
    let t0 = std::time::Instant::now();
    // Renderer by measurement (README "Renderer"): tiny-skia keeps PSS near 25 MB against about 110 MB for wgpu
    // and holds the display rate scrolling 100k entries; the vendored tiny-skia redraws only damage. ICED_BACKEND
    // still overrides; pick_renderer keeps its EGL check for wgpu.
    if std::env::var_os("ICED_BACKEND").is_none() {
        // SAFETY: first thing in main, no other threads yet.
        unsafe { std::env::set_var("ICED_BACKEND", "tiny-skia") };
    }
    minice_ui::sys::pick_renderer();
    minice_ui::autotrim::start();
    // The font database scan (fontdb over every system font: about 1,400 files on a typical KDE desktop) is the
    // slowest part of the first frame. Start it now on a thread, in parallel with the Wayland connection and the
    // window; the renderer later finds it ready (or waits on the same OnceLock, never scanning twice).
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
    let mut script = std::env::var_os("MINICE_FILES_SCRIPT").map(PathBuf::from);
    let mut shots = std::env::var_os("MINICE_FILES_SHOTS").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
    let mut size = sidebar::DEFAULT_SIZE;
    let mut size_given = false;
    let mut it = std::env::args().skip(1);
    while let Some(a) = it.next() {
        match a.as_str() {
            "--root" => dir = Some(it.next().map(PathBuf::from).unwrap_or_else(|| usage())),
            "--script" => script = Some(it.next().map(PathBuf::from).unwrap_or_else(|| usage())),
            "--shots" => shots = it.next().map(PathBuf::from).unwrap_or_else(|| usage()),
            "--size" => {
                let s = it.next().unwrap_or_else(|| usage());
                let (w, h) = s.split_once('x').unwrap_or_else(|| usage());
                size_given = true;
                size = Size::new(w.parse().unwrap_or_else(|_| usage()), h.parse().unwrap_or_else(|_| usage()));
            }
            "-h" | "--help" => usage(),
            s if s.starts_with("file://") => dir = app::uri_to_path(s),
            s if !s.starts_with('-') => dir = Some(PathBuf::from(s)),
            _ => usage(),
        }
    }
    let dir = dir.map(|d| std::path::absolute(&d).unwrap_or(d)).unwrap_or_else(ops::trash::home_dir);
    // In MiniceOS the compositor clips the corners, draws the shadow and blurs behind `minice-files`
    // (blur_windows); elsewhere (KDE) we draw the corners and ask KWin for blur.
    let in_minice = std::env::var_os("MINICE_FILES_FORCE_MINICE").is_some() || under_minice_comp();
    let glass = std::env::var("MINICE_FILES_GLASS").map(|v| v != "0").unwrap_or(true);
    if std::env::var_os("MINICE_FILES_TRACE").is_some() {
        ui::file_view::trace_start(t0);
        eprintln!("minice-files trace: under minice-comp: {in_minice}");
    }
    if !size_given {
        // a share of the screen, chosen before the window exists (resizing it after it opened breaks iced, see
        // minice_ui::screen)
        let screen = minice_ui::screen::smallest_logical_size().map(|(w, h)| Size::new(w as f32, h as f32));
        size = sidebar::first_size(screen);
    }
    let args = app::Args { dir, script, shots, glass, in_minice };
    let boot = std::cell::RefCell::new(Some(args));
    iced::application(move || app::App::boot(boot.borrow_mut().take().expect("boot once")), app::App::update, app::App::view)
        .title(|a: &app::App| format!("{} \u{2014} Files", a.title()))
        .subscription(app::App::subscription)
        .theme(|_: &app::App| minice_ui::theme::theme())
        .style(|_: &app::App, _| iced::theme::Style { background_color: Color::TRANSPARENT, text_color: minice_ui::theme::TEXT })
        .default_font(minice_ui::theme::FONT)
        .window(window::Settings {
            size,
            min_size: Some(sidebar::MIN_SIZE),
            decorations: false,
            transparent: true,
            // blur is ours (minice_ui::window_fx): only behind the sidebar, and through the protocol KWin offers
            blur: false,
            platform_specific: window::settings::PlatformSpecific { application_id: "minice-files".into(), ..Default::default() },
            ..Default::default()
        })
        .run()
}

/// Whether our Wayland display is minice-comp's: it publishes its socket name next to its IPC socket. (The IPC
/// socket alone also exists when minice-comp runs nested inside KDE, and KDE's clients must still draw their own
/// corners, shadow and blur.)
fn under_minice_comp() -> bool {
    let Some(rt) = std::env::var_os("XDG_RUNTIME_DIR") else { return false };
    let published = std::fs::read_to_string(PathBuf::from(&rt).join("minice/wayland-display")).ok();
    same_display(std::env::var_os("WAYLAND_DISPLAY").as_deref(), published.as_deref(), std::path::Path::new(&rt))
}

fn same_display(ours: Option<&std::ffi::OsStr>, published: Option<&str>, runtime: &std::path::Path) -> bool {
    let Some(p) = published.map(str::trim).filter(|p| !p.is_empty()) else { return false };
    let ours = PathBuf::from(ours.unwrap_or("wayland-0".as_ref()));
    let abs = |x: &std::path::Path| if x.is_absolute() { x.to_path_buf() } else { runtime.join(x) };
    abs(&ours) == abs(std::path::Path::new(p))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn minice_only_when_our_display_is_the_one_minice_comp_serves() {
        let rt = std::path::Path::new("/run/user/1000");
        // KDE on wayland-0 with a nested minice-comp on wayland-1: not MiniceOS
        assert!(!same_display(Some("wayland-0".as_ref()), Some("wayland-1"), rt));
        assert!(same_display(Some("wayland-1".as_ref()), Some("wayland-1\n"), rt));
        assert!(same_display(None, Some("wayland-0"), rt));
        assert!(same_display(Some("/run/user/1000/wayland-1".as_ref()), Some("wayland-1"), rt));
        assert!(!same_display(Some("wayland-1".as_ref()), None, rt), "an older minice-comp publishes nothing");
    }
}
