#!/usr/bin/env python3
"""Builds src/actions/vocab.txt: every word OSBox's actions recognise or say,
with how often it appears. The spelling corrector (src/actions/spell.rs) only
corrects a misspelt word to one of these. Run after adding actions."""
import collections, pathlib, re
root = pathlib.Path(__file__).resolve().parent.parent
counts = collections.Counter()
for f in sorted((root / "src" / "actions").glob("*.rs")):
    text = f.read_text()
    # Tests and the list of known typos are full of misspellings on purpose.
    text = text.split("#[cfg(test)]")[0]
    text = re.sub(r"const TYPOS: &\[\(&str, &str\)\] = &\[.*?\];", "", text, flags=re.S)
    # Comments quote misspellings as examples too.
    text = re.sub(r"(?m)^\s*//.*$", "", text)
    text = re.sub(r"\s//\s.*$", "", text, flags=re.M)
    # Words inside string literals only (not code identifiers).
    for lit in re.findall(r'"((?:[^"\\\n]|\\.)*)"', text):
        for w in re.findall(r"[a-z][a-z']{2,}", lit.lower()):
            counts[w.strip("'")] += 1
for f in [root / "src" / "actions" / "errors.tsv"]:
    if f.exists():
        for w in re.findall(r"[a-z][a-z']{2,}", f.read_text().lower()):
            counts[w.strip("'")] += 1
words = sorted((w, n) for w, n in counts.items() if len(w) >= 3)
out = root / "src" / "actions" / "vocab.txt"
out.write_text("".join(f"{w}\t{n}\n" for w, n in words))
print(f"{len(words)} words -> {out}")
