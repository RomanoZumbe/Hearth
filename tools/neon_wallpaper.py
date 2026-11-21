#!/usr/bin/env python3
"""Generate the Neon Tokyo wallpaper (themes/neon-tokyo/wallpaper.webp): a night sky, a striped
sun, a skyline with lit windows and a glowing perspective grid. Original artwork, drawn from
code (deterministic: same seed, same image).

Usage: python3 tools/neon_wallpaper.py [output.webp] [width] [height]
Needs Pillow with WebP support.
"""
import random
import sys

from PIL import Image, ImageDraw, ImageFilter

PINK = (255, 60, 172)
CYAN = (0, 229, 255)
NAVY = (8, 11, 22)
VIOLET = (40, 14, 70)


def lerp(a, b, t):
    return tuple(round(x + (y - x) * t) for x, y in zip(a, b))


def main():
    out = sys.argv[1] if len(sys.argv) > 1 else "themes/neon-tokyo/wallpaper.webp"
    W = int(sys.argv[2]) if len(sys.argv) > 2 else 1920
    H = int(sys.argv[3]) if len(sys.argv) > 3 else 1080
    rnd = random.Random(1984)
    horizon = int(H * 0.64)

    img = Image.new("RGB", (W, H), NAVY)
    d = ImageDraw.Draw(img)
    # sky: navy at the top, violet then pink haze at the horizon
    for y in range(horizon):
        t = y / horizon
        col = lerp(NAVY, VIOLET, min(1, t * 1.3)) if t < 0.75 else lerp(VIOLET, (110, 24, 92), (t - 0.75) / 0.25)
        d.line([(0, y), (W, y)], fill=col)
    # stars
    for _ in range(int(W * H / 9000)):
        x, y = rnd.randrange(W), rnd.randrange(int(horizon * 0.7))
        b = rnd.randrange(90, 220)
        d.point((x, y), fill=(b, b, min(255, b + 30)))

    # sun with horizontal cuts, behind the skyline
    sun = Image.new("RGBA", (W, H), (0, 0, 0, 0))
    sd = ImageDraw.Draw(sun)
    r = int(H * 0.24)
    cx, cy = int(W * 0.62), horizon - int(r * 0.95)
    for y in range(cy - r, cy + r):
        t = (y - (cy - r)) / (2 * r)
        dy = abs(y - cy)
        if dy > r:
            continue
        half = int((r * r - dy * dy) ** 0.5)
        band = (y - cy) > 0 and ((y - cy) // max(4, int(r * 0.07))) % 2 == 1
        if band:
            continue
        sd.line([(cx - half, y), (cx + half, y)], fill=lerp((255, 214, 92), PINK, t) + (255,))
    glow = sun.filter(ImageFilter.GaussianBlur(radius=r * 0.3))
    for _ in range(2):
        img.paste(glow, (0, 0), glow)
    img.paste(sun, (0, 0), sun)

    # skyline: two layers of buildings with windows
    def skyline(base_col, height_frac, count, window_chance, seed_off):
        layer = Image.new("RGBA", (W, H), (0, 0, 0, 0))
        ld = ImageDraw.Draw(layer)
        x = -20
        while x < W:
            bw = rnd.randrange(int(W / count * 0.5), int(W / count * 1.5))
            bh = int(H * height_frac * rnd.uniform(0.35, 1.0))
            top = horizon - bh
            ld.rectangle([x, top, x + bw, horizon], fill=base_col + (255,))
            if rnd.random() < 0.25:  # antenna
                ax = x + bw // 2
                ld.line([(ax, top), (ax, top - rnd.randrange(10, 50))], fill=base_col + (255,), width=2)
                ld.ellipse([ax - 2, top - 52, ax + 2, top - 48], fill=PINK + (255,))
            for wy in range(top + 8, horizon - 6, 9):
                for wx in range(x + 5, x + bw - 5, 8):
                    if rnd.random() < window_chance:
                        c = CYAN if rnd.random() < 0.55 else (PINK if rnd.random() < 0.6 else (255, 210, 120))
                        ld.rectangle([wx, wy, wx + 3, wy + 4], fill=c + (rnd.randrange(120, 255),))
            x += bw + rnd.randrange(0, 6)
        return layer

    far = skyline((24, 16, 48), 0.30, 34, 0.10, 1)
    near = skyline((10, 8, 22), 0.21, 22, 0.16, 2)
    for layer in (far, near):
        g = layer.filter(ImageFilter.GaussianBlur(3))
        img.paste(g, (0, 0), g)
        img.paste(layer, (0, 0), layer)

    # floor: dark with a perspective grid in pink, glowing
    d = ImageDraw.Draw(img)
    for y in range(horizon, H):
        t = (y - horizon) / (H - horizon)
        d.line([(0, y), (W, y)], fill=lerp((30, 8, 40), (6, 6, 14), t ** 0.6))
    grid = Image.new("RGBA", (W, H), (0, 0, 0, 0))
    gd = ImageDraw.Draw(grid)
    vx = W // 2
    for i in range(-40, 41):
        x_bottom = vx + i * W / 14
        gd.line([(vx + i * 6, horizon), (x_bottom, H)], fill=PINK + (200,), width=2)
    for k in range(1, 26):
        t = (k / 25) ** 2.2
        y = int(horizon + (H - horizon) * t)
        gd.line([(0, y), (W, y)], fill=PINK + (int(80 + 150 * t),), width=2)
    gglow = grid.filter(ImageFilter.GaussianBlur(6))
    img.paste(gglow, (0, 0), gglow)
    img.paste(grid, (0, 0), grid)
    # horizon line glow
    hl = Image.new("RGBA", (W, H), (0, 0, 0, 0))
    ImageDraw.Draw(hl).line([(0, horizon), (W, horizon)], fill=CYAN + (255,), width=3)
    hg = hl.filter(ImageFilter.GaussianBlur(8))
    img.paste(hg, (0, 0), hg)
    img.paste(hl, (0, 0), hl)

    img.save(out, "WEBP", quality=80, method=6)
    print(f"wrote {out} ({W}x{H})")


if __name__ == "__main__":
    main()
