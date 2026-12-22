#!/usr/bin/env python3
"""Render the Kerang app icon (dark squircle + teal `>_`) into an .icns (or .ico).

Usage: make-icon.py <out.icns|out.ico>
Needs Pillow (python3 -m pip install pillow) and macOS `iconutil`.
"""
import os
import subprocess
import sys
import tempfile

from PIL import Image, ImageDraw, ImageFont

ACCENT = (110, 231, 211, 255)      # --accent #6ee7d3
BG_TOP = (24, 29, 46, 255)
BG_BOT = (9, 11, 19, 255)
STROKE = (255, 255, 255, 46)
S = 1024


def squircle(size, radius_ratio=0.225):
    """macOS-ish rounded square mask."""
    m = Image.new("L", (size, size), 0)
    d = ImageDraw.Draw(m)
    r = int(size * radius_ratio)
    d.rounded_rectangle([0, 0, size - 1, size - 1], radius=r, fill=255)
    return m


def render():
    # vertical gradient
    grad = Image.new("RGBA", (S, S))
    gd = ImageDraw.Draw(grad)
    for y in range(S):
        t = y / (S - 1)
        gd.line(
            [(0, y), (S, y)],
            fill=tuple(int(BG_TOP[i] * (1 - t) + BG_BOT[i] * t) for i in range(3)) + (255,),
        )
    img = Image.new("RGBA", (S, S), (0, 0, 0, 0))
    img.paste(grad, (0, 0), squircle(S))

    # inner highlight border
    border = Image.new("RGBA", (S, S), (0, 0, 0, 0))
    bd = ImageDraw.Draw(border)
    bd.rounded_rectangle(
        [6, 6, S - 7, S - 7], radius=int(S * 0.225) - 4, outline=STROKE, width=5
    )
    img = Image.alpha_composite(img, border)

    # `>_` glyph, monospaced bold
    d = ImageDraw.Draw(img)
    font_path = (
        "C:/Windows/Fonts/consolab.ttf"
        if os.name == "nt"
        else "/System/Library/Fonts/SFNSMono.ttf"
    )
    font = None
    for size in (430, 400, 360):
        try:
            font = ImageFont.truetype(font_path, size)
            break
        except OSError:
            pass
    if font is None:
        font = ImageFont.load_default()
    text = ">_"
    bbox = d.textbbox((0, 0), text, font=font)
    tw, th = bbox[2] - bbox[0], bbox[3] - bbox[1]
    x = (S - tw) / 2 - bbox[0]
    y = (S - th) / 2 - bbox[1] - 10
    d.text((x, y), text, font=font, fill=ACCENT)
    return img


def main():
    out = sys.argv[1] if len(sys.argv) > 1 else "AppIcon.icns"
    img = render()
    if out.endswith(".ico"):
        img.save(out, sizes=[(s, s) for s in (16, 24, 32, 48, 64, 128, 256)])
        print(out)
        return
    with tempfile.TemporaryDirectory() as tmp:
        iconset = os.path.join(tmp, "AppIcon.iconset")
        os.makedirs(iconset)
        for px in (16, 32, 128, 256, 512):
            for scale in (1, 2):
                size = px * scale
                name = f"icon_{px}x{px}{'@2x' if scale == 2 else ''}.png"
                img.resize((size, size), Image.LANCZOS).save(
                    os.path.join(iconset, name)
                )
        subprocess.run(["iconutil", "-c", "icns", iconset, "-o", out], check=True)
    print(out)


if __name__ == "__main__":
    main()
