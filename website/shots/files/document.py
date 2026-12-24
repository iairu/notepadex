"""handbook.pdf: a few pages about paper."""
from reportlab.lib.pagesizes import A4
from reportlab.lib.styles import getSampleStyleSheet
from reportlab.platypus import PageBreak, Paragraph, SimpleDocTemplate, Spacer, Table

s = getSampleStyleSheet()
s["BodyText"].fontSize, s["BodyText"].leading = 12, 18
TEXT = [
    ("Sizes", "The sizes of paper from A0 to A10 share one shape: the long side is the short side times the square root of two. Cut a sheet in half and both halves have that shape again. A sheet of A0 paper has an area of one square metre, and every size after it has half the area of the one before.",
     "A letter fits an envelope without a ruler. Folded once, A4 paper fits C5; folded twice, it fits DL. Books and notebooks use A5 and A6, and a poster is A1 or A2."),
    ("Weight", "The weight of paper is given in grams for each square metre. Office paper weighs 80 grams, so that a sheet of A4 weighs five grams. Thin paper for a dictionary weighs 40, and the paper of a business card 300 or more.",
     "Heavy paper folds badly against its grain. Hold a strip by its end: it bends more when the grain runs across it."),
    ("Printing", "Paper keeps some water, and it curls when it dries on one side only. Leave a new pack in the room for a day before you print on it. Print the first side with the curl facing up, and let the sheets rest before the second one.",
     "A margin of 10 mm suits most printers. Bound pages need 10 mm more on the side of the spine."),
]
story = [Paragraph("A Small Handbook of Paper", s["Title"]), Spacer(1, 14)]
for i, (title, *body) in enumerate(TEXT):
    if i == 2:
        story.append(PageBreak())
    story.append(Paragraph(title, s["Heading1"]))
    for p in body:
        story += [Paragraph(p, s["BodyText"]), Spacer(1, 10)]
    if i == 0:
        rows = [["Size", "Width", "Height"], ["A3", "297 mm", "420 mm"], ["A4", "210 mm", "297 mm"], ["A5", "148 mm", "210 mm"]]
        story += [Table(rows, colWidths=[80, 90, 90], style=[("GRID", (0, 0), (-1, -1), 0.5, "#888888"), ("BACKGROUND", (0, 0), (-1, 0), "#f5c542")]), Spacer(1, 14)]
SimpleDocTemplate("handbook.pdf", pagesize=A4, title="A Small Handbook of Paper", invariant=1).build(story)
