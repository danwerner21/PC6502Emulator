#!/usr/bin/env python3
"""Draw the emulator's icon: a beige retro monitor showing a green "A>" prompt.

Usage:  python3 make-icon.py [out.ico] [preview.png]

Writes a multi-size Windows .ico (16-256 px) and, optionally, a 256 px PNG
preview. Needs Pillow. The .ico is committed as assets/pc6502.ico and embedded
into emulator.exe by build.rs; re-run this only to change the artwork.

The design is laid out on a 256-unit grid. Each size is drawn at 4x and scaled
down, so edges stay smooth. The prompt is built from 5x7 font pixels that are
8 units square, so at 32 px each font pixel is exactly one screen pixel. At 16
and 24 px text can't be read, so those sizes show a cursor bar instead.
"""
import sys

from PIL import Image, ImageDraw

CASE = (216, 207, 180)
CASE_SHADE = (176, 166, 138)
CASE_EDGE = (92, 84, 66)
CASE_LIGHT = (240, 234, 214)
BEZEL = (58, 56, 52)
SCREEN = (10, 38, 18)
SCANLINE = (14, 48, 23)
PHOSPHOR = (64, 255, 112)
PHOSPHOR_GLOW = (30, 120, 56)
LED = (90, 255, 120)

# 5x7 glyphs, one string per row, '#' = lit.
GLYPHS = {
    "A": [".###.", "#...#", "#...#", "#####", "#...#", "#...#", "#...#"],
    ">": ["#....", ".#...", "..#..", "...#.", "..#..", ".#...", "#...."],
    "_": [".....", ".....", ".....", ".....", ".....", ".....", "#####"],
}


def draw(size: int) -> Image.Image:
    ss = 4  # supersampling factor
    px = size * ss
    k = px / 256.0  # design units -> canvas pixels

    def box(x0, y0, x1, y1):
        return [round(x0 * k), round(y0 * k), round(x1 * k) - 1, round(y1 * k) - 1]

    img = Image.new("RGBA", (px, px), (0, 0, 0, 0))
    d = ImageDraw.Draw(img)
    edge = max(1, round(6 * k))

    # Stand: neck and foot.
    d.polygon([(104 * k, 196 * k), (152 * k, 196 * k), (164 * k, 226 * k), (92 * k, 226 * k)],
              fill=CASE_SHADE, outline=CASE_EDGE, width=edge)
    d.rounded_rectangle(box(56, 220, 200, 244), radius=10 * k,
                        fill=CASE, outline=CASE_EDGE, width=edge)

    # Case, with a lighter top edge for a little depth.
    d.rounded_rectangle(box(12, 12, 244, 206), radius=28 * k,
                        fill=CASE, outline=CASE_EDGE, width=edge)
    d.rounded_rectangle(box(22, 20, 234, 40), radius=12 * k, fill=CASE_LIGHT)

    # Bezel and screen.
    d.rounded_rectangle(box(30, 30, 226, 178), radius=18 * k, fill=BEZEL)
    d.rounded_rectangle(box(40, 40, 216, 168), radius=14 * k, fill=SCREEN)
    if size >= 48:
        for y in range(44, 166, 8):
            d.rectangle(box(44, y, 212, y + 3), fill=SCANLINE)

    # Power LED and a vent slot on the chin.
    d.ellipse(box(200, 184, 214, 198), fill=LED, outline=CASE_EDGE, width=max(1, edge // 2))
    d.rounded_rectangle(box(40, 188, 120, 194), radius=3 * k, fill=CASE_SHADE)

    if size >= 32:
        # "A>_" in 8-unit font pixels: 3 glyphs of 5 columns + 1 column gaps.
        unit = 8
        x, y = 56, 76
        for ch in "A>_":
            for row, bits in enumerate(GLYPHS[ch]):
                for col, bit in enumerate(bits):
                    if bit == "#":
                        x0, y0 = x + col * unit, y + row * unit
                        if size >= 64:
                            d.rectangle(box(x0 - 2, y0 - 2, x0 + unit + 2, y0 + unit + 2),
                                        fill=PHOSPHOR_GLOW)
                        d.rectangle(box(x0, y0, x0 + unit, y0 + unit), fill=PHOSPHOR)
            x += 6 * unit
    else:
        # Too small for text: a prompt bar and a cursor block.
        d.rectangle(box(56, 84, 132, 108), fill=PHOSPHOR)
        d.rectangle(box(148, 84, 180, 132), fill=PHOSPHOR)

    return img.resize((size, size), Image.LANCZOS)


def main() -> None:
    out = sys.argv[1] if len(sys.argv) > 1 else "pc6502.ico"
    sizes = [16, 24, 32, 48, 64, 128, 256]
    images = {s: draw(s) for s in sizes}
    images[256].save(out, format="ICO", sizes=[(s, s) for s in sizes],
                     append_images=[images[s] for s in sizes if s != 256])
    if len(sys.argv) > 2:
        # Preview: every size side by side, plus the 256 px icon.
        sheet = Image.new("RGBA", (256 + 16 + sum(sizes[:-1]) + 8 * len(sizes), 256), (255, 255, 255, 255))
        x = 0
        for s in reversed(sizes):
            sheet.alpha_composite(images[s], (x, 256 - s))
            x += s + 8
        sheet.save(sys.argv[2])


if __name__ == "__main__":
    main()
