from PIL import Image, ImageDraw, ImageFont
import math, random

random.seed(7)
OUT = "/home/msi/builds/braindump/tests"

def font(path, size):
    return ImageFont.truetype(path, size)

SANS = "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf"
SANSB = "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf"
SERIF = "/usr/share/fonts/truetype/dejavu/DejaVuSerif.ttf"
MONO = "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf"

# ---- note image: paper with a messy hand-style task list (printed) ----
W, H = 1100, 760
img = Image.new("RGB", (W, H), (247, 243, 230))
d = ImageDraw.Draw(img)
# faint ruled lines
for y in range(90, H - 30, 62):
    d.line([(30, y), (W - 30, y)], fill=(205, 212, 225), width=2)

def rotated_text(base, xy, text, fnt, fill, angle):
    tmp = Image.new("RGBA", (900, 90), (0, 0, 0, 0))
    td = ImageDraw.Draw(tmp)
    td.text((6, 10), text, font=fnt, fill=fill + (255,))
    tmp = tmp.rotate(angle, resample=Image.BICUBIC, expand=False)
    base.paste(tmp, xy, tmp)

ink = (32, 36, 60)
rotated_text(img, (48, 18), "This week !!", font(SANSB, 44), (150, 30, 30), -1.0)
items = [
    ("- Call the dentist about the painful crown", SANS, 34, 60, 105, 1.2),
    ("Send the overdue venue deposit", SERIF, 33, 96, 168, -0.8),
    ("* Order a birthday gift for Mom", SANS, 34, 64, 232, 0.6),
    ("Renew driver's license at the DMV", MONO, 30, 92, 296, -1.4),
    ("- Water the plants on the balcony", SANS, 34, 58, 360, 0.9),
    ("Fix the leaking tap in the kitchen", SERIF, 33, 96, 424, -0.5),
]
for text, fp, size, x, y, ang in items:
    rotated_text(img, (x, y), text, font(fp, size), ink, ang)
img.save(f"{OUT}/note.png")
print("note.png saved")

# ---- irrelevant image: a landscape with no text at all ----
img2 = Image.new("RGB", (900, 620), (135, 190, 235))
d2 = ImageDraw.Draw(img2)
d2.ellipse([680, 50, 800, 170], fill=(250, 215, 60))            # sun
d2.polygon([(0, 470), (260, 300), (520, 470)], fill=(90, 150, 80))   # hill
d2.polygon([(340, 470), (640, 270), (900, 470)], fill=(70, 130, 70)) # hill 2
d2.rectangle([0, 460, 900, 620], fill=(100, 165, 90))            # ground
d2.rectangle([120, 350, 260, 470], fill=(200, 120, 70))          # house
d2.polygon([(100, 350), (190, 290), (280, 350)], fill=(140, 60, 40)) # roof
img2.save(f"{OUT}/landscape.png")
print("landscape.png saved")
