"""Structural planning tests only; no finance/runtime suite is executed here."""
import copy
import json
import tempfile
import unittest
from pathlib import Path

from validate_plan import validate


class PlanTests(unittest.TestCase):
    def setUp(self):
        self.plan = json.loads(Path(__file__).with_name("tasks.json").read_text())
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = Path(self.tmp.name)
        (self.root / "evidence.txt").write_text("synthetic test fixture, not real acceptance evidence\n")

    def verified(self, task_id):
        task = self.plan["tasks"][task_id]
        task["state"] = "merged_verified"
        task["evidence"] = {
            "integrated_sha": "1" * 40,
            "artifacts": ["evidence.txt"],
            "results": {c: {"result": "PASS", "executed": 1, "failed": 0, "skipped": 0, "command": "synthetic-unit-test"} for c in task["required_checks"]},
        }
        if task["kind"] == "gate":
            task["evidence"]["independent_review"] = {"result": "PASS", "reviewer": "synthetic reviewer", "integrated_sha": "1" * 40}

    def test_initial_ready(self):
        self.assertEqual(validate(self.plan, self.root), ["HC00"])

    def test_stage_evidence_unlocks_only_next(self):
        self.verified("HC00")
        self.assertEqual(validate(self.plan, self.root), ["HC01"])

    def test_parallel_wave(self):
        for i in range(4):
            self.verified(f"HC{i:02d}")
        self.assertEqual(validate(self.plan, self.root), ["HC04", "HC05", "HC08", "HC09"])

    def test_invalid_graphs(self):
        for mutation in ("cycle", "missing", "self", "duplicate"):
            with self.subTest(mutation=mutation):
                plan = copy.deepcopy(self.plan)
                plan["tasks"]["HC00"]["depends_on"] = {"cycle": ["HC12"], "missing": ["HC99"], "self": ["HC00"], "duplicate": ["HC01", "HC01"]}[mutation]
                with self.assertRaises(ValueError):
                    validate(plan, self.root)

    def test_start_before_prerequisite(self):
        self.plan["tasks"]["HC02"]["state"] = "in_progress"
        with self.assertRaises(ValueError):
            validate(self.plan, self.root)

    def test_complete_without_evidence(self):
        self.plan["tasks"]["HC00"]["state"] = "merged_verified"
        with self.assertRaises(ValueError):
            validate(self.plan, self.root)

    def test_bad_evidence(self):
        for mutation in ("skip", "failure", "no_run", "missing_file", "escape", "absolute", "short_sha", "no_command"):
            with self.subTest(mutation=mutation):
                self.verified("HC00")
                evidence = self.plan["tasks"]["HC00"]["evidence"]
                result = evidence["results"]["inventory_complete"]
                if mutation == "skip": result["skipped"] = 1
                if mutation == "failure": result["failed"] = 1
                if mutation == "no_run": result["executed"] = 0
                if mutation == "missing_file": evidence["artifacts"] = ["missing.txt"]
                if mutation == "escape": evidence["artifacts"] = ["../outside.txt"]
                if mutation == "absolute": evidence["artifacts"] = [str(self.root / "evidence.txt")]
                if mutation == "short_sha": evidence["integrated_sha"] = "123abcd"
                if mutation == "no_command": result["command"] = ""
                with self.assertRaises(ValueError): validate(self.plan, self.root)

    def test_gate_review_required(self):
        for task_id in self.plan["tasks"]:
            self.verified(task_id)
        self.plan["tasks"]["HC12"]["evidence"].pop("independent_review")
        with self.assertRaises(ValueError):
            validate(self.plan, self.root)

    def test_all_final_cases_are_mandatory(self):
        self.plan["tasks"]["HC12"]["required_checks"].pop()
        with self.assertRaises(ValueError):
            validate(self.plan, self.root)

    def test_worker_cap(self):
        self.plan["max_parallel_workers"] = 5
        with self.assertRaises(ValueError):
            validate(self.plan, self.root)

    def test_all_verified_synthetic_ledger(self):
        for task_id in self.plan["tasks"]:
            self.verified(task_id)
        self.assertEqual(validate(self.plan, self.root), [])

    def test_too_many_in_progress(self):
        for i in range(5):
            self.verified(f"HC{i:02d}")
        for task_id in ("HC05", "HC06", "HC07", "HC08", "HC09"):
            self.plan["tasks"][task_id]["state"] = "in_progress"
        with self.assertRaises(ValueError):
            validate(self.plan, self.root)


if __name__ == "__main__":
    unittest.main()
