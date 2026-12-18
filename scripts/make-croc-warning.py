#!/usr/bin/env python3
"""assets/status/croc-warning.png from croc-ok.png: the green accents (marks, underline, badge) turned orange, the tick
replaced by "!". Usage: scripts/make-croc-warning.py assets/status/croc-ok.png assets/status/croc-warning.png (numpy, Pillow)."""
import colorsys, sys
import numpy as np
from PIL import Image, ImageDraw

src, dst = sys.argv[1], sys.argv[2]
HUE = float(sys.argv[3]) if len(sys.argv) > 3 else 0.075
BRIGHT = float(sys.argv[4]) if len(sys.argv) > 4 else 1.3
im = Image.open(src).convert('RGBA')
a = np.asarray(im).astype(np.float64)
H = W = 192
CX, CY, R = 148.8, 130.0, 28.6          # the badge, measured on croc-ok.png
yy, xx = np.mgrid[0:H, 0:W].astype(np.float64)
dist = np.hypot(xx - CX, yy - CY)
badge = dist < R
marks = (xx > 146) & (yy < 70)
underline = (yy >= 149) & (xx < CX - 15)

# 1. the tick out: inside the disc, white pixels (grown 2 px) refilled smoothly from the disc
rgb = a[..., :3].copy()
white = (rgb.min(axis=2) > 150) & (dist < R - 5)
grow = white.copy()
for _ in range(2):
    grow = grow | np.roll(grow, 1, 0) | np.roll(grow, -1, 0) | np.roll(grow, 1, 1) | np.roll(grow, -1, 1)
grow &= dist < R - 4
for _ in range(3000):
    rgb[grow] = ((np.roll(rgb, 1, 0) + np.roll(rgb, -1, 0) + np.roll(rgb, 1, 1) + np.roll(rgb, -1, 1)) / 4)[grow]

# 2. green to orange where the accents are (the crocodile keeps its green)
def recolour(r, g, b):
    h, s, v = colorsys.rgb_to_hsv(r / 255, g / 255, b / 255)
    if 0.2 < h < 0.48 and s > 0.25:
        r, g, b = colorsys.hsv_to_rgb(HUE, min(1, s * 1.08), min(1, v * BRIGHT))
        return r * 255, g * 255, b * 255
    return None
zone = badge | marks | underline
for y, x in zip(*np.nonzero(zone)):
    c = recolour(*rgb[y, x])
    if c:
        rgb[y, x] = c
a[..., :3] = rgb
out = Image.fromarray(a.clip(0, 255).astype(np.uint8), 'RGBA')

# 3. a white "!" on the badge's centre, as heavy as the tick was
K = 8
layer = Image.new('RGBA', (W * K, H * K))
d = ImageDraw.Draw(layer)
bw, dot = 6.2 * K, 6.8 * K
top, bot = (CY - 16.5) * K, (CY + 16.5) * K
gap = 3.2 * K
d.rounded_rectangle((CX * K - bw / 2, top, CX * K + bw / 2, bot - dot - gap), radius=bw / 2, fill=(255, 255, 255, 255))
d.ellipse((CX * K - dot / 2, bot - dot, CX * K + dot / 2, bot), fill=(255, 255, 255, 255))
out.alpha_composite(layer.resize((W, H), Image.LANCZOS))
out.save(dst)
