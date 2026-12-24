"""Puts part-1, part-2 and part-3 on one screen: desktop.py folder name."""
import pathlib
import sys

from PIL import Image, ImageDraw, ImageFilter

folder = pathlib.Path(sys.argv[1])
parts = [Image.open(folder / f"part-{i}.png").convert("RGB") for i in (1, 2, 3)]
screen = Image.new("RGB", (2160, 1260), "#3b4a6b")
for part, at in zip(parts, [(50, 50), (910, 170), (440, 470)]):
    shadow = Image.new("L", screen.size, 0)
    ImageDraw.Draw(shadow).rectangle([at[0] - 4, at[1] + 6, at[0] + part.width + 4, at[1] + part.height + 14], fill=130)
    screen.paste("black", mask=shadow.resize((540, 315)).filter(ImageFilter.GaussianBlur(5)).resize(screen.size))
    screen.paste(part, at)
screen.save(folder / f"{sys.argv[2]}.png")
for i in (1, 2, 3):
    (folder / f"part-{i}.png").unlink()
