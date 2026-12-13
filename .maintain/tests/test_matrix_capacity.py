"""Keep Matrix capacity campaigns complete and include reputation settlement costs."""
import contextlib
import csv
import hashlib
import importlib.util
import io
import json
import re
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[2]


def load_module(name, filename):
    spec = importlib.util.spec_from_file_location(name, ROOT / ".maintain" / filename)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


RUNNER = load_module("matrix_runner", "benchmark-matrix-capacity.py")
SLOTS = load_module("matrix_slots", "benchmark-matrix-slots.py")
REPORT = load_module("matrix_report", "analyze-matrix-capacity.py")
METHODS = set(re.findall(
    r"\bfn (capacity_matrix_\w+)\(",
    (ROOT / "pallets/network/src/benchmarking.rs").read_text(),
))
CAP = "capacity_matrix_reputation_cap"


class MatrixCapacityTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.directory = Path(tmp.name)
        self.samples = self.directory / "n-64"
        self.samples.mkdir()
        self.batches = []
        for method in sorted(METHODS):
            samples = [dict(components=[["n", endpoint]], extrinsic_time=2_000_000,
                            reads=10, writes=4, proof_size=100) for endpoint in (128, 129)]
            self.batches.append(dict(benchmark=method, time_results=samples, db_results=samples))
        self.models = {method: dict(base=[0, 200], slopes={}) for method in METHODS}

    def analyze(self, model_for_path=None):
        (self.samples / "results.json").write_text(json.dumps(self.batches))
        with patch.object(REPORT.models, "models", return_value=self.models, side_effect=model_for_path):
            with contextlib.redirect_stdout(io.StringIO()):
                REPORT.analyze(self.directory)
        return json.loads((self.directory / "capacity.json").read_text())

    def run_sizes(self, *options):
        argv = ["benchmark-matrix-capacity.py", str(self.directory), "--node", "node", *options]
        with patch("sys.argv", argv), patch.object(RUNNER, "command") as run:
            with contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()):
                RUNNER.main()
        return [int(call.args[1].name[2:]) for call in run.call_args_list]

    def prepare_runtime(self, ceiling):
        (self.directory / "manifest.json").write_text(json.dumps({"research_matrix_bound": ceiling}))
        (self.directory / "runtime.wasm").write_bytes(b"fixture")
        (self.directory / "runtime.sha256").write_text(hashlib.sha256(b"fixture").hexdigest())

    def test_runner_includes_every_current_matrix_capacity_case(self):
        self.assertIn(CAP, METHODS)
        self.assertEqual(set(RUNNER.METHODS.split(",")), METHODS)

    def test_source_snapshot_excludes_archived_runs(self):
        archive = "pallets/network/benchmark-results/old/n-64/results.json"
        (self.directory / archive).parent.mkdir(parents=True)
        (self.directory / archive).write_text("[]")
        (self.directory / "Cargo.toml").write_bytes(b"project")
        source = self.directory / "source"
        files = f"Cargo.toml\0{archive}\0".encode()
        with patch.object(RUNNER, "ROOT", self.directory), patch.object(
                RUNNER.subprocess, "check_output", return_value=files):
            hashes = RUNNER.copy_sources(source)
        self.assertEqual(hashes, {"Cargo.toml": hashlib.sha256(b"project").hexdigest()})
        self.assertEqual((source / "Cargo.toml").read_bytes(), b"project")
        self.assertFalse((source / archive).exists())

    def test_analyzer_skips_source_tree_but_rejects_empty_runs(self):
        archived = self.directory / "source/pallets/network/benchmark-results/old/n-512"
        archived.mkdir(parents=True)
        (archived / "results.json").write_text("[]")
        self.assertEqual([r["nodes"] for r in self.analyze()["results"]], [64])
        self.batches = []
        with self.assertRaisesRegex(ValueError, "Empty benchmark results"):
            self.analyze()

    def test_slot_runner_includes_every_complete_hook(self):
        source = (ROOT / "pallets/network/src/benchmarking.rs").read_text()
        hooks = set(re.findall(r"\bfn (matrix_slot_\w+)\(", source))
        self.assertEqual(set(SLOTS.CASES), hooks)

    def test_default_sizes_cover_minimum_bootstrap_boundary_and_ceiling(self):
        self.assertEqual(RUNNER.default_sizes(128), [3, 8, 16, 32, 64, 65, 96, 128])
        for ceiling in (4, 63, 65, 90, 256, 512):
            sizes = RUNNER.default_sizes(ceiling)
            self.assertEqual(sizes, sorted(set(sizes)))
            self.assertEqual((sizes[0], sizes[-1]), (3, ceiling))

    def test_runner_defaults_to_runtime_and_reuses_prepared_ceiling(self):
        self.assertEqual(RUNNER.runtime_ceiling(ROOT), 128)
        self.assertEqual(self.run_sizes(), RUNNER.default_sizes(128))
        for ceiling in (64, 512):
            self.prepare_runtime(ceiling)
            self.assertEqual(self.run_sizes(), RUNNER.default_sizes(ceiling))

    def test_invalid_run_arguments_and_changed_wasm_are_rejected(self):
        self.prepare_runtime(64)
        for args in (("--ceiling", "128"), ("--sizes", "65"), ("--sizes", "2"),
                     ("--sizes", "3,3"), ("--repeat", "0")):
            with self.subTest(args=args), self.assertRaises(SystemExit):
                self.run_sizes(*args)
        (self.directory / "runtime.wasm").write_bytes(b"different")
        with self.assertRaises(SystemExit):
            self.run_sizes()

    def test_both_endpoints_are_required_for_time_and_storage(self):
        batch = self.batches[0]
        for group in ("time_results", "db_results"):
            with self.subTest(group=group):
                original = batch[group]
                batch[group] = [original[0], original[0]]
                with self.assertRaisesRegex(ValueError, "Missing exact endpoint"):
                    self.analyze()
                batch[group] = original

    def test_unexpected_roster_size_is_rejected(self):
        batch = self.batches[0]
        batch["time_results"].append(dict(components=[["n", 130]]))
        with self.assertRaisesRegex(ValueError, "Unexpected roster size"):
            self.analyze()

    def test_unbalanced_endpoint_samples_are_rejected(self):
        batch = self.batches[0]
        for group in ("time_results", "db_results"):
            with self.subTest(group=group):
                samples = batch[group]
                batch[group] = samples + [samples[0]]
                with self.assertRaisesRegex(ValueError, "Uneven endpoint samples"):
                    self.analyze()
                batch[group] = samples

    def test_removal_paths_count_toward_slot_limits_and_isolated_probes_do_not(self):
        for batch in self.batches:
            name = batch["benchmark"]
            if name in ("capacity_matrix_open", "capacity_matrix_settle"):
                for sample in batch["time_results"]:
                    sample["extrinsic_time"] = 2_000_000_000
            if name == "capacity_matrix_mixed_immunity":
                for sample in batch["time_results"]:
                    sample["extrinsic_time"] = 1_100_000_000
        self.models["capacity_matrix_removals"]["base"][1] = 2_000_000
        result = self.analyze()["results"][0]
        self.assertEqual(result["limiting_time_case"], "capacity_matrix_mixed_immunity")
        self.assertEqual(result["limiting_proof_case"], "capacity_matrix_removals")
        self.assertEqual(result["mandatory_proof_bytes"], 2_000_000 + 32768)
        self.assertFalse(result["fits_hook_limits"])

    def test_missing_settlement_case_is_rejected_before_overwriting_reports(self):
        artifacts = [self.directory / name for name in
                     ("capacity.json", "measurements.csv", "block-weights.csv")]
        for artifact in artifacts:
            artifact.write_text("previous analysis\n")
        complete = self.batches
        for case in (CAP, "capacity_matrix_removals", "capacity_matrix_mixed_immunity",
                     "capacity_matrix_nonlinear_voting", "capacity_matrix_abstain",
                     "capacity_matrix_single_scorer", "capacity_matrix_cancelled"):
            with self.subTest(case=case):
                self.batches = [batch for batch in complete if batch["benchmark"] != case]
                with self.assertRaisesRegex(ValueError, case):
                    self.analyze()
                for artifact in artifacts:
                    self.assertEqual(artifact.read_text(), "previous analysis\n")

    def test_signed_report_requires_both_loaded_profiles(self):
        (self.directory / "signed-overhead.log").write_text(
            "matrix_signed_overhead,commit,1000000,10,110\n"
            "matrix_signed_overhead,reveal,1000000,10,110\n")
        self.assertIn("signed_calls", self.analyze()["results"][0])
        previous = (self.directory / "measurements.csv").read_text()
        complete = self.batches
        for method in ("capacity_matrix_commit_loaded", "capacity_matrix_reveal_loaded"):
            self.batches = [batch for batch in complete if batch["benchmark"] != method]
            with self.subTest(method=method), self.assertRaisesRegex(ValueError, method):
                self.analyze()
            self.assertEqual((self.directory / "measurements.csv").read_text(), previous)

    def test_partial_overhead_log_does_not_silently_drop_signed_results(self):
        (self.directory / "signed-overhead.log").write_text("matrix_signed_overhead,commit,1000000,10,110\n")
        with self.assertRaisesRegex(ValueError, "commit and reveal overhead"):
            self.analyze()

    def test_confirmation_runs_keep_independent_maxima_and_original_measurements(self):
        confirmation = self.directory / "confirmation/n-64"
        confirmation.mkdir(parents=True)
        batch = next(b for b in self.batches if b["benchmark"] == CAP)
        (confirmation / "results.json").write_text(json.dumps([batch]))
        for sample in batch["time_results"]:
            sample["extrinsic_time"] = 800_000_000
        self.models[CAP]["base"][1] = 1_000_000
        original = {**self.models, CAP: dict(base=[0, 100], slopes={})}
        report = self.analyze(lambda path: self.models if path.parent == confirmation else original)
        result = report["results"][0]
        self.assertAlmostEqual(result["mandatory_ms"], 801.65)
        self.assertEqual(result["mandatory_proof_bytes"], 1_000_000 + 32768)
        with (self.directory / "measurements.csv").open() as f:
            rows = [row for row in csv.DictReader(f) if row["benchmark"] == CAP]
        self.assertCountEqual([(float(row["max_ms"]), int(row["estimated_proof_bytes"]))
                               for row in rows], [(2, 1_000_000), (800, 100)])

    def test_reputation_case_can_determine_both_mandatory_weight_limits(self):
        for batch in self.batches:
            if batch["benchmark"] == CAP:
                for sample in batch["time_results"]:
                    sample["extrinsic_time"] = 800_000_000
        self.models[CAP]["base"][1] = 1_000_000
        result = self.analyze()["results"][0]
        self.assertEqual(result["limiting_time_case"], CAP)
        # 800 ms execution + 10 reads * .025 ms + 4 writes * .1 ms + 1 ms selectors.
        self.assertAlmostEqual(result["mandatory_ms"], 801.65)
        self.assertEqual(result["mandatory_proof_bytes"], 1_000_000 + 32768)
        self.assertTrue(result["fits_hook_limits"])
        self.assertFalse(result["fits_with_20_percent_headroom"])


if __name__ == "__main__":
    unittest.main()
