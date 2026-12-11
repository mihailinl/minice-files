//! Thumbnails through the freedesktop thumbnail cache (`$XDG_CACHE_HOME/thumbnails/normal`, 128 px PNG
//! named md5(uri), with Thumb::URI and Thumb::MTime), so KDE/GNOME and we share them both ways.
//!
//! A small pool of low-priority threads works a queue that the UI REPLACES with the currently visible
//! items each time the view scrolls: whatever scrolled away is dropped before it is decoded.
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
/// The middle square of an RGBA image (tiles are square; a thumbnail fills its tile like CSS `cover`).
pub fn crop_square(w: u32, h: u32, px: Vec<u8>) -> (u32, u32, Vec<u8>) {
    if w == h || w == 0 || h == 0 || px.len() != (w * h * 4) as usize {
        return (w, h, px);
    }
    let s = w.min(h);
    let (x0, y0) = ((w - s) / 2, (h - s) / 2);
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
    fn path_large(&self, uri: &str) -> PathBuf {
        self.root.join("large").join(Self::name(uri))
    }
    fn path_fail(&self, uri: &str) -> PathBuf {
        self.root.join("fail/minice-files-1").join(Self::name(uri))
    }

    /// A valid cached thumbnail for (uri, mtime): RGBA pixels.
    pub fn lookup(&self, uri: &str, mtime: i64) -> Option<Rgba> {
        for p in [self.path_normal(uri), self.path_large(uri)] {
            if let Some(t) = read_valid(&p, uri, mtime) {
                return Some(t);
            }
        }
        None
    }

    fn failed(&self, uri: &str, mtime: i64) -> bool {
        read_meta(&self.path_fail(uri)).map(|(u, m)| u == uri && m == mtime).unwrap_or(false)
    }

    /// Decode `path` and store a 128 px thumbnail; on a decode failure write a fail marker.
    pub fn generate(&self, path: &Path, uri: &str, mtime: i64, size: u64) -> Option<Rgba> {
        if self.failed(uri, mtime) || size > MAX_FILE {
            return None;
        }
        // decoders can panic on hostile files: never let that take the app down
        let res = std::panic::catch_unwind(|| decode_scaled(path));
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
    /// Generate when not cached (images we can decode); else only look up the shared cache.
    pub generate: bool,
}

#[derive(Debug, Clone)]
pub struct Done {
    pub gen: u64,
    pub key: u32,
    pub img: Option<Rgba>,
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
                    let uri = uri_for(&req.path);
                    let img = cache.lookup(&uri, req.mtime).or_else(|| if req.generate { cache.generate(&req.path, &uri, req.mtime, req.size) } else { None });
                    sink(Done { gen: req.gen, key: req.key, img });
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

#[cfg(test)]
mod crop_tests {
    use super::*;

    #[test]
    fn crops_the_middle_square() {
        // 4 x 2: columns 0..4, the middle square is columns 1 and 2
        let px: Vec<u8> = (0..8u8).flat_map(|i| [i, 0, 0, 255]).collect();
        let (w, h, out) = crop_square(4, 2, px);
        assert_eq!((w, h), (2, 2));
        let reds: Vec<u8> = out.chunks(4).map(|c| c[0]).collect();
        assert_eq!(reds, vec![1, 2, 5, 6]);
        let (w, h, _) = crop_square(3, 3, vec![0; 36]);
        assert_eq!((w, h), (3, 3));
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
        let t = cache.generate(&p, &uri, m.mtime(), m.len()).unwrap();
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
        assert!(cache.generate(&bad, &bu, 5, 20).is_none());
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
        let req = |k: u32| Req { gen: 1, key: k, path: d.join(format!("{k}.png")), mtime: 0, size: 100, generate: true };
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
}
