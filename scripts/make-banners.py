#!/usr/bin/env python3
"""Rebuild the README banner and the link previews after changing the icon.

Requires Pillow, fontconfig and Noto Sans (with Noto Sans Mono). Upload assets/github-social.png
manually under GitHub Settings → General → Social preview. GitHub Pages uses social.png.
"""
import subprocess
from pathlib import Path

from PIL import Image, ImageDraw, ImageFont

ROOT = Path(__file__).resolve().parents[1]
ASSETS = ROOT / "assets"
IMAGES = ROOT / "docs/images"
GREEN = "#4ee05a"
# GitHub's dark canvas: the README banner blends into the dark theme and is a flat card on the light one.
BACK = "#0d1117"


def font(size, style, family="Noto Sans"):
    found, path = subprocess.check_output(
        ["fc-match", "-f", "%{family}\n%{file}", f"{family}:style={style}"], text=True
    ).splitlines()
    if family not in found.split(","):
        raise SystemExit(f"Install {family} before rendering the banners.")
    return ImageFont.truetype(path, size * 2)


class Canvas:
    """Coordinates are in output pixels; everything is drawn at 2x and downsampled once."""

    def __init__(self, width, height):
        self.size = (width, height)
        self.image = Image.new("RGB", (width * 2, height * 2), BACK)
        self.draw = ImageDraw.Draw(self.image)

    def icon(self, x, y, side):
        icon = Image.open(ASSETS / "icons/termigator-512.png").convert("RGBA")
        icon = icon.resize((side * 2, side * 2), Image.Resampling.LANCZOS)
        self.image.paste(icon, (x * 2, y * 2), icon)

    def name(self, x, baseline, size):
        title = font(size, "Bold")
        left = x * 2
        for word, colour in [("T", GREEN), ("ermigator", "#f4f6f8")]:
            self.draw.text((left, baseline * 2), word, font=title, fill=colour, anchor="ls")
            left += title.getlength(word)
        unit = size / 100 * 2
        self.draw.rounded_rectangle(
            (left + 12 * unit, (baseline - size * 0.14) * 2, left + 54 * unit, baseline * 2), 6, GREEN
        )

    def text(self, x, baseline, words, face, colour, anchor="ls"):
        self.draw.text((x * 2, baseline * 2), words, font=face, fill=colour, anchor=anchor)

    def result(self):
        return self.image.resize(self.size, Image.Resampling.LANCZOS)


def readme():
    c = Canvas(1600, 500)
    c.icon(148, 82, 336)
    c.name(558, 273, 151)
    c.text(566, 385, "Open a shell, I don't bite", font(58, "Regular"), "#d5dedb")
    mask = Image.new("L", (3200, 1000))
    ImageDraw.Draw(mask).rounded_rectangle((0, 0, 3199, 999), 120, 255)
    card = c.result().convert("RGBA")
    card.putalpha(mask.resize(c.size, Image.Resampling.LANCZOS))
    return card


def preview():
    c = Canvas(1280, 640)
    c.icon(100, 152, 268)
    c.name(427, 305, 122)
    c.text(434, 389, "Open a shell, I don't bite", font(46, "Regular"), "#d5dedb")
    c.draw.line((139 * 2, 465 * 2, 1141 * 2, 465 * 2), fill="#3a4a44", width=2)
    mono = font(31, "Regular", "Noto Sans Mono")
    c.text(640, 546, "SSH · RDP · VNC · Telnet · Serial", mono, "#a9c4b4", "ms")
    return c.result()


if __name__ == "__main__":
    readme().save(ASSETS / "termigator-banner.png", optimize=True)
    social = preview()
    social.save(ASSETS / "github-social.png", optimize=True)
    social.crop((31, 0, 1249, 640)).resize((1200, 630), Image.Resampling.LANCZOS).save(IMAGES / "social.png", optimize=True)
