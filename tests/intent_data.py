"""Data isolation and acceptance scoring regressions; no model dependencies."""
import importlib.util
import json
import pathlib
import sys
import tempfile
import unittest

ROOT = pathlib.Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "tools"))
from intentdata import key, load_data, weighted_training_rows

spec = importlib.util.spec_from_file_location("evaluation", ROOT / "tools/evaluate-intent.py")
evaluation = importlib.util.module_from_spec(spec)
spec.loader.exec_module(evaluation)


class Isolation(unittest.TestCase):
    def test_all_sources_exclude_acceptance_before_deduplication(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = pathlib.Path(tmp)
            def write(path, rows):
                file = root / path
                file.parent.mkdir(parents=True, exist_ok=True)
                file.write_text("".join(json.dumps(row) + "\n" for row in rows))
            write("tests/acceptance/new.jsonl", [{"request": "I'm testing this"}])
            write("training/intents/generated/templates.jsonl", [{"family": "A", "slots": [], "template": "a"}])
            write("training/intents/generated/examples.jsonl", [{"request": "I’m  TESTING this!", "family": "A", "train_weight": 8}, {"request": "keep this", "family": "A", "train_weight": 8}])
            write("training/intents/generated/missing/examples.jsonl", [{"request": "I'm testing this?", "family": "B"}])
            write("training/intents/seed.jsonl", [{"request": "I'm testing this", "family": "B", "source": "phrases"}, {"request": "keep this", "family": "B", "source": "phrases"}])
            _, rows, report = load_data(root)
            self.assertEqual([(r["request"], r["family"], r["weight"]) for r in rows], [("keep this", "B", 6)])
            self.assertEqual(report["excluded_rows"], 3)
            self.assertEqual(report["excluded_requests"], 1)
            self.assertEqual(len(report["inputs"]), 5)
            # Fitting weights must not override the permanent phrase's label,
            # or multiply an excluded acceptance request back into the data.
            fitted = weighted_training_rows(rows)
            self.assertEqual(len(fitted), 6)
            self.assertTrue(all(row["family"] == "B" for row in fitted))

    def test_explicit_fitting_weight_and_invalid_data(self):
        row = {"request": "contrastive example", "train_weight": 8}
        self.assertEqual(len(weighted_training_rows([row])), 8)
        for weight in [0, -1, 21, 1.5, True, "8"]:
            with self.assertRaises(ValueError):
                weighted_training_rows([dict(row, train_weight=weight)])

    def test_repository_has_no_acceptance_leakage_after_loading(self):
        _, rows, _ = load_data(ROOT)
        held = {key(json.loads(line)["request"]) for path in (ROOT / "tests/acceptance").glob("*.jsonl") for line in path.read_text().splitlines() if line.strip()}
        self.assertFalse(held & {key(row["request"]) for row in rows})


class Scoring(unittest.TestCase):
    def test_action_or_answer_accepts_both_and_rejects_unrelated_actions(self):
        for kind in ["action or guide:wallpaper", "action or reply:module", "action or reply"]:
            row = {"request": "example", "expected_kind": kind, "expected_act": "Settings(Wallpaper(None))"}
            self.assertTrue(evaluation.correct(row, "Settings(Wallpaper(None))"))
            self.assertTrue(evaluation.correct(row, "REPLY"))
            self.assertFalse(evaluation.correct(row, "Git(Push)"))
            self.assertFalse(evaluation.correct(row, "none"))

    def test_missing_answer_is_not_a_correct_guide(self):
        row = {"request": "help me learn this", "expected_kind": "guide"}
        self.assertFalse(evaluation.correct(row, "none"))
        self.assertTrue(evaluation.correct(row, "Everyday(Apple(12, []))"))

    def test_actions_compare_arguments_and_alternatives(self):
        row = {"request": "show five emails", "expected_kind": "action", "expected_act": "Work(LatestEmail(5))|Work(LatestEmail(4))"}
        self.assertFalse(evaluation.correct(row, "Work(LatestEmail(10))"))
        self.assertTrue(evaluation.correct(row, "Work(LatestEmail(5))"))

    def test_followups_and_ambiguous(self):
        self.assertTrue(evaluation.correct({"request": "what now", "expected_kind": "reply"}, "none"))
        self.assertIsNone(evaluation.correct({"request": "fix", "expected_kind": "ambiguous"}, "none"))


if __name__ == "__main__":
    unittest.main()
