# /// script
# requires-python = ">=3.12"
# dependencies = []
# ///
"""Tests for check-bench.py, on criterion folders written the way criterion 0.8 writes
them. Run: uv run scripts/check-bench-test.py"""

import contextlib
import importlib.util
import io
import json
import sys
import tempfile
import unittest
from pathlib import Path

# No __pycache__ beside the scripts.
sys.dont_write_bytecode = True
_spec = importlib.util.spec_from_file_location("check_bench", Path(__file__).with_name("check-bench.py"))
check_bench = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(check_bench)

LISTING = "listing/read_and_sort_100k"


def estimate(point: float, low: float, high: float) -> dict:
    return {
        "confidence_interval": {"confidence_level": 0.95, "lower_bound": low, "upper_bound": high},
        "point_estimate": point,
        "standard_error": (high - low) / 4,
    }


def bench(root: Path, full_id: str, mean_ns: float, change: tuple[float, float, float] | None = None) -> None:
    """One benchmark's folder: this run's mean and, when compared, the mean's change."""
    group, function = full_id.split("/")
    folder = root / group / function
    (folder / "new").mkdir(parents=True)
    (folder / "new" / "benchmark.json").write_text(
        json.dumps({"group_id": group, "function_id": function, "full_id": full_id}), encoding="utf-8"
    )
    (folder / "new" / "estimates.json").write_text(
        json.dumps({"mean": estimate(mean_ns, mean_ns * 0.97, mean_ns * 1.03)}), encoding="utf-8"
    )
    if change is not None:
        (folder / "change").mkdir()
        (folder / "change" / "estimates.json").write_text(
            json.dumps({"mean": estimate(*change), "median": estimate(*change)}), encoding="utf-8"
        )


def quietly(work):
    with contextlib.redirect_stdout(io.StringIO()):
        return work()


class CompareWithParent(unittest.TestCase):
    def test_listing_benchmark_regression_fails_ci(self):
        # A dependency update makes listing 30 % slower (Review Focus 4).
        with tempfile.TemporaryDirectory() as root:
            bench(Path(root), LISTING, 139e6, change=(0.30, 0.26, 0.34))
            bench(Path(root), "hashing/sha256_16mib", 9e6, change=(0.01, -0.02, 0.04))
            failures = quietly(lambda: check_bench.compare(Path(root), 10.0))
        self.assertEqual(len(failures), 1, "a 30 % slower listing passed")
        self.assertIn(LISTING, failures[0])

    def test_noise_on_a_shared_runner_never_fails(self):
        # +12 % measured, but it may be +2 %: only a change surely over 10 % fails.
        with tempfile.TemporaryDirectory() as root:
            bench(Path(root), LISTING, 120e6, change=(0.12, 0.02, 0.22))
            bench(Path(root), "listing/sort_keys_100k", 58e6)
            self.assertEqual(quietly(lambda: check_bench.compare(Path(root), 10.0)), [])


class CompareWithStored(unittest.TestCase):
    def test_the_reference_pc_fails_over_its_stored_numbers(self):
        with tempfile.TemporaryDirectory() as root:
            stored = Path(root) / "baselines" / "reference-pc.json"
            bench(Path(root), LISTING, 100e6)
            quietly(lambda: check_bench.save(Path(root), stored))
            bench(Path(root) / "later", LISTING, 112e6)
            bench(Path(root) / "same", LISTING, 104e6)
            slower = quietly(lambda: check_bench.stored(Path(root) / "later", stored, 10.0))
            same = quietly(lambda: check_bench.stored(Path(root) / "same", stored, 10.0))
        self.assertEqual(len(slower), 1, "a 12 % slower listing passed on the reference PC")
        self.assertEqual(same, [])


class ChooseBase(unittest.TestCase):
    BEFORE = "3d3c42e5aac5ba805825da76410c181273ba90b1"

    def test_a_push_compares_with_the_commit_before_the_push(self):
        # Review Focus 4: commit 1 makes listing 30 % slower and commit 2 fixes a doc; both
        # go in one push. Against HEAD^1 (commit 1) nothing changed: the base is the
        # branch's tip before the push.
        self.assertEqual(check_bench.choose_base("push", self.BEFORE), self.BEFORE)

    def test_a_new_branch_or_a_pull_request_compares_with_the_parent(self):
        # A new branch or a tag: GitHub sends forty zeros, or nothing.
        for before in ("0" * 40, "", None):
            self.assertEqual(check_bench.choose_base("push", before), "HEAD^1")
        # A pull request's merge commit: its first parent is the base branch's tip.
        self.assertEqual(check_bench.choose_base("pull_request", self.BEFORE), "HEAD^1")
        self.assertEqual(check_bench.choose_base("workflow_dispatch", None), "HEAD^1")
        # Only a commit id reaches git checkout.
        self.assertEqual(check_bench.choose_base("push", "--orphan x"), "HEAD^1")


if __name__ == "__main__":
    unittest.main()
