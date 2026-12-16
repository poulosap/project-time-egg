"""Draw icon.svg's design with Pillow and save icon.ico (16-256 px) for Windows.

The geometry and colours are the same as icon.svg (a 256-unit square); it is drawn at 4x and
scaled down so every size is smooth. Run:  python make_icon.py  (needs Pillow).
"""
from pathlib import Path

from PIL import Image, ImageDraw

S = 4  # drawing scale
N = 256 * S
HERE = Path(__file__).resolve().parent


def p(x, y):
    return (x * S, y * S)


def lerp(a, b, t):
    return tuple(round(a[i] + (b[i] - a[i]) * t) for i in range(3))


def hexc(h):
    h = h.lstrip("#")
    return tuple(int(h[i : i + 2], 16) for i in (0, 2, 4))


DARK = hexc("#2a1a0e")


def gradient(kind):
    """A full-size RGB image of one of the icon's gradients."""
    img = Image.new("RGB", (N, N))
    px = img.load()
    for y in range(N):
        for x in range(N):
            u, v = x / S, y / S
            if kind == "bg":
                c = lerp(hexc("#1e2f3b"), hexc("#0f1820"), v / 256)
            elif kind == "bronze":
                t = u / 256
                c = lerp(hexc("#8a4f2a"), hexc("#c98a4b"), t * 2) if t < 0.5 else lerp(hexc("#c98a4b"), hexc("#8a4f2a"), (t - 0.5) * 2)
            else:  # gold, along the diagonal (40,40) -> (216,216)
                t = min(1, max(0, ((u - 40) + (v - 40)) / (2 * 176)))
                c = lerp(hexc("#f6d77a"), hexc("#b8862c"), t)
            px[x, y] = c
    return img


def paint(base, fill, draw_mask):
    mask = Image.new("L", (N, N), 0)
    draw_mask(ImageDraw.Draw(mask))
    layer = fill if isinstance(fill, Image.Image) else Image.new("RGB", (N, N), fill)
    base.paste(layer, (0, 0), mask)


def stroke(points, width):
    """Draw a thick polyline with round ends and joins."""
    def f(d):
        pts = [p(*q) for q in points]
        d.line(pts, fill=255, width=round(width * S), joint="curve")
        r = width * S / 2
        for x, y in (pts[0], pts[-1]):
            d.ellipse((x - r, y - r, x + r, y + r), fill=255)
    return f


def circle(cx, cy, r):
    def f(d):
        d.ellipse((p(cx - r, cy - r), p(cx + r, cy + r)), fill=255)
    return f


def main():
    bronze, gold = gradient("bronze"), gradient("gold")
    img = Image.new("RGBA", (N, N), (0, 0, 0, 0))
    rgb = Image.new("RGB", (N, N))
    # Background: rounded square.
    shape = Image.new("L", (N, N), 0)
    ImageDraw.Draw(shape).rounded_rectangle((p(8, 8), p(248, 248)), radius=52 * S, fill=255)
    rgb.paste(gradient("bg"), (0, 0), shape)
    # Crossbar: the quadratic arc M34 92 Q128 30 222 92.
    arc = []
    for i in range(65):
        t = i / 64
        x = (1 - t) ** 2 * 34 + 2 * (1 - t) * t * 128 + t * t * 222
        y = (1 - t) ** 2 * 92 + 2 * (1 - t) * t * 30 + t * t * 92
        arc.append((x, y))
    paint(rgb, DARK, stroke(arc, 30))
    paint(rgb, bronze, stroke(arc, 22))
    for a, b in [((52, 72), (57, 80)), ((72, 62), (76, 71)), ((93, 55), (95, 64)), ((163, 55), (161, 64)), ((184, 62), (180, 71)), ((204, 72), (199, 80))]:
        paint(rgb, DARK, stroke([a, b], 4))
    for cx in (34, 222):
        paint(rgb, DARK, circle(cx, 92, 8.5))
        paint(rgb, gold, circle(cx, 92, 5.5))
    # Stem: the clock hand, and its arrow tip.
    paint(rgb, DARK, stroke([(128, 62), (128, 196)], 22))
    paint(rgb, gold, stroke([(128, 62), (128, 196)], 13))
    arrow = [p(104, 186), p(128, 232), p(152, 186), p(128, 198)]
    paint(rgb, DARK, lambda d: d.polygon(arrow, fill=255, outline=255, width=4 * S))
    inner = [p(109, 190), p(128, 226), p(147, 190), p(128, 201)]
    paint(rgb, gold, lambda d: d.polygon(inner, fill=255))
    # Hub.
    paint(rgb, DARK, circle(128, 62, 19.5))
    paint(rgb, gold, circle(128, 62, 14.5))
    paint(rgb, DARK, circle(128, 62, 6))
    img.paste(rgb, (0, 0), shape)
    big = img.resize((256, 256), Image.LANCZOS)
    big.save(HERE / "icon.ico", sizes=[(16, 16), (24, 24), (32, 32), (48, 48), (64, 64), (128, 128), (256, 256)])
    big.save(HERE / "icon-256.png")


if __name__ == "__main__":
    main()
