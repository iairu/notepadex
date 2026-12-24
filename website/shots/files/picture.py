"""badge.png: a picture that lets the background through."""
from PIL import Image, ImageDraw

S = 4
im = Image.new("RGBA", (640 * S, 480 * S))
d = ImageDraw.Draw(im)
box = lambda *p: [v * S for v in p]
d.rounded_rectangle(box(60, 60, 580, 420), 48 * S, fill="#1b1b1b")
d.rounded_rectangle(box(76, 76, 564, 404), 36 * S, fill="#f5c542")
d.polygon(box(140, 340, 240, 160, 340, 340), fill="#1b1b1b")
d.ellipse(box(300, 130, 420, 250), fill="#e4572e")
d.rectangle(box(380, 230, 500, 340), fill="#2e86ab")
im.resize((640, 480), Image.LANCZOS).save("badge.png")
