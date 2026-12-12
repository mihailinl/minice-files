//! Thumbnails through the freedesktop thumbnail cache (`$XDG_CACHE_HOME/thumbnails/normal`, 128 px PNG
//! named md5(uri), with Thumb::URI and Thumb::MTime), so KDE/GNOME and we share them both ways.
//!
//! A small pool of low-priority threads works a queue that the UI REPLACES with the currently visible
//! items each time the view scrolls: whatever scrolled away is dropped before it is decoded.
//!
//! Where a preview comes from ([`Source`]): the shared cache first (whatever KDE or GNOME already made is free:
//! `normal`, `large`, `x-large`, `xx-large`), then pictures we decode ourselves (PNG, JPEG, GIF, WebP), then the
//! system's thumbnailers ([`crate::thumbnailers`]: videos, audio covers, AVIF/HEIF, SVG, PDFs, office files). A
//! `.desktop` launcher shows its app's icon from the icon theme instead ([`Preview::Icon`]).
use md5::{Digest, Md5};
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC};
use std::collections::VecDeque;
use std::fs;
use std::io::{Cursor, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};

pub const SIZE: u32 = 128;
/// Bigger images are not decoded (memory and time).
const MAX_FILE: u64 = 80 << 20;
const MAX_PIXELS: u64 = 64_000_000;

const URI_SET: &AsciiSet = &NON_ALPHANUMERIC.remove(b'/').remove(b'-').remove(b'_').remove(b'.').remove(b'~');

/// `file://` URI of a path, from its raw bytes (a non-UTF-8 name stays exact: drag-out, clipboard, thumbnails).
/// The middle square of an RGBA image (tiles are square; a thumbnail fills its tile like CSS `cover`); with `top` the
/// square at the top (a document page shows its heading, not its middle).
pub fn crop_square(w: u32, h: u32, px: Vec<u8>, top: bool) -> (u32, u32, Vec<u8>) {
    if w == h || w == 0 || h == 0 || px.len() != (w * h * 4) as usize {
        return (w, h, px);
    }
    let s = w.min(h);
    let (x0, y0) = ((w - s) / 2, if top { 0 } else { (h - s) / 2 });
    let mut out = Vec::with_capacity((s * s * 4) as usize);
    for y in y0..y0 + s {
        let start = ((y * w + x0) * 4) as usize;
        out.extend_from_slice(&px[start..start + (s * 4) as usize]);
    }
    (s, s, out)
}

pub fn uri_for(path: &Path) -> String {
    use std::os::unix::ffi::OsStrExt;
    format!("file://{}", percent_encoding::percent_encode(path.as_os_str().as_bytes(), URI_SET))
}

#[derive(Clone, Debug)]
pub struct Cache {
    pub root: PathBuf,
}

impl Cache {
    pub fn from_env() -> Self {
        let base = std::env::var_os("XDG_CACHE_HOME").map(PathBuf::from).filter(|p| p.is_absolute()).unwrap_or_else(|| crate::ops::trash::home_dir().join(".cache"));
        Self { root: base.join("thumbnails") }
    }

    fn name(uri: &str) -> String {
        let d = Md5::digest(uri.as_bytes());
        let mut s = String::with_capacity(36);
        for b in d {
            s.push_str(&format!("{b:02x}"));
        }
        s.push_str(".png");
        s
    }

    pub fn path_normal(&self, uri: &str) -> PathBuf {
        self.root.join("normal").join(Self::name(uri))
    }
    fn path_fail(&self, uri: &str) -> PathBuf {
        self.root.join("fail/minice-files-1").join(Self::name(uri))
    }

    /// A valid cached thumbnail for (uri, mtime): RGBA pixels.
    pub fn lookup(&self, uri: &str, mtime: i64) -> Option<Rgba> {
        let name = Self::name(uri);
        for p in ["normal", "large", "x-large", "xx-large"].map(|d| self.root.join(d).join(&name)) {
            if let Some(t) = read_valid(&p, uri, mtime) {
                return Some(t);
            }
        }
        None
    }

    fn failed(&self, uri: &str, mtime: i64) -> bool {
        read_meta(&self.path_fail(uri)).map(|(u, m)| u == uri && m == mtime).unwrap_or(false)
    }

    /// A thumbnail from a system thumbnailer (video frame, cover art, PDF page...), stored like our own.
    pub fn generate_external(&self, path: &Path, uri: &str, mtime: i64, size: u64) -> Option<Rgba> {
        self.make(path, uri, mtime, size, |p| self.external(p, uri))
    }

    /// A picture: decoded here, else (a type our decoders lack, e.g. AVIF) by a system thumbnailer.
    pub fn generate_picture(&self, path: &Path, uri: &str, mtime: i64, size: u64) -> Option<Rgba> {
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        self.make(path, uri, mtime, size, |p| decode_scaled(p).or_else(|| crate::thumbnailers::can_make(&name).then(|| self.external(p, uri)).flatten()))
    }

    fn external(&self, path: &Path, uri: &str) -> Option<Rgba> {
        let dir = self.root.join("normal");
        fs::create_dir_all(&dir).ok()?;
        static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let out = dir.join(format!(".minice-files-{}-{}.png", std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
        let made = crate::thumbnailers::make(path, uri, &out, SIZE);
        let img = if made { decode_scaled(&out) } else { None };
        let _ = fs::remove_file(&out);
        img
    }

    /// Run `produce` unless a fail marker for (uri, mtime) exists; store its result, or a fail marker.
    fn make(&self, path: &Path, uri: &str, mtime: i64, size: u64, produce: impl FnOnce(&Path) -> Option<Rgba>) -> Option<Rgba> {
        if self.failed(uri, mtime) || size > MAX_FILE {
            return None;
        }
        // decoders can panic on hostile files: never let that take the app down
        let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| produce(path)));
        match res {
            Ok(Some(img)) => {
                let _ = self.store(&self.path_normal(uri), &img, uri, mtime, size);
                Some(img)
            }
            _ => {
                let _ = self.store(&self.path_fail(uri), &Rgba { w: 1, h: 1, px: vec![0; 4] }, uri, mtime, size);
                None
            }
        }
    }

    fn store(&self, dst: &Path, img: &Rgba, uri: &str, mtime: i64, size: u64) -> std::io::Result<()> {
        let dir = dst.parent().unwrap();
        if !dir.is_dir() {
            fs::create_dir_all(dir)?;
            let _ = fs::set_permissions(&self.root, fs::Permissions::from_mode(0o700));
            let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o700));
        }
        let mut buf = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut buf, img.w, img.h);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            let _ = enc.add_text_chunk("Thumb::URI".into(), uri.into());
            let _ = enc.add_text_chunk("Thumb::MTime".into(), mtime.to_string());
            let _ = enc.add_text_chunk("Thumb::Size".into(), size.to_string());
            let _ = enc.add_text_chunk("Software".into(), "minice-files".into());
            let mut w = enc.write_header().map_err(std::io::Error::other)?;
            w.write_image_data(&img.px).map_err(std::io::Error::other)?;
        }
        // write to a temp name in the same dir, then rename (spec: never expose a partial file)
        let tmp = dir.join(format!(".{}.{}.tmp", std::process::id(), dst.file_name().unwrap().to_string_lossy()));
        let mut f = fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&tmp)?;
        f.write_all(&buf)?;
        drop(f);
        fs::rename(&tmp, dst)
    }
}

#[derive(Clone, Debug)]
pub struct Rgba {
    pub w: u32,
    pub h: u32,
    pub px: Vec<u8>,
}

fn read_meta(p: &Path) -> Option<(String, i64)> {
    let bytes = fs::read(p).ok()?;
    let r = png::Decoder::new(Cursor::new(&bytes[..])).read_info().ok()?;
    let mut uri = None;
    let mut mt = None;
    for t in &r.info().uncompressed_latin1_text {
        match t.keyword.as_str() {
            "Thumb::URI" => uri = Some(t.text.clone()),
            "Thumb::MTime" => mt = t.text.trim().parse::<i64>().ok(),
            _ => {}
        }
    }
    Some((uri?, mt?))
}

fn read_valid(p: &Path, uri: &str, mtime: i64) -> Option<Rgba> {
    let bytes = fs::read(p).ok()?;
    let mut r = png::Decoder::new(Cursor::new(&bytes[..])).read_info().ok()?;
    let mut ok_uri = false;
    let mut ok_mt = false;
    for t in &r.info().uncompressed_latin1_text {
        match t.keyword.as_str() {
            "Thumb::URI" => ok_uri = t.text == uri,
            "Thumb::MTime" => ok_mt = t.text.trim().parse::<i64>().ok() == Some(mtime),
            _ => {}
        }
    }
    if !(ok_uri && ok_mt) {
        return None;
    }
    let _ = &mut r;
    let img = image::load_from_memory_with_format(&bytes, image::ImageFormat::Png).ok()?.into_rgba8();
    Some(Rgba { w: img.width(), h: img.height(), px: img.into_raw() })
}

fn decode_scaled(path: &Path) -> Option<Rgba> {
    let reader = image::ImageReader::open(path).ok()?.with_guessed_format().ok()?;
    let (w, h) = reader.into_dimensions().ok()?;
    if w as u64 * h as u64 > MAX_PIXELS || w == 0 || h == 0 {
        return None;
    }
    let mut reader = image::ImageReader::open(path).ok()?.with_guessed_format().ok()?;
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(512 << 20);
    reader.limits(limits);
    let img = reader.decode().ok()?;
    let scale = (SIZE as f32 / w.max(h) as f32).min(1.0);
    let (tw, th) = (((w as f32 * scale).round() as u32).max(1), ((h as f32 * scale).round() as u32).max(1));
    let small = if scale < 1.0 { image::imageops::thumbnail(&img.into_rgba8(), tw, th) } else { img.into_rgba8() };
    Some(Rgba { w: small.width(), h: small.height(), px: small.into_raw() })
}

/// A request: `key` is the entry index in the shown listing, `gen` that listing's generation.
#[derive(Clone, Debug)]
pub struct Req {
    pub gen: u64,
    pub key: u32,
    pub path: PathBuf,
    pub mtime: i64,
    pub size: u64,
    pub source: Source,
}

/// How to get a preview when the shared cache has none.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// A picture we decode ourselves.
    Decode,
    /// A system thumbnailer (or nothing, when none handles the type).
    External,
    /// A `.desktop` launcher: its app's icon.
    AppIcon,
}

impl Source {
    /// The source for a file, or `None` when it gets no preview.
    pub fn for_file(name: &str, kind: crate::kind::Kind) -> Option<Source> {
        use crate::kind::Kind;
        let ext = crate::kind::ext_of(name).map(|x| x.to_ascii_lowercase());
        match (kind, ext.as_deref()) {
            (_, Some("desktop")) => Some(Source::AppIcon),
            (Kind::Image, Some("png" | "jpg" | "jpeg" | "gif" | "webp")) => Some(Source::Decode),
            (Kind::Image | Kind::Video | Kind::Audio | Kind::Pdf | Kind::Document, _) => Some(Source::External),
            _ => None,
        }
    }
}

#[derive(Debug, Clone)]
pub enum Preview {
    /// Pixels that fill the tile (cropped to it).
    Picture(Rgba),
    /// An app icon file (SVG or PNG), drawn as it is, without the tile. `square`: a raster opaque to its corners
    /// (game icons are often full-bleed squares); the view rounds those like the tiles.
    Icon { path: PathBuf, square: bool },
}

#[derive(Debug, Clone)]
pub struct Done {
    pub gen: u64,
    pub key: u32,
    pub img: Option<Preview>,
}

/// The icon file of a `.desktop` launcher (`Icon=` looked up in the desktop's icon theme).
pub fn app_icon(desktop_file: &Path) -> Option<PathBuf> {
    use std::io::Read;
    let mut text = String::new();
    fs::File::open(desktop_file).ok()?.take(256 << 10).read_to_string(&mut text).ok()?;
    let name = minice_glass::icons::desktop_entry_icon(&text)?;
    static ENV: std::sync::OnceLock<(Option<String>, Vec<PathBuf>)> = std::sync::OnceLock::new();
    let (theme, dirs) = ENV.get_or_init(|| (minice_glass::icons::current_theme(), minice_glass::icons::data_dirs()));
    minice_glass::icons::find_icon(&name, theme.as_deref(), SIZE, dirs)
}

/// A square raster that fills its square (a game's picture, not an icon with its own shape): opaque at the middle
/// of each edge and near each corner. Near = 6 % of the side along the diagonal, which is still inside a corner
/// rounded less than the tiles' ~22 % (such a picture gets the tile's corners and loses nothing) but already outside
/// a round logo or an icon with big rounded corners. Edges are sampled 1/64 of the side in, so a 1 px rim of a big
/// export does not count.
pub fn full_bleed(w: u32, h: u32, rgba: &[u8]) -> bool {
    if w < 8 || h < 8 || w.abs_diff(h) * 10 > w.max(h) || rgba.len() < (w * h * 4) as usize {
        return false;
    }
    let side = w.min(h);
    let i = side / 64;
    let d = (side as f32 * 0.06) as u32;
    let alpha = |x: u32, y: u32| rgba[((y * w + x) * 4 + 3) as usize];
    let edges = [(i, h / 2), (w - 1 - i, h / 2), (w / 2, i), (w / 2, h - 1 - i)];
    let corners = [(d, d), (w - 1 - d, d), (d, h - 1 - d), (w - 1 - d, h - 1 - d)];
    edges.iter().chain(&corners).all(|&(x, y)| alpha(x, y) >= 240)
}

/// [`full_bleed`] for an icon file, decoded once per path (SVGs keep their own shape: never).
fn is_square_icon(path: &Path) -> bool {
    if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("svg") || e.eq_ignore_ascii_case("svgz")) {
        return false;
    }
    static SEEN: std::sync::OnceLock<Mutex<std::collections::HashMap<PathBuf, bool>>> = std::sync::OnceLock::new();
    let seen = SEEN.get_or_init(Default::default);
    if let Some(&b) = seen.lock().unwrap().get(path) {
        return b;
    }
    let b = image::open(path).map(|img| {
        let img = img.to_rgba8();
        full_bleed(img.width(), img.height(), img.as_raw())
    });
    let b = b.unwrap_or(false);
    seen.lock().unwrap().insert(path.to_path_buf(), b);
    b
}

struct Shared {
    queue: Mutex<VecDeque<Req>>,
    cv: Condvar,
}

#[derive(Clone)]
pub struct Pool {
    shared: Arc<Shared>,
}

impl Pool {
    pub fn new(cache: Cache, threads: usize, sink: impl Fn(Done) + Send + Sync + 'static) -> Self {
        let shared = Arc::new(Shared { queue: Mutex::new(VecDeque::new()), cv: Condvar::new() });
        let sink = Arc::new(sink);
        for i in 0..threads {
            let (sh, sink, cache) = (shared.clone(), sink.clone(), cache.clone());
            let _ = std::thread::Builder::new().name(format!("thumb-{i}")).spawn(move || {
                // low CPU and I/O priority: thumbnails yield to the UI and to copies (best-effort level 7, not the
                // idle class, which a long copy would starve completely)
                // SAFETY: plain syscalls on this thread.
                unsafe {
                    libc::setpriority(libc::PRIO_PROCESS, libc::gettid() as u32, 10);
                    libc::syscall(libc::SYS_ioprio_set, 1 /* IOPRIO_WHO_PROCESS */, libc::gettid(), (2 << 13) | 7 /* BE, lowest */);
                }
                loop {
                    let req = {
                        let mut q = sh.queue.lock().unwrap();
                        loop {
                            if let Some(r) = q.pop_front() {
                                break r;
                            }
                            q = sh.cv.wait(q).unwrap();
                        }
                    };
                    sink(Done { gen: req.gen, key: req.key, img: preview(&cache, &req) });
                }
            });
        }
        Self { shared }
    }

    /// Replace the queue with these (visible) requests; anything not in the list is cancelled.
    pub fn set_wanted(&self, reqs: Vec<Req>) {
        let mut q = self.shared.queue.lock().unwrap();
        q.clear();
        q.extend(reqs);
        self.shared.cv.notify_all();
    }
}

/// The preview for one request: the shared cache, else made by its source.
fn preview(cache: &Cache, req: &Req) -> Option<Preview> {
    if req.source == Source::AppIcon {
        return app_icon(&req.path).map(|path| Preview::Icon { square: is_square_icon(&path), path });
    }
    let uri = uri_for(&req.path);
    if let Some(img) = cache.lookup(&uri, req.mtime) {
        return Some(Preview::Picture(img));
    }
    let name = req.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let img = match req.source {
        Source::Decode => cache.generate_picture(&req.path, &uri, req.mtime, req.size),
        Source::External if crate::thumbnailers::can_make(&name) => cache.generate_external(&req.path, &uri, req.mtime, req.size),
        _ => None,
    };
    img.map(Preview::Picture)
}

#[cfg(test)]
mod crop_tests {
    use super::*;

    #[test]
    fn crops_the_middle_square() {
        // 4 x 2: columns 0..4, the middle square is columns 1 and 2
        let px: Vec<u8> = (0..8u8).flat_map(|i| [i, 0, 0, 255]).collect();
        let (w, h, out) = crop_square(4, 2, px, false);
        assert_eq!((w, h), (2, 2));
        let reds: Vec<u8> = out.chunks(4).map(|c| c[0]).collect();
        assert_eq!(reds, vec![1, 2, 5, 6]);
        let (w, h, _) = crop_square(3, 3, vec![0; 36], false);
        assert_eq!((w, h), (3, 3));
        // 2 x 4 (a page): the top square is rows 0 and 1, the middle one rows 1 and 2
        let page: Vec<u8> = (0..8u8).flat_map(|i| [i, 0, 0, 255]).collect();
        let reds = |v: Vec<u8>| v.chunks(4).map(|c| c[0]).collect::<Vec<u8>>();
        assert_eq!(reds(crop_square(2, 4, page.clone(), true).2), vec![0, 1, 2, 3]);
        assert_eq!(reds(crop_square(2, 4, page, false).2), vec![2, 3, 4, 5]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ops::testutil::tempdir;
    use std::os::unix::fs::MetadataExt;

    #[test]
    fn uri_encoding_and_name() {
        assert_eq!(uri_for(Path::new("/home/u/My Pics/a#1.png")), "file:///home/u/My%20Pics/a%231.png");
        // the spec's example: md5 of the URI
        assert_eq!(Cache::name("file:///home/jens/photos/me.png"), "c6ee772d9e49320e97ec29a7eb5b1697.png");
    }

    #[test]
    fn generate_store_lookup_and_staleness() {
        let d = tempdir("thumbs");
        let cache = Cache { root: d.join("cache/thumbnails") };
        let img = image::RgbaImage::from_fn(400, 200, |x, y| image::Rgba([x as u8, y as u8, 128, 255]));
        let p = d.join("pic.png");
        img.save(&p).unwrap();
        let m = fs::metadata(&p).unwrap();
        let uri = uri_for(&p);
        let t = cache.generate_picture(&p, &uri, m.mtime(), m.len()).unwrap();
        assert_eq!((t.w, t.h), (128, 64));
        let stored = cache.path_normal(&uri);
        assert!(stored.is_file());
        assert_eq!(fs::metadata(&stored).unwrap().permissions().mode() & 0o777, 0o600);
        assert!(cache.lookup(&uri, m.mtime()).is_some());
        assert!(cache.lookup(&uri, m.mtime() + 1).is_none(), "a changed file invalidates the thumbnail");
        // a broken image gets a fail marker and is not retried
        let bad = d.join("bad.png");
        fs::write(&bad, b"\x89PNG\r\n\x1a\nnot really").unwrap();
        let bu = uri_for(&bad);
        assert!(cache.generate_picture(&bad, &bu, 5, 20).is_none());
        assert!(cache.failed(&bu, 5));
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn pool_drops_unwanted() {
        let d = tempdir("thumbpool");
        let cache = Cache { root: d.join("t") };
        let (tx, rx) = std::sync::mpsc::channel();
        let tx = Mutex::new(tx);
        let pool = Pool::new(cache, 1, move |done| tx.lock().unwrap().send(done.key).unwrap());
        let img = image::RgbaImage::from_pixel(64, 64, image::Rgba([1, 2, 3, 255]));
        for i in 0..3 {
            img.save(d.join(format!("{i}.png"))).unwrap();
        }
        let req = |k: u32| Req { gen: 1, key: k, path: d.join(format!("{k}.png")), mtime: 0, size: 100, source: Source::Decode };
        pool.set_wanted(vec![req(0), req(1)]);
        pool.set_wanted(vec![req(2)]);
        let mut got = vec![];
        while let Ok(k) = rx.recv_timeout(std::time::Duration::from_millis(800)) {
            got.push(k);
        }
        assert!(got.contains(&2));
        assert!(got.len() <= 2, "{got:?}");
        fs::remove_dir_all(d).unwrap();
    }

    /// A w×h picture, opaque where `inside(x, y)`.
    fn shape(w: u32, h: u32, inside: impl Fn(f32, f32) -> bool) -> Vec<u8> {
        let mut v = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h {
            for x in 0..w {
                v.extend([200, 100, 50, if inside(x as f32 + 0.5, y as f32 + 0.5) { 255 } else { 0 }]);
            }
        }
        v
    }

    #[test]
    fn full_bleed_squares_are_told_from_shaped_icons() {
        for n in [16u32, 32, 64, 256] {
            let f = n as f32;
            assert!(full_bleed(n, n, &shape(n, n, |_, _| true)), "an opaque square, {n} px");
            // a 1 px transparent rim (some big exports have it) is still a square picture
            assert!(n < 64 || full_bleed(n, n, &shape(n, n, |x, y| x > 1.0 && y > 1.0 && x < f - 1.0 && y < f - 1.0)), "{n} px with a rim");
            let circle = |x: f32, y: f32| (x - f / 2.0).powi(2) + (y - f / 2.0).powi(2) <= (f / 2.0).powi(2);
            let rounded = |rr: f32| {
                let r = f * rr;
                move |x: f32, y: f32| {
                    let (cx, cy) = (x.clamp(r, f - r), y.clamp(r, f - r));
                    (x - cx).powi(2) + (y - cy).powi(2) <= r * r
                }
            };
            // a round logo (Steam's) and an icon with its own big corners keep their shape
            assert!(!full_bleed(n, n, &shape(n, n, circle)), "a circle, {n} px");
            assert!(!full_bleed(n, n, &shape(n, n, rounded(0.30))), "30 % corners, {n} px");
            // small corners (Jackbox Party Starter's ~8 %) fill the square: they get the tile's corners
            assert!(full_bleed(n, n, &shape(n, n, rounded(0.08))), "8 % corners, {n} px");
            // a theme icon drawn inside a margin does not fill its square
            assert!(!full_bleed(n, n, &shape(n, n, |x, y| x > f * 0.15 && y > f * 0.15 && x < f * 0.85 && y < f * 0.85)), "margins, {n} px");
        }
        // one big round corner is enough to keep the icon's shape
        assert!(!full_bleed(64, 64, &shape(64, 64, |x, y| !(x > 44.0 && y > 44.0 && (x - 44.0).powi(2) + (y - 44.0).powi(2) > 400.0))));
        // a wide banner is not a square icon; short buffers are refused
        assert!(!full_bleed(128, 64, &shape(128, 64, |_, _| true)));
        assert!(!full_bleed(64, 64, &[255; 16]));
    }

    #[test]
    fn source_by_kind_and_extension() {
        use crate::kind::Kind;
        assert_eq!(Source::for_file("a.PNG", Kind::Image), Some(Source::Decode));
        assert_eq!(Source::for_file("a.avif", Kind::Image), Some(Source::External));
        assert_eq!(Source::for_file("a.mp4", Kind::Video), Some(Source::External));
        assert_eq!(Source::for_file("a.pdf", Kind::Pdf), Some(Source::External));
        assert_eq!(Source::for_file("a.mp3", Kind::Audio), Some(Source::External));
        assert_eq!(Source::for_file("org.kde.konsole.desktop", Kind::Executable), Some(Source::AppIcon));
        assert_eq!(Source::for_file("notes.txt", Kind::Text), None);
        assert_eq!(Source::for_file("a.zip", Kind::Archive), None);
    }

    #[test]
    fn previews_from_each_source() {
        let d = tempdir("previews");
        let cache = Cache { root: d.join("cache/thumbnails") };
        let req = |name: &str, source| {
            let p = d.join(name);
            let m = fs::metadata(&p).unwrap();
            Req { gen: 1, key: 0, path: p, mtime: m.mtime(), size: m.len(), source }
        };
        // a picture we decode
        image::RgbaImage::from_pixel(300, 100, image::Rgba([9, 99, 199, 255])).save(d.join("wide.png")).unwrap();
        match preview(&cache, &req("wide.png", Source::Decode)) {
            Some(Preview::Picture(img)) => assert_eq!((img.w, img.h), (128, 43)),
            p => panic!("{p:?}"),
        }
        // and it is in the shared cache now
        assert!(cache.lookup(&uri_for(&d.join("wide.png")), fs::metadata(d.join("wide.png")).unwrap().mtime()).is_some());
        // a launcher: its Icon= (an absolute path needs no theme)
        let icon = d.join("app.svg");
        fs::write(&icon, "<svg xmlns='http://www.w3.org/2000/svg'/>").unwrap();
        fs::write(d.join("app.desktop"), format!("[Desktop Entry]\nType=Application\nName=App\nIcon={}\n", icon.display())).unwrap();
        match preview(&cache, &req("app.desktop", Source::AppIcon)) {
            Some(Preview::Icon { path, square }) => assert_eq!((path, square), (icon, false)),
            p => panic!("{p:?}"),
        }
        fs::write(d.join("noicon.desktop"), "[Desktop Entry]\nName=X\nIcon=/nonexistent/icon.png\n").unwrap();
        assert!(preview(&cache, &req("noicon.desktop", Source::AppIcon)).is_none());
        // a PDF's first page through pdftoppm (or a thumbnailer), where one is installed
        if crate::thumbnailers::can_make("doc.pdf") {
            fs::write(d.join("doc.pdf"), MINIMAL_PDF).unwrap();
            match preview(&cache, &req("doc.pdf", Source::External)) {
                Some(Preview::Picture(img)) => assert!(img.w <= SIZE && img.h <= SIZE && img.h > img.w, "a portrait page: {}x{}", img.w, img.h),
                p => panic!("{p:?}"),
            }
        }
        // nothing makes a preview of this: no fail marker, nothing
        fs::write(d.join("x.unknownext"), "?").unwrap();
        assert!(preview(&cache, &req("x.unknownext", Source::External)).is_none());
        fs::remove_dir_all(d).unwrap();
    }

    /// One empty A4-ish page (poppler repairs the missing xref).
    const MINIMAL_PDF: &str = "%PDF-1.4\n1 0 obj<</Type/Catalog/Pages 2 0 R>>endobj\n2 0 obj<</Type/Pages/Kids[3 0 R]/Count 1>>endobj\n3 0 obj<</Type/Page/Parent 2 0 R/MediaBox[0 0 300 420]>>endobj\ntrailer<</Root 1 0 R>>\n%%EOF\n";
}
