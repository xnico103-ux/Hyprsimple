#!/usr/bin/env python3
"""Dessine le fond d'écran du thème « cyberpunk » (themes/cyberpunk.webp).

Œuvre entièrement procédurale : ville-néon sous la pluie, anneau holographique brisé,
métro aérien et reflets sur sol mouillé. Graine fixe : le même dessin à chaque fois.
Usage : python3 themes/art/cyberpunk.py themes/cyberpunk.webp   (demande numpy et Pillow)
"""
import sys
import numpy as np
from PIL import Image, ImageDraw, ImageFilter, ImageChops

W, H = 2560, 1440
HORIZON = 1080  # ligne du sol mouillé
rng = np.random.default_rng(2077_12)

CYAN = (0, 240, 255)
MAGENTA = (255, 42, 109)
AMBER = (255, 190, 80)
VIOLET = (130, 60, 255)


def gradient(stops):
    """Dégradé vertical à partir de (position 0..1, couleur)."""
    y = np.linspace(0, 1, H)
    pos = [s[0] for s in stops]
    cols = np.array([s[1] for s in stops], float)
    line = np.stack([np.interp(y, pos, cols[:, i]) for i in range(3)], 1)
    return np.repeat(line[:, None, :], W, 1)


def layer():
    return Image.new("RGB", (W, H), (0, 0, 0))


def add(base, img, k=1.0):
    """Lumière additive."""
    return base + np.asarray(img, float) * k


def glow(base, img, radii=((2, 1.0), (10, 0.9), (40, 0.6))):
    for r, k in radii:
        base = add(base, img.filter(ImageFilter.GaussianBlur(r)), k)
    return base


def radial(cx, cy, rx, ry, color, k):
    y, x = np.mgrid[0:H, 0:W]
    d = ((x - cx) / rx) ** 2 + ((y - cy) / ry) ** 2
    return np.exp(-d)[..., None] * np.array(color, float) * k


def scale(c, k):
    return tuple(int(v * k) for v in c)


# ── ciel ────────────────────────────────────────────────────────────────
img = gradient([(0.0, (5, 4, 14)), (0.35, (12, 8, 32)), (0.62, (40, 14, 62)), (0.75, (86, 22, 84)), (1.0, (8, 5, 18))])
img += radial(1720, 900, 900, 330, MAGENTA, 0.20)
img += radial(520, 980, 800, 260, CYAN, 0.13)
img += radial(1750, 520, 520, 520, VIOLET, 0.13)

# ── anneau holographique brisé, derrière la grande tour ─────────────────
ring = layer()
d = ImageDraw.Draw(ring)
cx, cy = 1760, 520
for r, width, col, arcs in [
    (390, 10, CYAN, [(150, 318), (332, 388), (48, 96)]),
    (352, 2, CYAN, [(0, 360)]),
    (430, 3, MAGENTA, [(190, 262), (280, 300), (10, 76)]),
    (300, 24, MAGENTA, [(205, 238), (335, 352)]),
    (482, 1, CYAN, [(120, 250), (290, 60)]),
]:
    for a, b in arcs:
        d.arc((cx - r, cy - r, cx + r, cy + r), a, b, fill=col, width=width)
for a in np.arange(0, 360, 3):  # graduations
    t = np.radians(a)
    r0, r1 = 450, 460 if a % 15 else 472
    d.line((cx + r0 * np.cos(t), cy + r0 * np.sin(t), cx + r1 * np.cos(t), cy + r1 * np.sin(t)), fill=scale(CYAN, 0.55), width=1)
# Tranches décalées : l'hologramme « décroche ».
for y0, hh, dx in [(330, 14, 34), (462, 8, -52), (610, 20, 22), (700, 5, -30)]:
    band = ring.crop((0, y0, W, y0 + hh))
    ring.paste((0, 0, 0), (0, y0, W, y0 + hh))
    ring.paste(band, (dx, y0))
scan = np.asarray(ring, float)
scan[::5] *= 0.35
ring = Image.fromarray(scan.astype(np.uint8))
img = glow(img, ring, ((1, 0.85), (8, 0.55), (34, 0.45)))


# ── ville en plans successifs (brume entre chaque) ──────────────────────
def city(img, base_y, hmin, hmax, wmin, wmax, body, rim, win_p, win_k, cell, landmark=False):
    mask = Image.new("L", (W, H), 0)
    md = ImageDraw.Draw(mask)
    lights = layer()
    ld = ImageDraw.Draw(lights)
    towers = []
    x = -40
    while x < W:
        w = int(rng.integers(wmin, wmax))
        h = int(rng.integers(hmin, hmax))
        towers.append((x, base_y - h, w, h))
        x += w + int(rng.integers(-12, 26))
    if landmark:  # la grande tour, au centre de l'anneau
        towers.append((1690, 300, 140, base_y - 300))
    for x, top, w, h in towers:
        md.rectangle((x, top, x + w, H), fill=255)
        kind = rng.integers(0, 4)
        if kind == 0:  # couronne en retrait
            md.rectangle((x + w * 0.2, top - 38, x + w * 0.8, top), fill=255)
        elif kind == 1:  # toit biseauté
            md.polygon((x, top, x + w, top, x + w, top - 46), fill=255)
        elif kind == 2:  # antennes
            for ax in (0.3, 0.62):
                md.line((x + w * ax, top, x + w * ax, top - int(rng.integers(30, 110))), fill=255, width=3)
        cw, ch = cell
        tint = [CYAN, AMBER, (190, 200, 255), MAGENTA][rng.choice(4, p=[0.34, 0.26, 0.28, 0.12])]
        for wy in range(top + 14, base_y - 8, ch * 2):
            floor_lit = rng.random() < 0.82
            for wx in range(x + 8, x + w - 8 - cw, cw * 2):
                if floor_lit and rng.random() < win_p:
                    ld.rectangle((wx, wy, wx + cw, wy + ch - 1), fill=scale(tint, win_k * rng.uniform(0.35, 1.0)))
        if rng.random() < 0.20:  # arête éclairée
            edge = x if rng.random() < 0.5 else x + w
            ld.line((edge, top, edge, base_y), fill=scale(rim, 0.75), width=2)
    m = np.asarray(mask, float)[..., None] / 255
    shade = gradient([(0, body), (1, scale(body, 0.55))])
    img = img * (1 - m) + shade * m
    lights = Image.composite(lights, layer(), mask)
    return glow(img, lights, ((0, 1.0), (7, 0.55)))


def haze(img, y, spread, color, k):
    yy = np.arange(H)[:, None, None]
    a = np.exp(-(((yy - y) / spread) ** 2)) * k
    return img * (1 - a) + np.array(color, float) * a


img = city(img, HORIZON, 210, 520, 40, 110, (34, 18, 62), VIOLET, 0.30, 0.42, (4, 4))
img = haze(img, HORIZON - 80, 190, (96, 34, 110), 0.50)
img = city(img, HORIZON, 140, 620, 70, 170, (19, 11, 40), CYAN, 0.24, 0.66, (6, 7), landmark=True)

# Liserés de la grande tour.
tw = layer()
d = ImageDraw.Draw(tw)
for x, c in ((1690, CYAN), (1830, MAGENTA)):
    d.line((x, 300, x, HORIZON), fill=c, width=3)
for y in range(340, 760, 84):
    d.line((1712, y, 1808, y), fill=scale(CYAN, 0.8), width=2)
d.line((1760, 190, 1760, 300), fill=scale(CYAN, 0.7), width=3)
d.ellipse((1755, 184, 1765, 194), fill=MAGENTA)
img = glow(img, tw, ((1, 0.9), (12, 0.7)))

img = haze(img, HORIZON - 30, 130, (70, 24, 86), 0.42)


# ── enseignes verticales : glyphes inventés, aucun texte réel ───────────
def sign(d, x, y, w, n, col):
    d.rectangle((x - 8, y - 10, x + w + 8, y + n * (w + 10) + 4), outline=scale(col, 0.8), width=2)
    for i in range(n):
        gy = y + i * (w + 10)
        pts = [0, w // 2, w]
        for _ in range(int(rng.integers(3, 6))):
            a, b = rng.choice(pts), rng.choice(pts)
            if rng.random() < 0.55:
                c = rng.choice(pts)
                d.line((x + min(a, b), gy + c, x + max(a, b) + (4 if a == b else 0), gy + c), fill=col, width=4)
            else:
                c = rng.choice(pts)
                d.line((x + c, gy + min(a, b), x + c, gy + max(a, b) + (4 if a == b else 0)), fill=col, width=4)


front = city(img, HORIZON + 4, 70, 300, 130, 300, (9, 6, 22), MAGENTA, 0.12, 0.55, (9, 10))
# Deux grandes tours encadrent la scène.
m = Image.new("L", (W, H), 0)
md = ImageDraw.Draw(m)
md.polygon(((-10, 330), (150, 330), (206, 386), (206, H), (-10, H)), fill=255)
md.polygon(((2350, 250), (W, 250), (W, H), (2308, H), (2308, 292)), fill=255)
a = np.asarray(m, float)[..., None] / 255
img = front * (1 - a) + np.array((7, 5, 18), float) * a
signs = layer()
d = ImageDraw.Draw(signs)
sign(d, 98, 440, 46, 6, MAGENTA)
sign(d, 2396, 360, 58, 5, CYAN)
sign(d, 620, 790, 28, 3, CYAN)
sign(d, 1188, 800, 30, 2, AMBER)
sign(d, 2100, 760, 30, 3, MAGENTA)
for pts, col in [
    (((-10, 330), (150, 330), (206, 386), (206, HORIZON)), CYAN),
    (((2308, HORIZON), (2308, 292), (2350, 250), (W, 250)), MAGENTA),
]:
    d.line(pts, fill=col, width=3)
# Vitrines et bandeaux au ras de la rue.
for x0, x1, col in [(250, 520, MAGENTA), (760, 930, AMBER), (1040, 1150, CYAN), (1330, 1600, MAGENTA), (1890, 2040, CYAN), (2170, 2290, AMBER)]:
    d.line((x0, HORIZON - 34, x1, HORIZON - 34), fill=col, width=4)
    for wx in range(x0 + 6, x1 - 14, 26):
        d.rectangle((wx, HORIZON - 24, wx + 16, HORIZON - 6), fill=scale(col, rng.uniform(0.15, 0.45)))
img = glow(img, signs, ((0, 1.0), (6, 0.8), (26, 0.7)))

# ── métro aérien et sa traînée ──────────────────────────────────────────
rail = Image.new("L", (W, H), 0)
md = ImageDraw.Draw(rail)
ry = lambda x: 962 - 46 * np.sin((x / W) * np.pi * 0.9 + 0.2)
md.line([(x, ry(x) + 16) for x in range(0, W + 20, 20)], fill=255, width=14)
for x in range(180, W, 330):
    md.rectangle((x, ry(x) + 16, x + 12, HORIZON + 4), fill=255)
a = np.asarray(rail, float)[..., None] / 255
img = img * (1 - a) + np.array((6, 4, 16), float) * a
train = layer()
d = ImageDraw.Draw(train)
d.line([(x, ry(x) + 9) for x in range(0, W + 20, 20)], fill=scale(MAGENTA, 0.55), width=2)
for x in range(860, 1500, 30):
    k = 0.25 + 0.75 * (x - 860) / 640
    d.polygon([(x, ry(x) - 12), (x + 20, ry(x + 20) - 12), (x + 20, ry(x + 20) + 2), (x, ry(x) + 2)], fill=scale(CYAN, k))
d.line([(x, ry(x) - 4) for x in range(420, 880, 20)], fill=scale(CYAN, 0.28), width=4)
img = glow(img, train, ((0, 1.0), (8, 0.8), (30, 0.5)))


# ── pluie ───────────────────────────────────────────────────────────────
def rain(n, length, k, blur):
    r = layer()
    d = ImageDraw.Draw(r)
    for _ in range(n):
        x, y = rng.uniform(-200, W), rng.uniform(-100, HORIZON)
        ln = rng.uniform(*length)
        c = scale((150, 190, 255), rng.uniform(0.3, 1.0) * k)
        d.line((x, y, x + ln * 0.18, y + ln), fill=c, width=1)
    return r.filter(ImageFilter.GaussianBlur(blur))


img = add(img, rain(2600, (14, 46), 0.34, 0.4))
img = add(img, rain(90, (90, 210), 0.30, 1.4))

# ── sol mouillé : le reflet de la scène, haché par les rides ────────────
img = np.clip(img, 0, 255)
depth = H - HORIZON
mirror = img[HORIZON - depth * 2:HORIZON:2][::-1].copy()
mirror = np.asarray(Image.fromarray(mirror.astype(np.uint8)).filter(ImageFilter.BoxBlur(1)).filter(ImageFilter.GaussianBlur(2)), float)
out = np.empty_like(mirror)
for i in range(depth):
    t = i / depth
    shift = int(np.sin(i * 0.55) * (2 + 22 * t) + rng.normal(0, 1 + 6 * t))
    ripple = 1.05 if (i // max(2, int(2 + 6 * t))) % 2 else 0.62
    out[i] = np.roll(mirror[i], shift, axis=0) * ripple * (1 - 0.45 * t)
img[HORIZON:] = out * 1.18 + np.array((5, 3, 14), float)
edge = layer()
d = ImageDraw.Draw(edge)
d.line((0, HORIZON, W, HORIZON), fill=scale(CYAN, 0.45), width=2)
img = glow(img, edge, ((0, 1.0), (6, 0.8)))

# ── finition : vignette, calme en haut pour la barre, grain ─────────────
y, x = np.mgrid[0:H, 0:W]
vig = 1 - 0.38 * np.clip((((x - W / 2) / (W * 0.62)) ** 2 + ((y - H * 0.55) / (H * 0.75)) ** 2) - 0.35, 0, 1)
img *= vig[..., None]
img += rng.normal(0, 1.6, (H, W, 1))
rgb = Image.fromarray(np.clip(img, 0, 255).astype(np.uint8))
# Aberration chromatique discrète vers les bords.
r, g, b = rgb.split()
r = r.resize((W + 6, H + 4), Image.LANCZOS).crop((3, 2, W + 3, H + 2))
rgb = Image.merge("RGB", (r, g, b))
rgb.save(sys.argv[1], "WEBP", quality=88, method=6)
