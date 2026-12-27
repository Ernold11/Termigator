#!/usr/bin/env python3
"""Render the logo in all its forms from the status icons' crocodile, assets/status/croc-open.png: the app icon
(assets/icons/, termigator-icon.png, termigator.ico), the wordmark (termigator-logo.svg -> .png), the empty pane's
logo (termigator-croc.png) and its chomp (termigator-croc-chomp.gif: two bites, ending on the logo's pose; the head and
the lower jaw are cut apart and turned around the hinge). Needs Pillow, rsvg-convert, ImageMagick and Noto Sans."""
import io
import math
import pathlib
import subprocess
import tempfile

from PIL import Image, ImageChops, ImageDraw, ImageFilter

ROOT = pathlib.Path(__file__).resolve().parent.parent
ASSETS = ROOT / "assets"
K = 3  # working scale; the coordinates below are in the 256 px art times 3
N = 256 * K
HINGE = (625, 372)
# The head's outline where it covers the jaw, then around everything above the gap between the teeth.
HEAD = [(0, 388), (500, 388), (553, 396), (560, 418), (574, 440), (594, 458), (620, 467), (648, 466), (676, 456),
        (704, 437), (726, 410), (738, 385), (768, 370), (768, 0), (0, 0)]
# Opening per jaw (22 = the art, 5 = shut) and 1/100 s per frame, as in the old logo's chomp (tag v0.10.0).
ANGLES = (20, 16, 11, 7, 5, 7, 13, 20, 22, 20, 16, 11, 7, 5, 7, 12, 18, 22)
DELAYS = (6, 6, 5, 5, 4, 5, 5, 8, 6, 6, 6, 5, 5, 4, 5, 5, 6, 29)
HEAD_TURN, JAW_TURN = 12, 13.5  # degrees from the rest pose to shut
# The badged icons (ok, failed, question) hold a slightly longer crocodile with its jaw higher, its neck under the
# badge. These were fitted to it: turn (degrees), x and y scale, shift.
HEAD_FIT = (0.7, 1, 1.038, 0, 0)
JAW_FIT = (-3.3, 0.951, 0.935, -7, 16)
PAD = 60  # the muzzle swings out of the art's square
PIVOT = (HINGE[0] + PAD, HINGE[1] + PAD)
TILE = """<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 512 512"><defs><linearGradient id="b" x1="0" y1="0" x2="0" y2="1">
<stop offset="0" stop-color="#20222f"/><stop offset="1" stop-color="#0f1016"/></linearGradient></defs>
<rect x="24" y="24" width="464" height="464" rx="108" fill="url(#b)"/>
<rect x="25.5" y="25.5" width="461" height="461" rx="106.5" fill="none" stroke="#fff" stroke-opacity=".07" stroke-width="3"/>
<rect x="330" y="400" width="96" height="22" rx="11" fill="#d7e8dd" opacity=".9"/></svg>"""

art = Image.open(ASSETS / "status/croc-open.png").convert("RGBA").resize((N, N), Image.LANCZOS)
mask = Image.new("L", (N, N))
ImageDraw.Draw(mask).polygon(HEAD, fill=255)
soft = mask.filter(ImageFilter.GaussianBlur(1))
head, jaw = art.copy(), art.copy()
head.putalpha(ImageChops.multiply(art.getchannel("A"), soft))

# The jaw goes on under the head: grow its colours into the covered part, up to its own top edge.
hidden = Image.new("L", (N, N))
ImageDraw.Draw(hidden).polygon([(540, 406), HINGE, (740, 372), (740, 480), (540, 480)], fill=255)
hidden = ImageChops.multiply(ImageChops.multiply(hidden, mask.filter(ImageFilter.MaxFilter(9))), art.getchannel("A"))
visible = ImageChops.multiply(art.getchannel("A"), ImageChops.invert(mask.filter(ImageFilter.MaxFilter(9))))
fill = Image.new("RGBA", (N, N))
fill.paste(art, (0, 0), visible.point(lambda v: 255 if v > 250 else 0))
grown = fill.copy()
for radius in (4, 8, 16, 32, 64):
    blur = fill.convert("RGBa").filter(ImageFilter.GaussianBlur(radius)).convert("RGBA")
    blur.putalpha(blur.getchannel("A").point(lambda v: min(255, v * 4)))
    grown = Image.alpha_composite(blur, grown)
under = Image.alpha_composite(Image.new("RGBA", (N, N), (3, 118, 48, 255)), grown)
under.putalpha(hidden)
jaw.putalpha(visible)
jaw = Image.alpha_composite(under, jaw)


# The mouth's dark corner.
corner = Image.new("L", (N, N))
ImageDraw.Draw(corner).polygon([(455, 440), (553, 400), (640, 366), (640, 440), (560, 452), (500, 452)], fill=130)
corner = ImageChops.multiply(corner.filter(ImageFilter.GaussianBlur(3)), jaw.getchannel("A"))
jaw.paste((4, 92, 42, 255), (0, 0), ImageChops.multiply(corner, corner.point(lambda v: 255 if v else 0)))


def fitted(part, turn, sx, sy, dx, dy):
    c, n = math.cos(math.radians(turn)), math.sin(math.radians(turn))
    inverse = (c / sx, -n / sy, n / sx, c / sy)
    x, y = PIVOT[0] + dx, PIVOT[1] + dy
    return part.transform((N + 2 * PAD, N + 2 * PAD), Image.AFFINE,
                          (inverse[0], inverse[1], HINGE[0] - inverse[0] * x - inverse[1] * y,
                           inverse[2], inverse[3], HINGE[1] - inverse[2] * x - inverse[3] * y), Image.BICUBIC)


head, jaw = fitted(head, *HEAD_FIT), fitted(jaw, *JAW_FIT)


def frame(angle, size):
    shut = (22 - angle) / 17
    croc = Image.alpha_composite(jaw.rotate(-JAW_TURN * shut, Image.BICUBIC, center=PIVOT),
                                 head.rotate(HEAD_TURN * shut, Image.BICUBIC, center=PIVOT))
    s = 2 * 448
    png = subprocess.run(["rsvg-convert", "-w", str(s)], input=TILE.encode(), capture_output=True, check=True).stdout
    tile = Image.open(io.BytesIO(png)).convert("RGBA")
    scale = s * 0.72 / N
    width = round(croc.width * scale)
    at = (round(s * 0.19 - PAD * scale), round(s * 0.125 - PAD * scale))
    tile.alpha_composite(croc.resize((width, width), Image.LANCZOS), at)
    return tile.resize((size, size), Image.LANCZOS)


def small_icon(icon, size):
    # Trim the transparent inset and sharpen the colour without changing edge coverage.
    icon = icon.crop((24, 24, 488, 488)).resize((size, size), Image.LANCZOS)
    sharpened = icon.convert("RGB").filter(ImageFilter.UnsharpMask(radius=0.65, percent=85, threshold=3))
    sharpened.putalpha(icon.getchannel("A"))
    return sharpened


frame(22, 448).save(ASSETS / "termigator-croc.png", optimize=True)
icon = frame(22, 512)
for size in (16, 24, 32):
    small = small_icon(icon, size)
    small.save(ASSETS / f"icons/termigator-{size}.png", optimize=True)
    if size != 24:
        small.save(ROOT / f"docs/images/favicon-{size}.png", optimize=True)
for size in (48, 64, 128, 256):
    frame(22, size).save(ASSETS / f"icons/termigator-{size}.png", optimize=True)
icon.save(ASSETS / "icons/termigator-512.png", optimize=True)
icon.save(ASSETS / "termigator-icon.png", optimize=True)
subprocess.run(["magick", *(str(ASSETS / f"icons/termigator-{n}.png") for n in (16, 24, 32, 48, 64, 128, 256)),
                "-compress", "None", str(ASSETS / "termigator.ico")], check=True)
# The banner embeds termigator-croc.png.
subprocess.run(["rsvg-convert", str(ASSETS / "termigator-logo.svg"), "-o", str(ASSETS / "termigator-logo.png")], check=True)
with tempfile.TemporaryDirectory() as tmp:
    args = []
    for i, (angle, delay) in enumerate(zip(ANGLES, DELAYS, strict=True)):
        frame(angle, 224).save(f"{tmp}/{i:02}.png")
        args += ["-delay", str(delay), f"{tmp}/{i:02}.png"]
    subprocess.run(["magick", "-dispose", "Background", *args, "-channel", "A", "-threshold", "50%", "+channel",
                    "-loop", "0", str(ASSETS / "termigator-croc-chomp.gif")], check=True)
