#!/usr/bin/env python3
"""Fixture trees for minice-files (screenshots, timing, stress). Writes ONLY under $HOME/buildfs/tmp/files-test-*.

  gen-fixture.py <root> [--big N ...]
    <root>/Home      a home-like tree: favourites, mixed kinds, real PNG photos (for thumbnails), long names
    <root>/big-N     N empty files with varied names/extensions (10000, 100000, ...)
    <root>/drop-src  1000 small files for the "drop 1,000 files" test
"""
import os, sys, zlib, struct, random, math

def png(path, w, h, seed):
    rnd = random.Random(seed)
    c1 = [rnd.randrange(40, 255) for _ in range(3)]
    c2 = [rnd.randrange(0, 200) for _ in range(3)]
    rows = []
    for y in range(h):
        t = y / max(1, h - 1)
        row = bytearray([0])
        for x in range(w):
            s = 0.5 + 0.5 * math.sin((x / w) * 6.28 * (1 + seed % 3) + t * 3)
            for k in range(3):
                row.append(int(c1[k] * (1 - t) + c2[k] * t * s) & 255)
        rows.append(bytes(row))
    raw = zlib.compress(b"".join(rows), 6)
    def chunk(t, d):
        return struct.pack(">I", len(d)) + t + d + struct.pack(">I", zlib.crc32(t + d) & 0xffffffff)
    data = b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 2, 0, 0, 0)) + chunk(b"IDAT", raw) + chunk(b"IEND", b"")
    open(path, "wb").write(data)

def touch(p, data=b""):
    os.makedirs(os.path.dirname(p), exist_ok=True)
    with open(p, "wb") as f:
        f.write(data)

def main():
    if len(sys.argv) < 2:
        print(__doc__); sys.exit(2)
    root = os.path.abspath(sys.argv[1])
    safe = os.path.join(os.environ["HOME"], "buildfs/tmp/files-test-")
    if not root.startswith(safe):
        sys.exit(f"refusing: {root} is not under {safe}*")
    bigs = [int(a) for a in sys.argv[2:] if a.isdigit()]
    home = os.path.join(root, "Home")
    for d in ["Desktop", "Documents", "Downloads", "Pictures", "Music", "Videos", "Projects", "Projects/minice", ".config"]:
        os.makedirs(os.path.join(home, d), exist_ok=True)
    with open(os.path.join(home, ".config/user-dirs.dirs"), "w") as f:
        for k, v in [("DESKTOP", "Desktop"), ("DOCUMENTS", "Documents"), ("DOWNLOAD", "Downloads"), ("PICTURES", "Pictures"), ("MUSIC", "Music"), ("VIDEOS", "Videos")]:
            f.write(f'XDG_{k}_DIR="$HOME/{v}"\n')
    files = {
        "Documents": ["Quarterly report 2026.pdf", "Notes.md", "Budget.ods", "Letter to the landlord.odt", "todo.txt", "Presentation — final final v3.pptx",
                      "A very long document name that will certainly need two lines and an ellipsis at the end.docx"],
        "Downloads": ["miniceos-0.3-x86_64.iso", "fonts.zip", "Inter-4.1.ttf", "setup.AppImage", "song.flac", "trailer.mkv", "backup.tar.gz", "invoice-0042.pdf"],
        "Projects/minice": ["main.rs", "Cargo.toml", "README.md", "build.sh", "shader.wgsl", "notes.json"],
        "Music": ["01 Aurora.flac", "02 Northern Lights.mp3", "03 Polar Night.ogg"],
        "Videos": ["Holiday 2025.mp4", "Screen recording.webm"],
        "": ["Welcome.txt", "run-me.sh", ".bashrc", ".profile", "archive.7z"],
    }
    for d, names in files.items():
        for n in names:
            touch(os.path.join(home, d, n), (n + "\n").encode() * 40)
    os.chmod(os.path.join(home, "run-me.sh"), 0o755)
    for i, n in enumerate(["Lake at dawn.png", "Mountains.png", "City lights.png", "Forest path.png", "Desert dunes.png", "Northern sky.png", "Harbour.png", "Meadow.png"]):
        png(os.path.join(home, "Pictures", n), 320 + 40 * (i % 3), 220 + 30 * (i % 2), i + 1)
    for i in range(3):
        png(os.path.join(home, "Desktop", f"Screenshot {i + 1}.png"), 400, 250, 20 + i)
    os.symlink("Projects/minice", os.path.join(home, "minice (link)"))
    exts = ["txt", "png", "rs", "pdf", "mp3", "zip", "md", "json", "jpg", "mkv", "", "tar.gz", "odt", "sh"]
    words = ["alpha", "bravo", "report", "photo", "draft", "notes", "data", "backup", "build", "song", "clip", "invoice", "scan"]
    for n in bigs:
        d = os.path.join(root, f"big-{n}")
        os.makedirs(d, exist_ok=True)
        rnd = random.Random(n)
        for i in range(n):
            e = exts[i % len(exts)]
            name = f"{rnd.choice(words)} {i:06d}" + (f".{e}" if e else "")
            open(os.path.join(d, name), "wb").close()
            if i % 1000 == 0:
                os.makedirs(os.path.join(d, f"folder {i // 1000:03d}"), exist_ok=True)
    src = os.path.join(root, "drop-src")
    os.makedirs(src, exist_ok=True)
    for i in range(1000):
        with open(os.path.join(src, f"item {i:04d}.dat"), "wb") as f:
            f.write(os.urandom(32 * 1024))
    os.makedirs(os.path.join(root, "drop-dst"), exist_ok=True)
    print("fixture in", root)

main()
