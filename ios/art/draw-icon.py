"""Draws the Driftwave icon: a bold geometric D, with a wave in its bowl, on a gradient."""
import math, sys
from PIL import Image, ImageDraw, ImageFilter

S = 4096  # drawn large, then scaled down for smooth edges
out = sys.argv[1]

# diagonal gradient, deep violet to ocean teal
top, bottom = (88, 40, 196), (0, 184, 196)
grad = Image.new("RGB", (S, S))
px = grad.load()
row = Image.linear_gradient("L").resize((S, S))
diag = Image.new("L", (S, S))
dp = diag.load()
for y in range(0, S, 4):
    for x in range(0, S, 4):
        v = int(255 * (x + y) / (2 * S))
        for yy in range(y, min(y + 4, S)):
            for xx in range(x, min(x + 4, S)):
                dp[xx, yy] = v
grad = Image.composite(Image.new("RGB", (S, S), bottom), Image.new("RGB", (S, S), top), diag)

# a soft glow behind the letter
glow = Image.new("L", (S, S), 0)
ImageDraw.Draw(glow).ellipse([S * 0.18, S * 0.18, S * 0.86, S * 0.86], fill=90)
glow = glow.filter(ImageFilter.GaussianBlur(S * 0.08))
grad = Image.composite(Image.new("RGB", (S, S), (255, 255, 255)), grad, glow)

# the D, built from a block and a half circle, with the same shape cut from it
def d_shape(draw, x0, y0, y1, xm, fill):
    r = (y1 - y0) / 2
    draw.rectangle([x0, y0, xm, y1], fill=fill)
    draw.pieslice([xm - r, y0, xm + r, y1], -90, 90, fill=fill)

mask = Image.new("L", (S, S), 0)
d = ImageDraw.Draw(mask)
x0, y0, y1 = S * 0.27, S * 0.22, S * 0.78
xm = S * 0.47
t = S * 0.115  # stroke
d_shape(d, x0, y0, y1, xm, 255)
d_shape(d, x0 + t, y0 + t, y1 - t, xm, 0)

# a wave drifting through the bowl
wave = Image.new("L", (S, S), 0)
w = ImageDraw.Draw(wave)
cy, amp, length = S * 0.5, S * 0.035, S * 0.22
pts = []
for i in range(0, 801):
    x = x0 + t * 0.5 + (S * 0.40) * i / 800
    pts.append((x, cy + amp * math.sin(2 * math.pi * (x - x0) / length)))
# stamped as overlapping dots, for a smooth even stroke
rr = S * 0.0225
for i in range(len(pts) - 1):
    (ax, ay), (bx, by) = pts[i], pts[i + 1]
    for k in range(4):
        x, y = ax + (bx - ax) * k / 4, ay + (by - ay) * k / 4
        w.ellipse([x - rr, y - rr, x + rr, y + rr], fill=255)
# keep the wave inside the D's bowl only
bowl = Image.new("L", (S, S), 0)
d_shape(ImageDraw.Draw(bowl), x0 + t, y0 + t, y1 - t, xm, 255)
wave = Image.composite(wave, Image.new("L", (S, S), 0), bowl)

shadow = mask.filter(ImageFilter.GaussianBlur(S * 0.02))
art = Image.composite(Image.new("RGB", (S, S), (30, 10, 70)), grad,
                      shadow.point(lambda v: v * 0.35).transform((S, S), Image.AFFINE, (1, 0, 0, 0, 1, -S * 0.012)))
art = Image.composite(Image.new("RGB", (S, S), (255, 255, 255)), art, mask)
art = Image.composite(Image.new("RGB", (S, S), (255, 255, 255)), art, wave.point(lambda v: v * 0.85))
art.resize((1024, 1024), Image.LANCZOS).save(out, optimize=True)
