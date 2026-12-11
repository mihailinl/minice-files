#!/usr/bin/env python3
"""Generates minice-files' original SVG icons into assets/icons/ (file kinds, folders, sidebar and toolbar
symbols). Same visual language as the dock icons (shell/tools/gen-icons.py): vertical gradients, a soft top
gloss, a light rim, continuous corners. Everything here is our own art."""
import math, os

OUT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "icons")
os.makedirs(OUT, exist_ok=True)


def write(name, body, vb=128):
    svg = f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {vb} {vb}" width="{vb}" height="{vb}">\n{body}\n</svg>\n'
    open(os.path.join(OUT, name + ".svg"), "w").write(svg)


def sq_rect(x, y, w, h, r, n=4.0, steps=10):
    """Rounded rect with continuous-curvature (superellipse) corners."""
    pts = []
    corners = [(x + w - r, y + r, 0), (x + w - r, y + h - r, 1), (x + r, y + h - r, 2), (x + r, y + r, 3)]
    for cx, cy, q in corners:
        for i in range(steps + 1):
            t = (q * 90 - 90 + 90 * i / steps) * math.pi / 180
            c, s = math.cos(t), math.sin(t)
            px = cx + r * math.copysign(abs(c) ** (2 / n), c)
            py = cy + r * math.copysign(abs(s) ** (2 / n), s)
            pts.append(f"{px:.2f},{py:.2f}")
    return "M" + " L".join(pts) + "Z"


GLOSS = '<linearGradient id="gloss" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#fff" stop-opacity="0.38"/><stop offset="0.5" stop-color="#fff" stop-opacity="0.05"/><stop offset="1" stop-color="#fff" stop-opacity="0"/></linearGradient>'
SHADOW = '<filter id="sh" x="-30%" y="-30%" width="160%" height="160%"><feGaussianBlur stdDeviation="2.4"/></filter>'

# ---- documents -------------------------------------------------------------------------------------------
PAGE = "M33,10 H80 L104,34 V109 Q104,118 95,118 H33 Q24,118 24,109 V19 Q24,10 33,10Z"
FOLD = "M80,10 V27 Q80,34 87,34 H104Z"


def doc(name, glyph, defs=""):
    body = f'''<defs>
  <linearGradient id="pg" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#FFFFFF"/><stop offset="1" stop-color="#E3E8EF"/></linearGradient>
  <linearGradient id="fd" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="#FDFEFF"/><stop offset="1" stop-color="#C3CCD8"/></linearGradient>
  {SHADOW}{defs}
</defs>
<path d="{PAGE}" transform="translate(0,2.5)" fill="#000" fill-opacity="0.38" filter="url(#sh)"/>
<path d="{PAGE}" fill="url(#pg)"/>
{glyph}
<path d="M80,10 L104,34" stroke="#000" stroke-opacity="0.08" stroke-width="3"/>
<path d="{FOLD}" fill="url(#fd)"/>
<path d="{PAGE}" fill="none" stroke="#000" stroke-opacity="0.20" stroke-width="1.2"/>'''
    write(name, body)


def lines(color, opacity, x0=36, x1=92, y0=46, n=6, gap=10, last=0.6):
    out = []
    for i in range(n):
        xe = x1 if i < n - 1 else x0 + (x1 - x0) * last
        out.append(f'<path d="M{x0},{y0 + i * gap} H{xe:.0f}" stroke="{color}" stroke-opacity="{opacity}" stroke-width="4.2" stroke-linecap="round"/>')
    return "\n".join(out)


doc("generic", lines("#8A94A6", 0.45, n=5, y0=52))
doc("text", lines("#5F6B80", 0.75, y0=46, n=7, gap=9))
doc("document", f'''<path d="{sq_rect(36, 42, 56, 14, 4)}" fill="#2F7BEA"/>
{lines("#2F7BEA", 0.55, y0=68, n=4, gap=10)}''')
doc("image", f'''<clipPath id="ph"><path d="{sq_rect(32, 44, 64, 52, 7)}"/></clipPath>
<g clip-path="url(#ph)">
  <rect x="32" y="44" width="64" height="52" fill="url(#sky)"/>
  <circle cx="78" cy="58" r="6.5" fill="#FFE07A"/>
  <path d="M32,96 L52,70 L64,82 L74,72 L96,96Z" fill="url(#hill)"/>
</g>
<path d="{sq_rect(32, 44, 64, 52, 7)}" fill="none" stroke="#000" stroke-opacity="0.15" stroke-width="1"/>''',
    '<linearGradient id="sky" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#5AC8FA"/><stop offset="1" stop-color="#B9E6FF"/></linearGradient>'
    '<linearGradient id="hill" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#34C759"/><stop offset="1" stop-color="#1E8E3E"/></linearGradient>')
doc("video", f'''<path d="{sq_rect(32, 46, 64, 48, 8)}" fill="url(#vg)"/>
<path d="{sq_rect(32, 46, 64, 24, 8)}" fill="url(#gloss)"/>
<path d="M58,60 L76,70 L58,80Z" fill="#fff" stroke="#fff" stroke-width="3" stroke-linejoin="round"/>''',
    '<linearGradient id="vg" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#A86BFF"/><stop offset="1" stop-color="#6A2BD8"/></linearGradient>' + GLOSS)
doc("audio", '''<circle cx="64" cy="72" r="25" fill="url(#ag)"/>
<ellipse cx="64" cy="60" rx="20" ry="11" fill="url(#gloss)"/>
<path d="M60,84 V60 L76,56 V78" fill="none" stroke="#fff" stroke-width="4" stroke-linejoin="round" stroke-linecap="round"/>
<circle cx="56" cy="84" r="5" fill="#fff"/><circle cx="72" cy="79" r="5" fill="#fff"/>''',
    '<linearGradient id="ag" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#FF6B8B"/><stop offset="1" stop-color="#E0244F"/></linearGradient>' + GLOSS)
zip_teeth = "\n".join(f'<rect x="{58 if i % 2 else 64}" y="{14 + i * 6}" width="6" height="4" rx="1" fill="#6B5A2E" fill-opacity="0.75"/>' for i in range(8))
doc("archive", f'''{zip_teeth}
<path d="{sq_rect(52, 62, 24, 30, 5)}" fill="url(#zg)"/>
<rect x="58" y="76" width="12" height="9" rx="2.5" fill="#fff" fill-opacity="0.85"/>''',
    '<linearGradient id="zg" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#FFC94D"/><stop offset="1" stop-color="#E39B00"/></linearGradient>')
doc("code", '''<path d="M50,58 L38,72 L50,86" fill="none" stroke="url(#cg)" stroke-width="6" stroke-linecap="round" stroke-linejoin="round"/>
<path d="M78,58 L90,72 L78,86" fill="none" stroke="url(#cg)" stroke-width="6" stroke-linecap="round" stroke-linejoin="round"/>
<path d="M69,54 L59,90" stroke="url(#cg)" stroke-width="5.5" stroke-linecap="round"/>''',
    '<linearGradient id="cg" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#7C83FF"/><stop offset="1" stop-color="#4A4FD9"/></linearGradient>')
doc("pdf", f'''{lines("#8A94A6", 0.40, y0=44, n=3, gap=9)}
<path d="{sq_rect(32, 76, 64, 26, 6)}" fill="url(#rg)"/>
<path d="M44,89 C52,80 58,98 66,89 S80,82 84,89" fill="none" stroke="#fff" stroke-width="4" stroke-linecap="round"/>''',
    '<linearGradient id="rg" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#FF5A4F"/><stop offset="1" stop-color="#D62D20"/></linearGradient>')
doc("executable", f'''<path d="{sq_rect(32, 48, 64, 46, 8)}" fill="url(#eg)"/>
<path d="M44,62 L54,70 L44,78" fill="none" stroke="#5EEAD4" stroke-width="5" stroke-linecap="round" stroke-linejoin="round"/>
<path d="M60,81 H76" stroke="#fff" stroke-opacity="0.9" stroke-width="5" stroke-linecap="round"/>''',
    '<linearGradient id="eg" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#4A5060"/><stop offset="1" stop-color="#1A1D24"/></linearGradient>')
doc("font", '''<path d="M44,92 L60,50 H68 L84,92" fill="none" stroke="#2B2F38" stroke-width="7" stroke-linejoin="round" stroke-linecap="round"/>
<path d="M51,78 H77" stroke="#2B2F38" stroke-width="6" stroke-linecap="round"/>''')

# ---- disk ------------------------------------------------------------------------------------------------
write("disk", f'''<defs>
  <linearGradient id="dk" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#F2F4F7"/><stop offset="1" stop-color="#A9B1BD"/></linearGradient>
  <linearGradient id="fc" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#C9CFD8"/><stop offset="1" stop-color="#7D8695"/></linearGradient>
  {SHADOW}{GLOSS}
</defs>
<path d="{sq_rect(12, 40, 104, 56, 14)}" transform="translate(0,3)" fill="#000" fill-opacity="0.4" filter="url(#sh)"/>
<path d="{sq_rect(12, 40, 104, 56, 14)}" fill="url(#dk)"/>
<path d="{sq_rect(12, 40, 104, 26, 14)}" fill="url(#gloss)"/>
<path d="{sq_rect(20, 74, 88, 14, 6)}" fill="url(#fc)"/>
<circle cx="98" cy="58" r="4" fill="#34C759"/>
<path d="{sq_rect(12, 40, 104, 56, 14)}" fill="none" stroke="#000" stroke-opacity="0.22" stroke-width="1.2"/>''')

# ---- folders ---------------------------------------------------------------------------------------------
GLYPHS = {
    "home": '<path d="M48,82 V68 L64,55 L80,68 V82 H70 V73 H58 V82Z" />',
    "desktop": '<path d="M46,58 H82 V78 H46Z M58,84 H70" fill="none" stroke-width="5" stroke-linejoin="round" stroke-linecap="round"/>',
    "documents": '<path d="M52,54 H70 L78,62 V86 H52Z M57,68 H73 M57,75 H73" fill="none" stroke-width="4.5" stroke-linejoin="round" stroke-linecap="round"/>',
    "downloads": '<path d="M64,52 V78 M53,68 L64,79 L75,68 M50,86 H78" fill="none" stroke-width="5.5" stroke-linejoin="round" stroke-linecap="round"/>',
    "pictures": '<path d="M48,56 H80 V84 H48Z M50,82 L60,70 L68,78 L72,74 L80,82" fill="none" stroke-width="4.5" stroke-linejoin="round"/><circle cx="72" cy="63" r="3.5"/>',
    "music": '<path d="M60,82 V58 L76,54 V77" fill="none" stroke-width="4.5" stroke-linejoin="round"/><circle cx="56" cy="82" r="5.5"/><circle cx="72" cy="77" r="5.5"/>',
    "videos": '<path d="M48,58 H74 V82 H48Z M74,66 L82,61 V79 L74,74" fill="none" stroke-width="4.5" stroke-linejoin="round"/>',
}


def folder(name, back, front, glyph=None, open_=False):
    b1, b2 = back
    f1, f2 = front
    if open_:
        front_path = "M6,56 Q5,50 11,50 H117 Q123,50 122,56 L116,104 Q115,112 107,112 H21 Q13,112 12,104Z"
    else:
        front_path = sq_rect(10, 44, 108, 68, 10)
    g = ""
    if glyph:
        g = f'<g fill="#0F4C9A" stroke="#0F4C9A" fill-opacity="0.45" stroke-opacity="0.45">{GLYPHS[glyph]}</g>'
    body = f'''<defs>
  <linearGradient id="bk" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="{b1}"/><stop offset="1" stop-color="{b2}"/></linearGradient>
  <linearGradient id="ft" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="{f1}"/><stop offset="1" stop-color="{f2}"/></linearGradient>
  {SHADOW}
</defs>
<path d="M10,40 Q10,22 22,22 H46 Q51,22 54,26 L58,31 Q60,33 64,33 H106 Q118,33 118,44 V100 Q118,112 106,112 H22 Q10,112 10,100Z" transform="translate(0,3)" fill="#000" fill-opacity="0.35" filter="url(#sh)"/>
<path d="M10,40 Q10,22 22,22 H46 Q51,22 54,26 L58,31 Q60,33 64,33 H106 Q118,33 118,44 V100 Q118,112 106,112 H22 Q10,112 10,100Z" fill="url(#bk)"/>
<rect x="16" y="38" width="96" height="40" rx="4" fill="#fff" fill-opacity="{0.9 if open_ else 0.75}"/>
<path d="{front_path}" fill="url(#ft)"/>
<path d="{front_path}" fill="none" stroke="#fff" stroke-opacity="0.45" stroke-width="1.2"/>
{g}'''
    write(name, body)


BLUE_BACK = ("#3E98EE", "#1C6FD4")
BLUE_FRONT = ("#86CCFF", "#47A6F5")
folder("folder", BLUE_BACK, BLUE_FRONT)
folder("folder-open", ("#56A8F5", "#2A7FE0"), ("#A2D8FF", "#5BB4FA"), open_=True)
folder("folder-gray", ("#8E96A3", "#5F6774"), ("#C8CED7", "#9AA3B0"))
for gname in GLYPHS:
    folder("folder-" + gname, BLUE_BACK, BLUE_FRONT, gname)

# ---- symbols (monochrome, tinted by the app) -------------------------------------------------------------
def SW(w):
    return f'fill="none" stroke="#000" stroke-width="{w}" stroke-linecap="round" stroke-linejoin="round"'


S = SW(1.8)
SYM = {
    "home": f'<path d="M4,11 L12,4 L20,11 M6,9.5 V20 H10 V14 H14 V20 H18 V9.5" {S}/>',
    "desktop": f'<path d="M3,5 H21 V16 H3Z M9,20 H15 M12,16 V20" {S}/>',
    "documents": f'<path d="M6,3 H14 L19,8 V21 H6Z M14,3 V8 H19 M9,13 H16 M9,17 H16" {S}/>',
    "downloads": f'<path d="M12,3 V15 M7,10.5 L12,15.5 L17,10.5 M4,20 H20" {S}/>',
    "pictures": f'<path d="M3,5 H21 V19 H3Z M4,18 L9,12 L13,16 L15,14 L20,18" {S}/><circle cx="16" cy="9" r="1.6" fill="#000"/>',
    "music": f'<path d="M9,18 V6 L20,4 V16" {S}/><circle cx="6.5" cy="18" r="2.6" {S}/><circle cx="17.5" cy="16" r="2.6" {S}/>',
    "videos": f'<path d="M3,6 H16 V18 H3Z M16,10 L21,7 V17 L16,14" {S}/>',
    "root": f'<path d="M3,4 H21 V15 H3Z M8,20 H16 M12,15 V20" {S}/>',
    "drive": f'<path d="M3,13 L5.5,5 H18.5 L21,13 V19 H3Z M3,13 H21" {S}/><circle cx="17" cy="16" r="1.1" fill="#000"/>',
    "trash": f'<path d="M4,6 H20 M9,6 V4 H15 V6 M6,6 L7,20 H17 L18,6 M10,10 V16 M14,10 V16" {S}/>',
    "back": f'<path d="M15,4 L7,12 L15,20" {SW(2.2)}/>',
    "forward": f'<path d="M9,4 L17,12 L9,20" {SW(2.2)}/>',
    "icons": '<rect x="3" y="3" width="7.5" height="7.5" rx="2"/><rect x="13.5" y="3" width="7.5" height="7.5" rx="2"/><rect x="3" y="13.5" width="7.5" height="7.5" rx="2"/><rect x="13.5" y="13.5" width="7.5" height="7.5" rx="2"/>',
    "list": f'<path d="M8,6 H21 M8,12 H21 M8,18 H21" {S}/><circle cx="4" cy="6" r="1.3" fill="#000"/><circle cx="4" cy="12" r="1.3" fill="#000"/><circle cx="4" cy="18" r="1.3" fill="#000"/>',
    "columns": f'<path d="M3,4 H21 V20 H3Z M9,4 V20 M15,4 V20" {S}/>',
    "sort": f'<path d="M4,7 H20 M7,12 H17 M10,17 H14" {S}/>',
    "search": f'<circle cx="10.5" cy="10.5" r="6" {S}/><path d="M15,15 L20,20" {S}/>',
    "chevron-down": f'<path d="M7,10 L12,15 L17,10" {SW(2)}/>',
    "chevron-up": f'<path d="M7,14 L12,9 L17,14" {SW(2)}/>',
    "close": f'<path d="M7,7 L17,17 M17,7 L7,17" {SW(2)}/>',
    "plus": f'<path d="M12,6 V18 M6,12 H18" {SW(2)}/>',
    "minus": f'<path d="M6,12 H18" {SW(2)}/>',
    "check": f'<path d="M6,12.5 L10.5,17 L18,8" {SW(2.2)}/>',
    "folder-plus": f'<path d="M3,7 Q3,5 5,5 H9.5 L11.5,7 H19 Q21,7 21,9 V18 Q21,19.5 19.5,19.5 H4.5 Q3,19.5 3,18Z M12,10.5 V16.5 M9,13.5 H15" {S}/>',
    "eject": f'<path d="M12,5 L19,14 H5Z M5,18.5 H19" {S}/>',
    "jobs": f'<path d="M12,4 V14 M8,10 L12,14 L16,10 M5,19 H19" {S}/>',
}
for k, v in SYM.items():
    write("sym-" + k, v, vb=24)

print("wrote", len(os.listdir(OUT)), "icons to", OUT)
