"""Negative, exhaustion and cleanup regressions for the F7.2 evidence gate."""

import copy
import json
import tempfile
import unittest
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import patch

import check_guarantees as gate


class GuaranteeTests(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory(prefix="genos-guarantee-test-")
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        self.source = b"#[test]\nfn exact_case() {}\n"
        files = {
            "src/lib.rs": self.source,
            "docs/contract.md": b"Bounded fixture contract\n",
            "docs/fixture.rs": b"// exact historical fixture\n",
            "docs/failed.txt": b"observed historical failure\n",
            "docs/failed.json": json.dumps({"source_commit": "a" * 40, "exit_code": 101}).encode(),
            "docs/log.txt": b"test tests::exact_case ... ok\n",
            "docs/result.json": json.dumps({
                "source_commit": "a" * 40, "source_clean": True, "exit_code": 0,
            }).encode(),
        }
        observations = {
            "initrd-prefix": b"test f72_original_counterexample::malformed_second_record_must_not_publish_valid_first_record ... FAILED\nmalformed archive published a valid prefix\n  left: 1\n right: 0\n",
            "backward-clock": b"TICK_CLOCK_RESULT before=3 first=1 final=3 first_irqs=1 irqs=3 monotonic=0 fallback_stopped=1 if_enabled=1 if_disabled=1\n",
            "cycle-232": ("".join(f"LIFECYCLE_CHURN_{kind} cycle={cycle} fixture\n"
                                    for cycle in range(1, 232) for kind in ("BEGIN", "CYCLE")) +
                          "LIFECYCLE_CHURN_BEGIN cycle=232 fixture\nKERNEL PANIC\nat kernel/src/userspace.rs:6503\n").encode(),
        }
        files.update({f"docs/{key}.txt": raw for key, raw in observations.items()})
        for name, raw in files.items():
            path = self.root / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(raw)
        mode = {"status": "evidence", "reason": "Exact fixture assertion", "proofs": ["case"]}
        self.data = {
            "schema_version": 1, "roadmap_item": "F7.2",
            "production": {"run": "host", "files": {"src/lib.rs": gate.digest(self.source)}},
            "counterexamples": [{
                "id": key, "source_commit": "a" * 40,
                "source": "src/lib.rs", "source_sha256": gate.digest(self.source),
                "record": "docs/failed.json", "record_sha256": gate.digest(files["docs/failed.json"]),
                "identity_field": "source_commit", "outcome": {"field": "exit_code", "value": 101},
                "review": "Old failure, not successful qualification",
                "artifacts": [{"path": path, "sha256": gate.digest(files[path]), "role": role}
                              for path, role in (("docs/fixture.rs", "fixture"), (f"docs/{key}.txt", "observation"))],
            } for key in sorted(gate.COUNTEREXAMPLES)],
            "runs": {"host": {
                "source_commit": "a" * 40, "log": "docs/log.txt",
                "sha256": gate.digest(files["docs/log.txt"]),
                "result": "docs/result.json", "result_sha256": gate.digest(files["docs/result.json"]),
            }},
            "proofs": {"case": {"run": "host", "source": "src/lib.rs", "test": "tests::exact_case"}},
            "families": [{
                "id": key, "contract": "docs/contract.md", "guarantee": "Fixture bound",
                "modes": {name: copy.deepcopy(mode) for name in gate.MODES},
            } for key in sorted(gate.FAMILIES)],
            "reviews": {key: {
                "document": "docs/contract.md", "status": "evidence", "reason": "Fixture review",
            } for key in ("unsafe", "failures")},
        }

    def check(self, **kwargs):
        return gate.check(self.root, self.data, replay=lambda *_: self.source, paths=lambda _: ["src/lib.rs"], **kwargs)

    def rejects(self, fragment):
        with self.assertRaisesRegex(ValueError, fragment):
            self.check()

    def update_record(self, **fields):
        path = self.root / "docs/result.json"
        record = json.loads(path.read_bytes())
        record.update(fields)
        path.write_text(json.dumps(record))
        self.data["runs"]["host"]["result_sha256"] = gate.digest(path.read_bytes())

    def test_complete_fixture_and_explicit_partial_status(self):
        self.assertEqual(self.check(complete=True), [])
        self.data["reviews"]["unsafe"]["status"] = "open"
        self.assertEqual(len(self.check()), 1)
        with self.assertRaisesRegex(ValueError, "F7.2 remains open"):
            self.check(complete=True)

    def test_missing_duplicate_and_unknown_family_cannot_reduce_scope(self):
        baseline = copy.deepcopy(self.data)
        self.data["families"].pop()
        self.rejects("family count")
        self.data = copy.deepcopy(baseline)
        self.data["families"][0]["id"] = self.data["families"][1]["id"]
        self.rejects("family")
        self.data = baseline
        self.data["families"][0]["id"] = "invented"
        self.rejects("family")

    def test_each_missing_mode_is_rejected(self):
        baseline = copy.deepcopy(self.data)
        for name in gate.MODES:
            self.data = copy.deepcopy(baseline)
            del self.data["families"][0]["modes"][name]
            self.rejects("mode")

    def test_open_and_na_need_reasons_and_cannot_carry_success_proofs(self):
        modes = self.data["families"][0]["modes"]
        modes["cancellation"] = {"status": "not-applicable", "reason": "Synchronous fixture"}
        self.assertEqual(self.check(), [])
        modes["negative"] = {"status": "not-applicable", "reason": "Cannot waive negative evidence"}
        self.rejects("invalid N/A")
        modes["negative"] = {"status": "evidence", "reason": "Negative test", "proofs": ["case"]}
        modes["success"] = {"status": "not-applicable", "reason": "Cannot waive success"}
        self.rejects("invalid N/A")
        modes["success"] = {"status": "open", "reason": "Missing output", "proofs": ["case"]}
        self.rejects("open cell promotes")
        modes["success"] = {"status": "open", "reason": " "}
        self.rejects("missing assertion")

    def test_missing_and_changed_log_or_result_are_rejected(self):
        path = self.root / "docs/log.txt"
        path.write_text("test tests::exact_case ... FAILED\n")
        self.rejects("changed log")
        path.unlink()
        self.rejects("missing retained")

    def test_failed_dirty_or_wrong_revision_record_cannot_be_relabelled(self):
        self.update_record(exit_code=1)
        self.rejects("failed run")
        self.update_record(exit_code=0, source_clean=False)
        self.rejects("dirty run")
        self.update_record(source_clean=True, source_commit="b" * 40)
        self.rejects("source mismatch")

    def test_malformed_result_is_refused_without_crashing(self):
        (self.root / "docs/result.json").write_text("[]")
        self.data["runs"]["host"]["result_sha256"] = gate.digest(b"[]")
        self.rejects("malformed result")

    def test_missing_duplicate_embedded_or_failed_success_line_is_rejected(self):
        for text in ("", "prefix test tests::exact_case ... ok\n",
                     "test tests::exact_case ... FAILED\n",
                     "test tests::exact_case ... ok\n" * 2):
            (self.root / "docs/log.txt").write_text(text)
            self.data["runs"]["host"]["sha256"] = gate.digest(text.encode())
            self.rejects("missing/duplicate successful test")

    def test_source_must_match_executed_revision_and_contain_test(self):
        (self.root / "src/lib.rs").write_bytes(self.source + b"// drift\n")
        self.rejects("production source changed")
        self.source = b"// no test function\n"
        (self.root / "src/lib.rs").write_bytes(self.source)
        self.data["production"]["files"]["src/lib.rs"] = gate.digest(self.source)
        self.rejects("test source absent")

    def test_unretained_absolute_parent_and_symlink_paths_are_rejected(self):
        baseline = copy.deepcopy(self.data)
        (self.root / "docs/link").symlink_to(self.root / "docs/log.txt")
        for path in ("build/log.txt", "target/log.txt", "../log.txt", "/tmp/log.txt", "docs//log.txt", "docs/link"):
            self.data = copy.deepcopy(baseline)
            self.data["runs"]["host"]["log"] = path
            self.rejects("path")

    def test_reference_empty_duplicate_unknown_and_exhaustion_refuse(self):
        mode = self.data["families"][0]["modes"]["success"]
        for refs, message in (([], "reference budget"), (["case"] * 9, "reference budget"),
                              (["case", "case"], "duplicate proof"), (["missing"], "unknown proof")):
            mode["proofs"] = refs
            self.rejects(message)

    def test_file_budget_rejects_before_reading(self):
        with (self.root / "docs/log.txt").open("wb") as stream:
            stream.truncate(gate.MAX_FILE + 1)
        self.rejects("file budget")

    def test_review_omission_and_unknown_status_cannot_promote(self):
        del self.data["reviews"]["unsafe"]
        self.rejects("missing review")

    def test_production_paths_include_embedded_non_rust_inputs(self):
        names = ["kernel/src/lib.rs", "kernel/embedded.inc", "bootloader/input.bin",
                 "tools/xtask/tests/fixtures/validation.log", "tools/xtask/tests/fixtures/partial.txt",
                 "tools/parser-stress/corpus/socket-zero-slot.bin", "tools/reference-vm.conf",
                 "docs/SDK.md", "LICENSE", "Cargo.lock", "docs/F72_REVIEW.md"]
        with patch.object(gate.subprocess, "run", return_value=SimpleNamespace(
                stdout=("\0".join(names) + "\0").encode())):
            self.assertEqual(gate.production_paths(self.root), sorted(names[:-1]))

    def test_counterexample_build_error_is_not_a_reproduction(self):
        for case in self.data["counterexamples"]:
            observation = case["artifacts"][1]
            path = self.root / observation["path"]
            original = path.read_bytes()
            raw = b"compile failed before the fixture ran\n"
            path.write_bytes(raw)
            observation["sha256"] = gate.digest(raw)
            self.rejects("counterexample observation")
            path.write_bytes(original)
            observation["sha256"] = gate.digest(original)

    def test_counterexample_ordered_cycles_and_manifest_inventory_are_required(self):
        case = next(case for case in self.data["counterexamples"] if case["id"] == "cycle-232")
        observation = case["artifacts"][1]
        path = self.root / observation["path"]
        original = path.read_bytes()
        raw = original.replace(b"LIFECYCLE_CHURN_CYCLE cycle=231 fixture\n", b"")
        path.write_bytes(raw)
        observation["sha256"] = gate.digest(raw)
        self.rejects("ordered cycle-232")
        path.write_bytes(original)
        observation["sha256"] = gate.digest(original)
        record = json.loads((self.root / case["record"]).read_bytes())
        record["files_sha256"] = {Path(entry["path"]).name: entry["sha256"] for entry in case["artifacts"]}
        record["files_sha256"]["missing-qmp.json"] = "0" * 64
        raw = json.dumps(record).encode()
        (self.root / case["record"]).write_bytes(raw)
        for entry in self.data["counterexamples"]:
            entry["record_sha256"] = gate.digest(raw)
        self.rejects("file manifest differs")

    def test_production_dependency_drift_and_omission_refuse(self):
        dependency = self.root / "src/embedded.bin"
        dependency.write_bytes(self.source)
        self.data["production"]["files"]["src/embedded.bin"] = gate.digest(self.source)
        paths = lambda _: ["src/lib.rs", "src/embedded.bin"]
        replay = lambda *_: self.source
        self.assertEqual(gate.check(self.root, self.data, replay=replay, paths=paths), [])
        dependency.write_bytes(self.source + b"// behavior changed without editing tests\n")
        with self.assertRaisesRegex(ValueError, "production source changed"):
            gate.check(self.root, self.data, replay=replay, paths=paths)
        del self.data["production"]["files"]["src/embedded.bin"]
        with self.assertRaisesRegex(ValueError, "missing/unknown production source"):
            gate.check(self.root, self.data, replay=replay, paths=paths)

    def test_counterexample_omission_duplicate_and_unknown_id_refuse(self):
        baseline = copy.deepcopy(self.data)
        self.data["counterexamples"].pop()
        self.rejects("counterexample count")
        self.data = copy.deepcopy(baseline)
        self.data["counterexamples"][0]["id"] = self.data["counterexamples"][1]["id"]
        self.rejects("counterexample")
        self.data = baseline
        self.data["counterexamples"][0]["id"] = "invented"
        self.rejects("counterexample")

    def test_counterexample_pass_or_changed_outcome_cannot_promote(self):
        case = self.data["counterexamples"][0]
        for outcome in ({"field": "exit_code", "value": 0},
                        {"field": "exit_code", "value": True},
                        {"field": "status", "value": "passed"},
                        {"field": "status", "value": []}):
            case["outcome"] = outcome
            self.rejects("cannot be a passing run")
        case["outcome"] = {"field": "exit_code", "value": 1}
        self.rejects("outcome mismatch")

    def test_counterexample_record_source_and_observation_drift_refuse(self):
        baseline = copy.deepcopy(self.data)
        case = self.data["counterexamples"][0]
        case["source_sha256"] = "0" * 64
        self.rejects("source mismatch")
        self.data = baseline
        (self.root / "docs/failed.json").write_text("{}")
        self.rejects("changed counterexample record")
        raw = json.dumps({"source_commit": "b" * 40, "exit_code": 101}).encode()
        (self.root / "docs/failed.json").write_bytes(raw)
        for case in self.data["counterexamples"]:
            case["record_sha256"] = gate.digest(raw)
        self.rejects("revision mismatch")

    def test_counterexample_fixture_observation_and_artifact_exhaustion_refuse(self):
        case = self.data["counterexamples"][0]
        baseline = copy.deepcopy(case["artifacts"])
        case["artifacts"] = baseline * (gate.MAX_COUNTEREXAMPLE_FILES // 2 + 1)
        self.rejects("artifact budget")
        case["artifacts"] = baseline * 2
        self.rejects("duplicate counterexample artifact")
        case["artifacts"] = baseline
        case["artifacts"][0]["role"] = "context"
        self.rejects("missing counterexample fixture/observation")
        case["artifacts"][0]["role"] = "fixture"
        (self.root / case["artifacts"][1]["path"]).write_text("changed observation")
        self.rejects("changed counterexample artifact")

    def test_counterexample_refusal_is_read_only_and_retryable(self):
        before = {p.relative_to(self.root): p.read_bytes() for p in self.root.rglob("*") if p.is_file()}
        case = self.data["counterexamples"][0]
        case["review"] = " "
        self.rejects("missing counterexample review")
        after = {p.relative_to(self.root): p.read_bytes() for p in self.root.rglob("*") if p.is_file()}
        self.assertEqual(before, after)
        case["review"] = "Reviewed exact historical failure"
        self.assertEqual(self.check(complete=True), [])

    def test_duplicate_json_keys_fail_closed(self):
        with self.assertRaisesRegex(ValueError, "duplicate JSON key"):
            json.loads('{"success":1,"success":2}', object_pairs_hook=gate.object_pairs)

    def test_refusal_leaves_all_files_intact_and_allows_retry(self):
        before = {p.relative_to(self.root): p.read_bytes() for p in self.root.rglob("*") if p.is_file()}
        self.data["reviews"]["unsafe"]["status"] = "open"
        with self.assertRaises(ValueError):
            self.check(complete=True)
        after = {p.relative_to(self.root): p.read_bytes() for p in self.root.rglob("*") if p.is_file()}
        self.assertEqual(before, after)
        self.data["reviews"]["unsafe"]["status"] = "evidence"
        self.assertEqual(self.check(complete=True), [])


if __name__ == "__main__":
    unittest.main()
