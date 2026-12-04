"""Intent data loading and split policy, without the training dependencies."""
import hashlib
import json
import pathlib
import unicodedata

ROOT = pathlib.Path(__file__).resolve().parent.parent


def key(text):
    text = unicodedata.normalize("NFKC", text).casefold().replace("’", "'")
    return " ".join(text.strip().rstrip(".!?").split())


def held_out(text):
    # Keep the original split stable for comparisons with existing checkpoints.
    return int(hashlib.sha256(text.strip().lower().encode()).hexdigest(), 16) % 10 == 0


def weighted_training_rows(rows):
    """Apply fitting weights after exclusions/splitting, without changing label priority."""
    result = []
    for row in rows:
        weight = row.get("train_weight", row.get("weight", 1))
        if type(weight) is not int or not 1 <= weight <= 20:
            raise ValueError(f"Invalid training weight for {row['request']!r}: {weight!r}")
        result.extend([row] * weight)
    return result


def load_data(root=ROOT):
    gen = root / "training/intents/generated"
    templates, rows, hashes = {}, [], {}

    def read(path):
        data = path.read_bytes()
        hashes[str(path.relative_to(root))] = hashlib.sha256(data).hexdigest()
        return [json.loads(line) for line in data.decode().splitlines() if line.strip()]

    excluded = {}
    # Acceptance suites and untouched hold-out sets never reach training.
    for path in sorted((root / "tests/acceptance").glob("*.jsonl")) + sorted((root / "tests/holdout").glob("*.jsonl")):
        for row in read(path):
            excluded.setdefault(key(row["request"]), []).append(str(path.relative_to(root)))
    for path in sorted(gen.glob("templates*.jsonl")) + sorted(gen.glob("*/templates*.jsonl")):
        for row in read(path):
            templates[row["family"]] = row
    for path in sorted(gen.glob("examples*.jsonl")) + sorted(gen.glob("*/examples*.jsonl")):
        for row in read(path):
            rows.append(dict(row, slots=row.get("slots", {}), spans=True, source=str(path.relative_to(root))))
    for row in read(root / "training/intents/seed.jsonl"):
        rows.append(dict(row, slots={}, spans=False, weight=6 if row.get("source") == "phrases" else 1))
    rows.sort(key=lambda row: -row.get("weight", 1))
    seen, unique, overlaps = set(), [], []
    for row in rows:
        normalized = key(row["request"])
        if normalized in excluded:
            overlaps.append({"request": row["request"], "source": row.get("source"), "suites": excluded[normalized]})
        elif normalized not in seen and row["family"]:
            seen.add(normalized)
            unique.append(row)
    report = {"inputs": hashes, "input_rows": len(rows), "unique_rows": len(unique),
              "excluded_rows": len(overlaps), "excluded_requests": len({key(row["request"]) for row in overlaps}),
              "overlaps": overlaps, "held_out_rows": sum(held_out(row["request"]) for row in unique)}
    return templates, unique, report


if __name__ == "__main__":
    _, _, report = load_data()
    print(json.dumps(report, indent=2, ensure_ascii=False))
