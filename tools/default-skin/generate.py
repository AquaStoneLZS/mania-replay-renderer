"""Generate the built-in default skin (green theme) from scratch.

Every image is drawn procedurally here: no pixels come from any other skin.
Element sizes and anchors follow the usual osu! skinning conventions (the
osu! wiki element list); colours follow the app icon's greens. Text uses the
font bundled with Pillow (Aileron Regular, CC0).

Outputs (overwritten):
  src-tauri/assets/default-skin/*.png + skin.ini   (only @2x images)
  src-tauri/src/skin/builtin_files.rs               (include_bytes! table)

Usage: python -I tools/default-skin/generate.py
"""

import math
import shutil
import sys
from pathlib import Path

from PIL import Image, ImageChops, ImageDraw, ImageFilter, ImageFont

ROOT = Path(__file__).resolve().parents[2]
OUT = ROOT / "src-tauri" / "assets" / "default-skin"
TABLE = ROOT / "src-tauri" / "src" / "skin" / "builtin_files.rs"

# Palette (app icon greens).
DEEP = (16, 70, 45)
DARK = (24, 98, 63)
GREEN = (46, 158, 107)
LIGHT = (112, 214, 152)
PALE = (205, 242, 220)
MINT = (238, 252, 244)
WHITE = (255, 255, 255)
BLACK = (0, 0, 0)

FILES = []


def rgba(c, a=255):
    return (c[0], c[1], c[2], a)


def mix(a, b, t):
    return tuple(round(a[i] + (b[i] - a[i]) * t) for i in range(len(a)))


def canvas(w, h, fill=(0, 0, 0, 0)):
    return Image.new("RGBA", (w, h), fill)


def save(name, img):
    """Save `name@2x.png` (stable naming; lookups lowercase the name)."""
    file = f"{name}@2x.png"
    img.save(OUT / file, optimize=True)
    FILES.append(file)


def font(size):
    return ImageFont.load_default(size)


def text_img(text, size, fill=WHITE, weight=0, outline=0, outline_fill=DARK,
             glow=0, glow_fill=GREEN, gradient=None):
    """Tight text image. `weight` thickens strokes (the font has no bold),
    `outline` adds a coloured rim, `glow` a soft halo, `gradient` (top,
    bottom) replaces the flat fill."""
    f = font(size)
    pad = weight + outline + glow * 2 + 4
    l, t, r, b = f.getbbox(text, stroke_width=weight)
    w, h = r - l + pad * 2, b - t + pad * 2
    origin = (pad - l, pad - t)

    def mask(extra):
        m = Image.new("L", (w, h), 0)
        ImageDraw.Draw(m).text(origin, text, font=f, fill=255, stroke_width=weight + extra,
                               stroke_fill=255)
        return m

    body = mask(0)
    out = canvas(w, h)
    if glow:
        halo = mask(outline).filter(ImageFilter.GaussianBlur(glow))
        out.alpha_composite(solid_with_mask(glow_fill, halo))
    if outline:
        out.alpha_composite(solid_with_mask(outline_fill, mask(outline)))
    if gradient:
        fillimg = vgrad(w, h, gradient[0], gradient[1])
        fillimg.putalpha(ImageChops.multiply(fillimg.getchannel("A"), body))
        out.alpha_composite(fillimg)
    else:
        out.alpha_composite(solid_with_mask(fill, body))
    return out.crop(out.getchannel("A").getbbox() or (0, 0, 1, 1))


def solid_with_mask(colour, mask, alpha=255):
    img = Image.new("RGBA", mask.size, rgba(colour, alpha))
    img.putalpha(ImageChops.multiply(mask, Image.new("L", mask.size, alpha)))
    return img


def vgrad(w, h, top, bottom):
    top, bottom = rgba(top) if len(top) == 3 else top, rgba(bottom) if len(bottom) == 3 else bottom
    col = Image.new("RGBA", (1, h))
    for y in range(h):
        col.putpixel((0, y), mix(top, bottom, y / max(1, h - 1)))
    return col.resize((w, h))


def hgrad(w, h, stops):
    """Horizontal gradient through `stops` = [(pos 0..1, rgba), ...]."""
    row = Image.new("RGBA", (w, 1))
    for x in range(w):
        p = x / max(1, w - 1)
        for (p0, c0), (p1, c1) in zip(stops, stops[1:]):
            if p0 <= p <= p1:
                row.putpixel((x, 0), mix(c0, c1, (p - p0) / max(1e-6, p1 - p0)))
                break
    return row.resize((w, h))


def rounded_mask(w, h, box, radius):
    m = Image.new("L", (w, h), 0)
    ImageDraw.Draw(m).rounded_rectangle(box, radius, fill=255)
    return m


def place(img, item, cx=None, cy=None):
    """Composite `item` centred at (cx, cy) (defaults: canvas centre)."""
    cx = img.width / 2 if cx is None else cx
    cy = img.height / 2 if cy is None else cy
    img.alpha_composite(item, (round(cx - item.width / 2), round(cy - item.height / 2)))


def fit(item, w, h):
    s = min(w / item.width, h / item.height, 1.0)
    if s >= 1.0:
        return item
    return item.resize((max(1, round(item.width * s)), max(1, round(item.height * s))), Image.LANCZOS)


def radial(size, inner, colour, power=2.0):
    """Radial glow: alpha 255·inner at centre fading to 0 at the edge."""
    img = canvas(size, size)
    c = (size - 1) / 2
    px = img.load()
    for y in range(size):
        for x in range(size):
            d = math.hypot(x - c, y - c) / c
            if d < 1:
                px[x, y] = rgba(colour, round(255 * inner * (1 - d) ** power))
    return img


# ---------------------------------------------------------------- gameplay

# "" = the unsuffixed names a column outside the default key table probes
# (2K column 2), drawn like column type 1.
COLUMN_COLOURS = {"1": MINT, "2": GREEN, "S": LIGHT, "": MINT}


def keys():
    for kind, colour in COLUMN_COLOURS.items():
        for pressed in (False, True):
            w, h = 100, 214
            img = canvas(w, h)
            body = vgrad(w, h, rgba(DEEP, 30), rgba(DEEP, 235))
            img.alpha_composite(body)
            ImageDraw.Draw(img).line([(0, 0), (w, 0)], fill=rgba(LIGHT, 200), width=3)
            # The button face: a rounded pad in the column colour.
            pad = canvas(w, h)
            face = (mix(colour, WHITE, 0.35) if pressed else mix(colour, DEEP, 0.35))
            d = ImageDraw.Draw(pad)
            d.rounded_rectangle((14, 70, w - 14, h - 22), 16, fill=rgba(face, 255 if pressed else 200),
                                outline=rgba(colour, 255), width=5)
            if pressed:
                halo = pad.filter(ImageFilter.GaussianBlur(9))
                img.alpha_composite(halo)
            img.alpha_composite(pad)
            save(f"mania-key{kind}{'D' if pressed else ''}", img)


def notes():
    for kind, colour in COLUMN_COLOURS.items():
        w, h = 512, 164
        edge = mix(colour, DEEP, 0.45)
        fill = hgrad(w, h, [(0.0, rgba(edge)), (0.5, rgba(mix(colour, WHITE, 0.45))), (1.0, rgba(edge))])
        m = rounded_mask(w, h, (6, 10, w - 7, h - 11), 26)
        fill.putalpha(m)
        img = canvas(w, h)
        img.alpha_composite(fill)
        d = ImageDraw.Draw(img)
        d.rounded_rectangle((6, 10, w - 7, h - 11), 26, outline=rgba(WHITE, 235), width=8)
        d.line([(40, 46), (w - 40, 46)], fill=rgba(WHITE, 90), width=6)
        save(f"mania-note{kind}", img)
        # LN head = the note; the tail falls back to the head's name.
        save(f"mania-note{kind}H", img)
        # Long-note body: a translucent lane of the same colour.
        bw, bh = 512, 256
        body = canvas(bw, bh)
        lane = hgrad(bw, bh, [(0.0, rgba(edge, 230)), (0.5, rgba(mix(colour, WHITE, 0.2), 200)),
                              (1.0, rgba(edge, 230))])
        lane_mask = Image.new("L", (bw, bh), 0)
        ImageDraw.Draw(lane_mask).rectangle((40, 0, bw - 41, bh), fill=190)
        lane.putalpha(lane_mask)
        body.alpha_composite(lane)
        bd = ImageDraw.Draw(body)
        bd.rectangle((40, 0, 47, bh), fill=rgba(WHITE, 220))
        bd.rectangle((bw - 48, 0, bw - 41, bh), fill=rgba(WHITE, 220))
        save(f"mania-note{kind}L", body)


def stage():
    w, h = 14, 1536
    left = canvas(w, h)
    d = ImageDraw.Draw(left)
    for x in range(w):
        a = round(160 * (x / (w - 1)) ** 3)
        d.line([(x, 0), (x, h)], fill=rgba(LIGHT, a))
    d.line([(w - 3, 0), (w - 3, h)], fill=rgba(PALE, 255), width=3)
    save("mania-stage-left", left)
    save("mania-stage-right", left.transpose(Image.FLIP_LEFT_RIGHT))
    # stage-bottom: present but empty (the default look has none).
    save("mania-stage-bottom", canvas(4, 4))
    hint = canvas(420, 52)
    core = canvas(420, 52)
    ImageDraw.Draw(core).rectangle((0, 21, 420, 30), fill=rgba(MINT))
    hint.alpha_composite(solid_with_mask(GREEN, core.getchannel("A").filter(ImageFilter.GaussianBlur(8))))
    hint.alpha_composite(solid_with_mask(GREEN, core.getchannel("A").filter(ImageFilter.GaussianBlur(3))))
    hint.alpha_composite(core)
    save("mania-stage-hint", hint)
    light = vgrad(100, 500, rgba(WHITE, 0), rgba(WHITE, 215))
    save("mania-stage-light", light)
    arrow = canvas(258, 334)
    poly = [(84, 14), (174, 14), (174, 168), (238, 168), (129, 318), (20, 168), (84, 168)]
    m = Image.new("L", arrow.size, 0)
    ImageDraw.Draw(m).polygon(poly, fill=255)
    arrow.alpha_composite(solid_with_mask(GREEN, m.filter(ImageFilter.GaussianBlur(7))))
    ImageDraw.Draw(arrow).polygon(poly, fill=rgba(MINT), outline=rgba(DARK), width=6)
    save("mania-warningarrow", arrow)


def lighting():
    size = 340
    img = radial(size, 0.85, PALE, 2.2)
    star = canvas(size, size)
    sd = ImageDraw.Draw(star)
    c = size / 2
    for angle in (0, 90):
        r = math.radians(angle)
        dx, dy = math.cos(r), math.sin(r)
        pts = [(c + dx * 160, c + dy * 160), (c - dy * 10, c + dx * 10),
               (c - dx * 160, c - dy * 160), (c + dy * 10, c - dx * 10)]
        sd.polygon(pts, fill=rgba(WHITE, 190))
    img.alpha_composite(star.filter(ImageFilter.GaussianBlur(4)))
    img.alpha_composite(radial(size, 1.0, WHITE, 6))
    save("lightingN", img)
    for i in range(6):
        size = 384
        t = i / 5
        frame = radial(size, 0.75 - 0.2 * t, PALE, 2.0 + t * 2)
        ring = canvas(size, size)
        rr = 70 + 60 * t
        ImageDraw.Draw(ring).ellipse((size / 2 - rr, size / 2 - rr, size / 2 + rr, size / 2 + rr),
                                     outline=rgba(LIGHT, round(220 * (1 - t * 0.6))), width=10)
        frame.alpha_composite(ring.filter(ImageFilter.GaussianBlur(5)))
        frame.alpha_composite(radial(size, 1.0, WHITE, 7))
        save(f"lightingL-{i}", frame)


def judgements():
    specs = [
        ("mania-hit300g", "300", (452, 262), (WHITE, LIGHT), GREEN, 18),
        ("mania-hit300", "300", (452, 262), ((230, 245, 150), (150, 200, 60)), (60, 90, 20), 10),
        ("mania-hit200", "200", (414, 240), ((150, 230, 205), (48, 170, 150)), (20, 90, 80), 8),
        ("mania-hit100", "100", (364, 232), ((150, 200, 240), (60, 130, 205)), (25, 60, 110), 8),
        ("mania-hit50", "50", (284, 226), ((170, 178, 175), (110, 118, 115)), (50, 55, 52), 6),
        ("mania-hit0", "miss", (362, 198), ((255, 120, 110), (200, 40, 40)), (90, 10, 10), 8),
    ]
    for name, text, (w, h), grad, rim, glow in specs:
        img = canvas(w, h)
        t = text_img(text, 190, weight=5, outline=5, outline_fill=rim, glow=glow,
                     glow_fill=grad[1], gradient=grad)
        place(img, fit(t, w, h))
        save(name, img)


def digit_set(prefix, cell, size, names, narrow_one=True, style=None):
    style = style or {}
    for name in names:
        glyph = {"comma": ",", "dot": ".", "percent": "%", "x": "x"}.get(name, name)
        w, h = cell(name)
        img = canvas(w, h)
        t = text_img(glyph, size, **style)
        t = fit(t, w, h)
        if name in ("comma", "dot"):
            # Sits on the digits' baseline, like the digit cells' bottom.
            img.alpha_composite(t, ((w - t.width) // 2, h - t.height - (h - 92) // 2 - 6))
        else:
            place(img, t)
        save(f"{prefix}-{name}", img)


def score_fonts():
    names = [str(i) for i in range(10)] + ["comma", "dot", "percent", "x"]
    style = dict(weight=3, outline=4, outline_fill=DARK)

    def cell(name):
        return {"1": (40, 92), "comma": (30, 108), "dot": (30, 108), "percent": (108, 92),
                "x": (70, 98)}.get(name, (66, 92))

    digit_set("score", cell, 104, names, style=style)
    # Leaderboard entries (small, plain).
    digit_set("scoreentry", lambda n: (12, 28) if n in ("comma", "dot") else (24, 28), 30, names,
              style=dict(weight=1))


def scorebar():
    bg = canvas(1390, 88)
    d = ImageDraw.Draw(bg)
    d.rounded_rectangle((4, 22, 1340, 62), 20, fill=rgba(DEEP, 200), outline=rgba(PALE, 200), width=4)
    save("scorebar-bg", bg)
    col = vgrad(1290, 20, rgba(LIGHT), rgba(GREEN))
    ImageDraw.Draw(col).line([(0, 2), (1290, 2)], fill=rgba(MINT), width=3)
    save("scorebar-colour", col)


def countdown():
    style = dict(weight=6, outline=8, outline_fill=DARK, glow=14, glow_fill=GREEN, gradient=(MINT, PALE))
    for name, text, w, h, size in [("ready", "Ready?", 1336, 480, 300), ("count3", "3", 310, 508, 470),
                                   ("count2", "2", 316, 502, 470), ("count1", "1", 212, 494, 470),
                                   ("go", "GO!", 722, 366, 330)]:
        img = canvas(w, h)
        place(img, fit(text_img(text, size, **style), w, h))
        save(name, img)


def skip():
    w, h = 392, 298
    img = canvas(w, h)
    m = Image.new("L", (w, h), 0)
    ImageDraw.Draw(m).polygon([(w, 0), (w, h), (0, h)], fill=255)
    tri = vgrad(w, h, rgba(LIGHT), rgba(DARK))
    tri.putalpha(m)
    img.alpha_composite(tri)
    t = text_img("Skip", 92, weight=2, fill=MINT)
    img.alpha_composite(t, (w - t.width - 22, h - t.height - 36))
    save("play-skip", img)


def scoreboard_explosions():
    for n, (w, h) in ((1, (78, 210)), (2, (84, 146))):
        img = canvas(w, h)
        m = Image.new("L", (w, h), 0)
        ImageDraw.Draw(m).ellipse((w * 0.3, 4, w * 0.7, h - 4), fill=255)
        img.alpha_composite(solid_with_mask(PALE, m.filter(ImageFilter.GaussianBlur(w / 6))))
        img.alpha_composite(solid_with_mask(WHITE, m.filter(ImageFilter.GaussianBlur(w / 14))))
        save(f"scoreboard-explosion-{n}", img)


# ----------------------------------------------------------------- results

def box(img, xy, label, colour):
    x0, y0, x1, y1 = xy
    layer = canvas(*img.size)
    d = ImageDraw.Draw(layer)
    d.rounded_rectangle(xy, 12, fill=rgba(colour, 150), outline=rgba(PALE, 170), width=3)
    img.alpha_composite(layer)
    t = text_img(label, 64, fill=rgba(PALE, 150))
    img.alpha_composite(t, (x0 + 18, y0 + 12))


def ranking():
    panel = canvas(1244, 1010)
    box(panel, (11, 10, 1233, 170), "Score", DARK)
    box(panel, (11, 180, 1233, 1000), "Results", DEEP)
    save("ranking-panel", panel)

    title = canvas(742, 248)
    place(title, fit(text_img("Ranking", 200, weight=2, gradient=(WHITE, PALE), glow=6,
                              glow_fill=DARK), 742, 248))
    save("ranking-title", title)

    graph = canvas(634, 304)
    gm = rounded_mask(634, 304, (2, 2, 631, 301), 6)
    g = vgrad(634, 304, rgba(DARK, 235), rgba(DEEP, 235))
    g.putalpha(gm)
    graph.alpha_composite(g)
    gd = ImageDraw.Draw(graph)
    for i in range(1, 4):
        gd.line([(2, i * 76), (631, i * 76)], fill=rgba(LIGHT, 40), width=2)
    gd.rounded_rectangle((2, 2, 631, 301), 6, outline=rgba(LIGHT, 220), width=4)
    graph.alpha_composite(text_img("performance", 30, fill=PALE), (12, 8))
    tt = text_img("time", 30, fill=PALE)
    graph.alpha_composite(tt, (620 - tt.width, 292 - tt.height))
    save("ranking-graph", graph)

    for name, text, w, h in [("ranking-maxcombo", "Max Combo", 324, 100),
                             ("ranking-accuracy", "Accuracy", 384, 116)]:
        img = canvas(w, h)
        t = fit(text_img(text, 88, fill=PALE), w, h)
        img.alpha_composite(t, (0, (h - t.height) // 2))
        save(name, img)

    perfect = canvas(956, 300)
    place(perfect, fit(text_img("Perfect", 230, weight=5, gradient=((240, 255, 170), GREEN),
                                outline=5, outline_fill=DEEP, glow=12, glow_fill=LIGHT), 956, 300))
    save("ranking-perfect", perfect)

    size_w, size_h = 1324, 1336
    overlay = canvas(size_w, size_h)
    rays = Image.new("L", (size_w, size_h), 0)
    rd = ImageDraw.Draw(rays)
    cx, cy = size_w / 2, size_h / 2
    for i in range(24):
        a0 = math.radians(i * 15)
        a1 = math.radians(i * 15 + 6)
        rd.polygon([(cx, cy), (cx + math.cos(a0) * 900, cy + math.sin(a0) * 900),
                    (cx + math.cos(a1) * 900, cy + math.sin(a1) * 900)], fill=60)
    fade = radial(size_w, 1.0, WHITE, 1.0).resize((size_w, size_h)).getchannel("A")
    overlay.alpha_composite(solid_with_mask(PALE, ImageChops.multiply(rays, fade)))
    save("ranking-background-overlay", overlay)

    grades = [
        ("x", "SS", ((250, 255, 190), (150, 220, 60))), ("xh", "SS", (WHITE, (170, 190, 180))),
        ("s", "S", ((240, 255, 160), (120, 200, 60))), ("sh", "S", (WHITE, (160, 180, 170))),
        ("a", "A", (LIGHT, DARK)), ("b", "B", ((140, 225, 215), (30, 140, 130))),
        ("c", "C", ((170, 180, 240), (90, 90, 190))), ("d", "D", ((255, 140, 130), (180, 40, 40))),
    ]
    for key, text, grad in grades:
        big = text_img(text, 640, weight=14, outline=14, outline_fill=WHITE, glow=10,
                       glow_fill=grad[1], gradient=grad)
        img = canvas(736, 890)
        place(img, fit(big, 720, 870))
        save(f"ranking-{key}", img)
        if key in ("xh", "sh"):
            continue
        small = canvas(68, 80)
        place(small, fit(text_img(text, 90, weight=4, outline=4, outline_fill=WHITE, gradient=grad), 66, 78))
        save(f"ranking-{key}-small", small)

    for name, text in [("pause-retry", "Retry"), ("pause-replay", "Replay"), ("ranking-back", "Back")]:
        w, h = 822, 244
        img = canvas(w, h)
        m = Image.new("L", (w, h), 0)
        ImageDraw.Draw(m).polygon([(30, 30), (w - 4, 30), (w - 4, h - 60), (w - 34, h - 30), (4, h - 30),
                                   (4, 56)], fill=255)
        btn = vgrad(w, h, rgba(LIGHT), rgba(DARK))
        btn.putalpha(m)
        img.alpha_composite(btn)
        ImageDraw.Draw(img).polygon([(30, 30), (w - 4, 30), (w - 4, h - 60), (w - 34, h - 30), (4, h - 30),
                                     (4, 56)], outline=rgba(DEEP), width=5)
        place(img, text_img(text, 110, weight=2, fill=WHITE, outline=3, outline_fill=DEEP))
        save(name, img)


MOD_COLOURS = {
    "difficulty_down": (90, 170, 90), "difficulty_up": (200, 90, 70), "automation": (70, 130, 200),
    "conversion": (150, 110, 200), "other": (120, 140, 130),
}
MOD_GROUP = {
    "NF": "difficulty_down", "EZ": "difficulty_down", "HT": "difficulty_down",
    "HR": "difficulty_up", "SD": "difficulty_up", "PF": "difficulty_up", "DT": "difficulty_up",
    "NC": "difficulty_up", "HD": "difficulty_up", "FI": "difficulty_up", "FL": "difficulty_up",
    "RX": "automation", "AP": "automation", "AT": "automation", "CN": "automation", "SO": "automation",
    "RD": "conversion", "MR": "conversion", "CO": "conversion",
}


def mod_icons(mods):
    for name, acronym in mods:
        w, h = 136, 132
        colour = MOD_COLOURS[MOD_GROUP.get(acronym, "conversion" if acronym.endswith("K") else "other")]
        img = canvas(w, h)
        m = rounded_mask(w, h, (6, 6, w - 7, h - 7), 18)
        face = vgrad(w, h, rgba(mix(colour, WHITE, 0.25)), rgba(mix(colour, BLACK, 0.3)))
        face.putalpha(m)
        img.alpha_composite(face)
        ImageDraw.Draw(img).rounded_rectangle((6, 6, w - 7, h - 7), 18, outline=rgba(WHITE, 230), width=5)
        place(img, fit(text_img(acronym, 64, weight=2, fill=WHITE), w - 30, h - 30))
        save(f"selection-mod-{name.lower()}", img)


# -------------------------------------------------------------- songselect

def piano_icon(size, colour=WHITE):
    img = canvas(size, size)
    d = ImageDraw.Draw(img)
    u = size / 32
    for i in range(4):
        x0 = (4 + i * 6.25) * u
        d.rounded_rectangle((x0, 5 * u, x0 + 5 * u, 23 * u), 1.2 * u, fill=rgba(colour))
    d.rounded_rectangle((4 * u, 24.5 * u, 28 * u, 27 * u), 1 * u, fill=rgba(colour))
    return img


def songselect():
    w, h = 2732, 310
    top = canvas(w, h)
    m = Image.new("L", (w, h), 0)
    edge = []
    for x in range(w + 1):
        if x <= 760:
            y = 298
        elif x >= 1000:
            y = 166
        else:
            t = (x - 760) / 240
            y = 298 - (298 - 166) * (0.5 - 0.5 * math.cos(math.pi * t))
        edge.append((x, y))
    ImageDraw.Draw(m).polygon([(0, 0), (w, 0)] + list(reversed(edge)), fill=235)
    band = vgrad(w, h, rgba(BLACK), rgba(DEEP))
    band.putalpha(m)
    top.alpha_composite(band)
    ImageDraw.Draw(top).line(edge, fill=rgba(LIGHT), width=4)
    save("songselect-top", top)

    bottom = canvas(640, 202)
    ImageDraw.Draw(bottom).rectangle((0, 16, 640, 202), fill=rgba(BLACK, 235))
    ImageDraw.Draw(bottom).line([(0, 17), (640, 17)], fill=rgba(LIGHT), width=4)
    save("songselect-bottom", bottom)

    mbb = vgrad(1398, 206, rgba(WHITE, 235), rgba((228, 240, 233), 235))
    save("menu-button-background", mbb)

    nr = canvas(686, 94)
    d = ImageDraw.Draw(nr)
    d.rectangle((2, 2, 683, 91), fill=rgba(BLACK, 230), outline=rgba(PALE), width=4)
    cup = canvas(60, 60)
    cd = ImageDraw.Draw(cup)
    cd.pieslice((8, -10, 52, 34), 0, 180, fill=rgba(WHITE))
    cd.rectangle((27, 30, 33, 44), fill=rgba(WHITE))
    cd.rectangle((18, 44, 42, 50), fill=rgba(WHITE))
    nr.alpha_composite(cup, (30, 17))
    place(nr, text_img("No records set!", 50, fill=LIGHT), 380, 47)
    save("selection-norecords", nr)

    for name, w, label, key, colour in [("selection-mode", 176, "Mode", None, (150, 120, 220)),
                                       ("selection-mods", 148, "Mods", "F1", (220, 110, 170)),
                                       ("selection-random", 148, "Random", "F2", LIGHT),
                                       ("selection-options", 154, "Options", "F3", (90, 170, 220))]:
        h = 180
        img = canvas(w, h)
        tile = vgrad(w, h, rgba((40, 52, 46)), rgba((14, 20, 17)))
        img.alpha_composite(tile)
        d = ImageDraw.Draw(img)
        d.rectangle((0, 0, w - 1, 5), fill=rgba(colour))
        d.rectangle((0, 0, w - 1, h - 1), outline=rgba((70, 90, 80)), width=2)
        t = fit(text_img(label, 40, fill=WHITE), w - 12, 60)
        place(img, t, w / 2, 120 if key is None else 92)
        if key:
            k = text_img(key, 28, fill=WHITE)
            img.alpha_composite(k, (w - k.width - 8, h - k.height - 8))
        save(name, img)

    star = canvas(91, 92)
    pts = []
    for i in range(10):
        r = 44 if i % 2 == 0 else 19
        a = math.radians(-90 + i * 36)
        pts.append((45.5 + math.cos(a) * r, 48 + math.sin(a) * r))
    ImageDraw.Draw(star).polygon(pts, fill=rgba(WHITE))
    save("star", star)

    save("mode-mania", piano_icon(496))
    save("mode-mania-small", piano_icon(64))

    tab = canvas(286, 48)
    ImageDraw.Draw(tab).rounded_rectangle((3, 3, 285, 60), 10, fill=rgba(WHITE))
    save("selection-tab", tab)

    cursor = canvas(152, 152)
    cd = ImageDraw.Draw(cursor)
    halo = canvas(152, 152)
    ImageDraw.Draw(halo).ellipse((22, 22, 130, 130), outline=rgba(LIGHT), width=14)
    cursor.alpha_composite(halo.filter(ImageFilter.GaussianBlur(8)))
    cd.ellipse((26, 26, 126, 126), outline=rgba(WHITE), width=12)
    cd.ellipse((40, 40, 112, 112), outline=rgba(GREEN), width=6)
    cd.ellipse((68, 68, 84, 84), fill=rgba(WHITE))
    save("cursor", cursor)

    back = canvas(200, 110)
    m = Image.new("L", back.size, 0)
    ImageDraw.Draw(m).polygon([(0, 0), (170, 0), (200, 110), (0, 110)], fill=255)
    face = vgrad(200, 110, rgba(LIGHT), rgba(DARK))
    face.putalpha(m)
    back.alpha_composite(face)
    d = ImageDraw.Draw(back)
    d.polygon([(28, 55), (50, 38), (50, 72)], fill=rgba(WHITE))
    back.alpha_composite(text_img("back", 44, fill=WHITE, weight=1), (62, 30))
    save("menu-back", back)


SKIN_INI = """[General]
Name: mania-replay-renderer default
Author: mania-replay-renderer
Version: latest
CursorCentre: 1

[Fonts]
ScorePrefix: score
ComboPrefix: score
"""


def write_table():
    lines = [
        "// Generated by tools/default-skin/generate.py — do not edit by hand.",
        "// File names are lowercase: skin lookups lowercase every probe.",
        "pub(super) const FILES: &[(&str, &[u8])] = &[",
    ]
    for file in sorted(FILES + ["skin.ini"]):
        lines.append(f'    ("{file.lower()}", include_bytes!("../../assets/default-skin/{file}")),')
    lines.append("];")
    TABLE.write_text("\n".join(lines) + "\n", encoding="utf-8", newline="\n")


def main(mods):
    if OUT.exists():
        shutil.rmtree(OUT)
    OUT.mkdir(parents=True)
    keys()
    notes()
    stage()
    lighting()
    judgements()
    score_fonts()
    scorebar()
    countdown()
    skip()
    scoreboard_explosions()
    ranking()
    mod_icons(mods)
    songselect()
    (OUT / "skin.ini").write_text(SKIN_INI, encoding="utf-8", newline="\n")
    write_table()
    print(f"{len(FILES)} images -> {OUT}")


# Mod icon names (stable enum name, acronym) — mirrors mods::STABLE_ENUM
# entries that carry an acronym.
MODS = [
    ("NoFail", "NF"), ("Easy", "EZ"), ("TouchDevice", "TD"), ("Hidden", "HD"), ("HardRock", "HR"),
    ("SuddenDeath", "SD"), ("DoubleTime", "DT"), ("Relax", "RX"), ("HalfTime", "HT"),
    ("Nightcore", "NC"), ("Flashlight", "FL"), ("Autoplay", "AT"), ("SpunOut", "SO"),
    ("Relax2", "AP"), ("Perfect", "PF"), ("Key4", "4K"), ("Key5", "5K"), ("Key6", "6K"),
    ("Key7", "7K"), ("Key8", "8K"), ("FadeIn", "FI"), ("Random", "RD"), ("Cinema", "CN"),
    ("Target", "TP"), ("Key9", "9K"), ("KeyCoop", "CO"), ("Key1", "1K"), ("Key3", "3K"),
    ("Key2", "2K"), ("ScoreV2", "V2"), ("Mirror", "MR"),
]

if __name__ == "__main__":
    main(MODS)
    sys.exit(0)
