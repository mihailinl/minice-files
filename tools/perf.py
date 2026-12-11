#!/usr/bin/env python3
"""Measure minice-files under minice-comp in a headless KWin (see perf.sh): first paint of 10k/100k folders,
scrolling a 100k folder (touchpad fling + wheel notches through the compositor's dev `axis` IPC), scrolling while a
1,000-file copy runs, PSS. Reads the app's trace lines from the run log and its per-frame scroll trace.
  perf.py <fixture root> <run log> <trace file> <out json>"""
import json, os, re, socket, sys, time

F, LOG, TRACE, OUT = sys.argv[1:5]


class C:
    def __init__(s):
        p = os.environ["XDG_RUNTIME_DIR"] + "/minice/comp.sock"
        for _ in range(200):
            try:
                s.s = socket.socket(socket.AF_UNIX)
                s.s.connect(p)
                return
            except OSError:
                time.sleep(0.05)
        raise SystemExit("no compositor socket")

    def send(s, **k):
        s.s.sendall((json.dumps(k) + "\n").encode())


def log():
    try:
        return open(LOG, errors="replace").read()
    except OSError:
        return ""


def wait_for(pat, timeout=60):
    t = time.time()
    while time.time() - t < timeout:
        m = re.search(pat, log())
        if m:
            return m
        time.sleep(0.05)
    raise SystemExit(f"timeout waiting for {pat!r}")


def trace_rows():
    rows = []
    try:
        for l in open(TRACE):
            p = l.split()
            if len(p) == 2:
                rows.append((float(p[0]), float(p[1])))
    except OSError:
        pass
    return rows


def app_pid():
    for d in os.listdir("/proc"):
        if d.isdigit():
            try:
                cmd = open(f"/proc/{d}/cmdline", "rb").read().split(b"\0")
            except OSError:
                continue
            if cmd and cmd[0].endswith(b"minice-files") and F.encode() in b" ".join(cmd):
                return int(d)
    return None


def ui_cpu_ns(pid):
    """CPU time of the UI (main) thread, ns."""
    try:
        return int(open(f"/proc/{pid}/task/{pid}/schedstat").read().split()[0])
    except (OSError, TypeError):
        return 0


def reset():
    open(TRACE, "w").close()


def analyse(rows):
    off = [r[1] for r in rows]
    idx = [i for i in range(1, len(off)) if abs(off[i] - off[i - 1]) > 1e-4]
    if not idx:
        return {"frames": len(rows), "moving_frames": 0}
    a, b = idx[0] - 1, idx[-1]
    ts = [r[0] for r in rows[a:b + 1]]
    seg = off[a:b + 1]
    dts = [ts[i] - ts[i - 1] for i in range(1, len(ts))]
    steps = [abs(seg[i] - seg[i - 1]) for i in range(1, len(seg))]
    dts_sorted = sorted(dts)
    return {
        "moving_frames": len(seg),
        "duration_ms": round(ts[-1] - ts[0], 1),
        "fps": round(1000.0 * (len(seg) - 1) / max(1e-3, ts[-1] - ts[0]), 1),
        "mean_frame_ms": round(sum(dts) / len(dts), 2),
        "p95_frame_ms": round(dts_sorted[int(0.95 * (len(dts) - 1))], 2),
        "max_frame_ms": round(max(dts), 2),
        "frames_over_25ms": sum(1 for d in dts if d > 25.0),
        "max_step_px": round(max(steps), 1),
        "total_px": round(abs(seg[-1] - seg[0]), 1),
    }


def fling(c, frames=30, dy0=-9.0):
    # finger deltas downwards through the content (negative dy scrolls content up in our physics' sign)
    for i in range(frames):
        c.send(cmd="axis", source="finger", dy=-dy0 * (1 - 0.4 * i / frames))
        time.sleep(0.008)
    c.send(cmd="axis", source="finger", stop=True)


def notches(c, n=10, gap=0.05):
    for _ in range(n):
        c.send(cmd="axis", source="wheel", dy=15.0, v120y=120.0)
        time.sleep(gap)


rep = {}
c = C()
c.send(cmd="pointer", x=760, y=420)
rep["first_frame_ms"] = float(wait_for(r"first frame ([\d.]+) ms").group(1))
wait_for(r"folder gen 3 listing complete", 90)
big = {}
for g, t, shown, st in re.findall(r"folder gen (\d+) first paint ([\d.]+) ms after navigation \((\d+) shown, listing (\w+)\)", log()):
    big[g] = {"first_paint_ms": float(t), "shown_at_first_paint": int(shown), "listing_at_first_paint": st}
for g, t, n in re.findall(r"folder gen (\d+) listing complete ([\d.]+) ms after navigation \((\d+) entries\)", log()):
    big.setdefault(g, {})["listing_complete_ms"] = float(t)
    big[g]["entries"] = int(n)

rep["folders"] = big
time.sleep(0.8)
c.send(cmd="pointer", x=760, y=420)
time.sleep(0.2)
pid = app_pid()
reset()
cpu0 = ui_cpu_ns(pid)
fling(c)
time.sleep(2.5)
rep["scroll_100k_fling"] = analyse(trace_rows())
fr = rep["scroll_100k_fling"].get("moving_frames", 0)
rep["scroll_100k_fling"]["ui_thread_cpu_ms_per_frame"] = round((ui_cpu_ns(pid) - cpu0) / 1e6 / max(1, fr), 2)
reset()
notches(c)
time.sleep(1.5)
rep["scroll_100k_wheel"] = analyse(trace_rows())
# scroll while copying 1,000 files into the folder on screen
wait_for(r"job started Copying 1000 items", 60)
t_start = time.time()
reset()
for _ in range(3):
    fling(c, dy0=-12.0)
    time.sleep(0.35)
    fling(c, dy0=12.0)
    time.sleep(0.35)
rep["scroll_during_1000_file_copy"] = analyse(trace_rows())
rep["pss"] = {m.group(1): {"pss_kb": int(m.group(2)), "rss_kb": int(m.group(3))} for m in re.finditer(r"pss ([\w-]+): Pss (\d+) kB, Rss (\d+) kB", log())}
wait_for(r"pss end", 60)
rep["pss"] = {m.group(1): {"pss_kb": int(m.group(2)), "rss_kb": int(m.group(3))} for m in re.finditer(r"pss ([\w-]+): Pss (\d+) kB, Rss (\d+) kB", log())}
json.dump(rep, open(OUT, "w"), indent=1)
print(json.dumps(rep, indent=1))
