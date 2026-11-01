"""Tile synthetic-browser runs; later views replace earlier matches without altering originals."""
import json
import math
import pathlib
import sys
from PIL import Image, ImageDraw

runs = [pathlib.Path(value) for value in sys.argv[1:]]
run = runs[-1]
# Later targeted runs replace matching views while stable full-flow views remain.
by_view = {}
for source_run in runs:
    report = json.loads((source_run / 'report.json').read_text())
    for value in report['screenshots']:
        file = pathlib.Path(value)
        by_view[file.stem] = file
files = [by_view[name] for name in sorted(by_view)]
if not files:
    raise SystemExit('No browser screenshots were captured; no visual verification is claimed.')
cols = 3
cell_w, cell_h = 500, 330
sheet = Image.new('RGB', (cols * cell_w, math.ceil(len(files) / cols) * cell_h), '#e6e7ee')
draw = ImageDraw.Draw(sheet)
for i, file in enumerate(files):
    x, y = (i % cols) * cell_w, (i // cols) * cell_h
    frame = Image.open(file).convert('RGB')
    frame.thumbnail((480, 292), Image.Resampling.LANCZOS)
    sheet.paste(frame, (x + (cell_w - frame.width) // 2, y + 28))
    draw.text((x + 12, y + 9), 'SYNTHETIC API / ' + file.stem, fill='#24233b')
if max(sheet.size) > 1600:
    sheet.thumbnail((1600, 1600), Image.Resampling.LANCZOS)
output = run / 'contact-sheet.jpg'
sheet.save(output, quality=86)
print(output)
