"""trips.ipynb: a notebook with a table of numbers and a plot, run already."""
import base64
import io
import json

import matplotlib

matplotlib.use("Agg")
import matplotlib.pyplot as plt

CITIES = ["Lisbon", "Oslo", "Milan", "Brno"]
DAYS = [9, 4, 6, 3]
fig, ax = plt.subplots(figsize=(5.2, 2.6), dpi=110)
ax.bar(CITIES, DAYS, color="#2e86ab")
ax.set_ylabel("days")
png = io.BytesIO()
fig.tight_layout()
fig.savefig(png, metadata={"Software": None})


def code(n, text, outputs):
    return {"cell_type": "code", "id": f"c{n}", "execution_count": n, "metadata": {}, "outputs": outputs,
            "source": text.splitlines(keepends=True)}


cells = [
    {"cell_type": "markdown", "id": "m1", "metadata": {}, "source": ["# Trips of the year\n", "\n", "Days spent in each city, from `trips.csv`."]},
    code(1, 'days = {"Lisbon": 9, "Oslo": 4, "Milan": 6, "Brno": 3}\nprint(sum(days.values()), "days away")',
         [{"output_type": "stream", "name": "stdout", "text": ["22 days away\n"]}]),
    code(2, 'import matplotlib.pyplot as plt\n\nplt.bar(days.keys(), days.values(), color="#2e86ab")\nplt.ylabel("days")\nplt.show()',
         [{"output_type": "display_data", "metadata": {}, "data": {"image/png": base64.b64encode(png.getvalue()).decode(), "text/plain": ["<Figure>"]}}]),
    code(3, "max(days, key=days.get)", [{"output_type": "execute_result", "execution_count": 3, "metadata": {}, "data": {"text/plain": ["'Lisbon'"]}}]),
]
meta = {"kernelspec": {"name": "python3", "display_name": "Python 3", "language": "python"}, "language_info": {"name": "python"}}
json.dump({"cells": cells, "metadata": meta, "nbformat": 4, "nbformat_minor": 5}, open("trips.ipynb", "w"), indent=1)
