"""Keep Matrix capacity campaigns complete and include reputation settlement costs."""
import contextlib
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

    def analyze(self):
        (self.samples / "results.json").write_text(json.dumps(self.batches))
        with patch.object(REPORT.models, "models", return_value=self.models):
            with contextlib.redirect_stdout(io.StringIO()):
                REPORT.analyze(self.directory)
        return json.loads((self.directory / "capacity.json").read_text())

    def test_runner_includes_every_current_matrix_capacity_case(self):
        self.assertIn(CAP, METHODS)
        self.assertEqual(set(RUNNER.METHODS.split(",")), METHODS)

    def test_missing_reputation_case_is_rejected_before_overwriting_reports(self):
        self.batches = [batch for batch in self.batches if batch["benchmark"] != CAP]
        artifacts = [self.directory / name for name in
                     ("capacity.json", "measurements.csv", "block-weights.csv")]
        for artifact in artifacts:
            artifact.write_text("previous analysis\n")
        with self.assertRaisesRegex(ValueError, CAP):
            self.analyze()
        for artifact in artifacts:
            self.assertEqual(artifact.read_text(), "previous analysis\n")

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
