"""Build reproducible sparse class-centroid weights using only Python's stdlib."""
import collections
import math
import pathlib
import re

root = pathlib.Path(__file__).resolve().parents[1]
stopwords = set((root / "model/stopwords.txt").read_text().split())
counts = collections.defaultdict(collections.Counter)
for row in (root / "model/training.tsv").read_text().splitlines():
    label, phrase = row.split("\t")
    counts[label].update(set(re.findall(r"[a-z0-9]+", phrase.lower())) - stopwords)
rows = []
for label, terms in sorted(counts.items()):
    for term, count in sorted(terms.items()):
        documents = sum(term in vocab for vocab in counts.values())
        weight = math.sqrt(count) * (1 + math.log((1 + len(counts)) / (1 + documents)))
        rows.append(f"{label}\t{term}\t{weight:.4f}")
(root / "model/weights.tsv").write_text("\n".join(rows) + "\n")
