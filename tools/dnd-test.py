#!/usr/bin/env python3
"""End-to-end drag and drop under minice-comp (run by dnd-test.sh inside tools/kwin-run.sh, so WAYLAND_DISPLAY is
the nested compositor and XDG_RUNTIME_DIR is private). Two minice-files windows, the pointer driven through the
compositor's dev IPC:
  (a) in-app: drag a file onto a folder in the same window          -> the file is moved into the folder
  (c)+(b) drag a file out of window A and drop it on window B         -> A starts a Wayland drag, B accepts the offer
Writes <out>/dnd.json and compositor screenshots. Usage: dnd-test.py <minice-files> <fixture root> <out dir>"""
import json, os, socket, subprocess, sys, time

BIN, F, OUT = sys.argv[1:4]
os.makedirs(OUT, exist_ok=True)
A, B = os.path.join(F, "dnd", "a"), os.path.join(F, "dnd", "b")
for d in (A, B):
    os.makedirs(d, exist_ok=True)
    for n in os.listdir(d):
        p = os.path.join(d, n)
        if os.path.isdir(p):
            for m in os.listdir(p):
                os.remove(os.path.join(p, m))
            os.rmdir(p)
        else:
            os.remove(p)
os.makedirs(os.path.join(A, "inner"))
for n in ("a1.txt", "a2.txt"):
    open(os.path.join(A, n), "w").write(n)

sock = socket.socket(socket.AF_UNIX)
sock.connect(os.environ["XDG_RUNTIME_DIR"] + "/minice/comp.sock")


def send(**k):
    sock.sendall((json.dumps(k) + "\n").encode())


def shot(name):
    p = os.path.join(OUT, name + ".png")
    send(cmd="screenshot", path=p)
    time.sleep(0.5)


def lights(name):
    """Screen positions of every window's close light (#FF5F57) in a compositor screenshot."""
    from PIL import Image
    shot(name)
    im = Image.open(os.path.join(OUT, name + ".png")).convert("RGB")
    w, h = im.size
    px = im.load()
    found = []
    for y in range(0, h, 2):
        for x in range(0, w, 2):
            r, g, b = px[x, y]
            if abs(r - 255) < 12 and abs(g - 95) < 14 and abs(b - 87) < 14:
                if not any(abs(x - fx) < 20 and abs(y - fy) < 20 for fx, fy, _ in found):
                    found.append((x, y, 1))
    # the scan meets a light's top-left first: its centre is about 5 px right and down
    return [(x + 5, y + 5) for x, y, _ in found]


def move(x0, y0, x1, y1, steps=20, dt=0.016):
    for i in range(1, steps + 1):
        t = i / steps
        send(cmd="pointer", x=x0 + (x1 - x0) * t, y=y0 + (y1 - y0) * t)
        time.sleep(dt)


def drag(x0, y0, x1, y1, mid_shot=None):
    send(cmd="pointer", x=x0, y=y0)
    time.sleep(0.15)
    send(cmd="pointer", button="down")
    time.sleep(0.1)
    move(x0, y0, x1, y1)
    time.sleep(0.3)
    if mid_shot:
        shot(mid_shot)
    send(cmd="pointer", button="up")
    time.sleep(1.2)


env = dict(os.environ, MINICE_FILES_TRACE="1")
W, H = 560, 420
log_a = open(os.path.join(OUT, "a.log"), "w")
pa = subprocess.Popen([BIN, "--root", A, "--size", f"{W}x{H}"], env=env, stdout=log_a, stderr=log_a)
time.sleep(2.0)
# the close light's centre is 26, 26 from the window's top-left (toolbar 52 px, lights 20 px in)
la = lights("dnd-0-start")
ax, ay = la[0][0] - 26, la[0][1] - 26
# icon grid: sidebar 212, padding 14, 108 px cells (the window is narrow: cells stretch to fill the row)
avail = W - 212 - 28
cols = int(avail // 108)
cw = avail / cols
cell = lambda i: (ax + 212 + 14 + cw * (i + 0.5), ay + 52 + 14 + 38)
res = {"window_a": [ax, ay]}
# (a) a1.txt (cell 1; folders first: inner is cell 0) onto inner
drag(*cell(1), *cell(0), mid_shot="dnd-1-internal-drag")
res["a_internal_move_into_folder"] = os.path.exists(os.path.join(A, "inner", "a1.txt")) and not os.path.exists(os.path.join(A, "a1.txt"))

# window B, then move it right by dragging its toolbar
log_b = open(os.path.join(OUT, "b.log"), "w")
pb = subprocess.Popen([BIN, "--root", B, "--size", f"{W}x{H}"], env=env, stdout=log_b, stderr=log_b)
time.sleep(2.0)
lb = [p for p in lights("dnd-1b-second") if abs(p[0] - la[0][0]) > 8 or abs(p[1] - la[0][1]) > 8]
bx, by = lb[0][0] - 26, lb[0][1] - 26
send(cmd="pointer", x=bx + 120, y=by + 26)
time.sleep(0.1)
send(cmd="pointer", button="down")
time.sleep(0.05)
move(bx + 120, by + 26, bx + 120 + 580, by + 26, steps=25)
send(cmd="pointer", button="up")
time.sleep(0.6)
bx += 580
shot("dnd-2-two-windows")
# (c) + (b): a2.txt (now cell 1 in A) out of A (past its right edge, over B's content) and drop on B
x0, y0 = cell(1)
tx, ty = bx + 212 + 100, by + 52 + 150
drag(x0, y0, tx, ty, mid_shot="dnd-3-drag-out")
time.sleep(1.0)
res["window_b"] = [bx, by]
res["c_drag_out_and_b_drop_in"] = os.path.exists(os.path.join(B, "a2.txt")) and not os.path.exists(os.path.join(A, "a2.txt"))
shot("dnd-4-after")
for p in (pa, pb):
    p.terminate()
    p.wait(timeout=5)
json.dump(res, open(os.path.join(OUT, "dnd.json"), "w"), indent=1)
print(json.dumps(res))
sys.exit(0 if res["a_internal_move_into_folder"] and res["c_drag_out_and_b_drop_in"] else 1)
