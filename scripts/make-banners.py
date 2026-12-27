#!/usr/bin/env python3
"""Rebuild the README and link previews after changing docs/images/main.png or the icon.

Requires Pillow, fontconfig and Noto Sans. Upload assets/github-social.png manually
under GitHub Settings → General → Social preview. GitHub Pages uses social.png.
"""
import subprocess
from pathlib import Path

from PIL import Image, ImageDraw, ImageFont

ROOT = Path(__file__).resolve().parents[1]
ASSETS = ROOT / "assets"
IMAGES = ROOT / "docs/images"
GREEN = "#4ee05a"


def font(size, style):
    family, path = subprocess.check_output(
        ["fc-match", "-f", "%{family}\n%{file}", f"Noto Sans:style={style}"], text=True
    ).splitlines()
    if "Noto Sans" not in family.split(","):
        raise SystemExit("Install Noto Sans before rendering the banners.")
    return ImageFont.truetype(path, size)


def banner(height, top, window):
    # Compose at 2x so the type and the screenshot share the same downsampling.
    canvas = Image.new("RGB", (2560, height * 2), "#0b0c11")
    draw = ImageDraw.Draw(canvas)
    icon = Image.open(ASSETS / "icons/termigator-512.png").convert("RGBA")
    icon = icon.resize((436, 436), Image.Resampling.LANCZOS)
    canvas.paste(icon, (364, top * 2), icon)
    title = font(210, "Bold")
    x, y = 864, (top + 114) * 2
    for word, colour in [("T", GREEN), ("ermigator", "#f4f6f8")]:
        draw.text((x, y), word, font=title, fill=colour, anchor="ls")
        x += title.getlength(word)
    draw.rounded_rectangle((x + 14, y - 24, x + 109, y), 4, GREEN)
    draw.text((878, (top + 181) * 2), "Open a shell, I don't bite",
              font=font(80, "Regular"), fill="#d5dedb", anchor="ls")

    shot = Image.open(IMAGES / "main.png").convert("RGB")
    shot = shot.resize((2288, round(2288 * shot.height / shot.width)), Image.Resampling.LANCZOS)
    mask = Image.new("L", shot.size)
    ImageDraw.Draw(mask).rounded_rectangle((0, 0, shot.width - 1, shot.height - 1), 14, 255)
    canvas.paste(shot, (136, window * 2), mask)
    return canvas.resize((1280, height), Image.Resampling.LANCZOS)


if __name__ == "__main__":
    banner(400, 7, 235).save(ASSETS / "termigator-banner.png")
    banner(640, 34, 292).save(ASSETS / "github-social.png")
    banner(672, 34, 292).resize((1200, 630), Image.Resampling.LANCZOS).save(IMAGES / "social.png")
