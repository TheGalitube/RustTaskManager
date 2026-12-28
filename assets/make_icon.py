"""Draws assets/icon.ico. Needs Pillow; only run when the icon should change."""
from PIL import Image, ImageDraw

S = 1024
bg = Image.new("RGBA", (S, S))
for y in range(S):
    t = y / S
    ImageDraw.Draw(bg).line([(0, y), (S, y)], fill=(int(24 + 6 * t), int(132 - 60 * t), int(222 - 60 * t), 255))
mask = Image.new("L", (S, S))
ImageDraw.Draw(mask).rounded_rectangle([40, 40, S - 40, S - 40], 190, fill=255)
img = Image.composite(bg, Image.new("RGBA", (S, S)), mask)
d = ImageDraw.Draw(img, "RGBA")
pts = [(150, 600), (330, 600), (430, 300), (560, 780), (660, 480), (720, 600), (874, 600)]
area = Image.new("RGBA", (S, S))
ImageDraw.Draw(area).polygon(pts + [(874, 860), (150, 860)], fill=(255, 255, 255, 60))
img = Image.alpha_composite(img, area)
d = ImageDraw.Draw(img)
d.line(pts, fill="white", width=64, joint="curve")
for p in (pts[0], pts[-1]):
    d.ellipse([p[0] - 32, p[1] - 32, p[0] + 32, p[1] + 32], fill="white")
img.save("assets/icon.ico", sizes=[(n, n) for n in (16, 20, 24, 32, 40, 48, 64, 128, 256)])
img.resize((256, 256), Image.LANCZOS).save("assets/icon.png")
