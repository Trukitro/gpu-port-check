"""Generates assets/icon.ico (Windows exe icon) and assets/icon_64.rgba (window icon).
Run: python tools/make_icon.py"""
import sys
from pathlib import Path
from PIL import Image, ImageDraw

out = Path(sys.argv[1] if len(sys.argv) > 1 else "assets")
S = 1024  # draw large, downsample for smooth edges
img = Image.new("RGBA", (S, S), (0, 0, 0, 0))
d = ImageDraw.Draw(img)
d.rounded_rectangle([40, 40, S - 40, S - 40], radius=220, fill=(21, 24, 31, 255), outline=(46, 52, 66, 255), width=16)
green = (118, 214, 120, 255)
bw, gap, base = 150, 70, S - 260
for i, h in enumerate([230, 380, 530]):
    x = 235 + i * (bw + gap)
    d.rounded_rectangle([x, base - h, x + bw, base], radius=40, fill=green)
d.rounded_rectangle([235, base + 60, 235 + 3 * bw + 2 * gap, base + 110], radius=25, fill=(118, 214, 120, 110))

img.resize((256, 256), Image.LANCZOS).save(out / "icon.ico", sizes=[(16, 16), (24, 24), (32, 32), (48, 48), (64, 64), (128, 128), (256, 256)])
(out / "icon_64.rgba").write_bytes(img.resize((64, 64), Image.LANCZOS).tobytes())
img.resize((256, 256), Image.LANCZOS).save(out / "icon.png")
print("ok")
