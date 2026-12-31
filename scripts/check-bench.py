# /// script
# requires-python = ">=3.12"
# dependencies = []
# ///
"""Fail when a benchmark got more than 10 % slower (DESIGN G4, 16).

criterion writes each benchmark's numbers under <target>/criterion/<group>/<bench>/:
`new/estimates.json` (this run, in nanoseconds) and, when the run was compared with a
saved baseline (`cargo bench -- --baseline before`), `change/estimates.json` (the mean's
relative change, with its 95 % confidence interval).

  compare <criterion folder>            CI: this commit against its parent, run one after
                                        the other on the same runner. Fails only when even
                                        the low end of the change's confidence interval is
                                        over the limit, so a shared runner's noise doesn't.
  stored <criterion folder> <file>      The reference PC (nightly): this run's means against
                                        the stored ones in <file>, over the limit fails.
  save <criterion folder> <file>        Writes this run's means to <file>.
  base <event> [<before>]               Prints the commit CI compares with: the push's
                                        `before` commit, else HEAD^1 (choose_base).

--limit sets the limit in percent (10). Run: uv run scripts/check-bench.py compare
target/criterion (CARGO_TARGET_DIR's criterion folder when it is set).
"""

import argparse
import json
import re
import sys
from pathlib import Path


def benches(root: Path) -> dict[str, Path]:
    """Each benchmark's folder, by its id ("listing/read_and_sort_100k")."""
    found = {}
    for meta in sorted(root.glob("*/*/new/benchmark.json")):
        info = json.loads(meta.read_text(encoding="utf-8"))
        found[info.get("full_id") or "/".join(meta.parts[-4:-2])] = meta.parent.parent
    return found


def mean_ns(folder: Path, which: str) -> float | None:
    estimates = folder / which / "estimates.json"
    if not estimates.is_file():
        return None
    return json.loads(estimates.read_text(encoding="utf-8"))["mean"]["point_estimate"]


def compare(root: Path, limit: float) -> list[str]:
    failures = []
    for bench, folder in benches(root).items():
        change = folder / "change" / "estimates.json"
        if not change.is_file():
            print(f"new   {bench}: nothing to compare with")
            continue
        mean = json.loads(change.read_text(encoding="utf-8"))["mean"]
        point = mean["point_estimate"] * 100
        low = mean["confidence_interval"]["lower_bound"] * 100
        high = mean["confidence_interval"]["upper_bound"] * 100
        slower = low > limit
        mark = "FAIL" if slower else "ok  "
        print(f"{mark}  {bench}: {point:+.1f} % (95 % sure: {low:+.1f} to {high:+.1f} %)")
        if slower:
            failures.append(f"{bench} is {point:+.1f} % slower, at least {low:+.1f} %, over {limit:g} %")
    return failures


def stored(root: Path, file: Path, limit: float) -> list[str]:
    baseline = json.loads(file.read_text(encoding="utf-8"))["mean_ns"]
    failures = []
    found = benches(root)
    for bench, before in baseline.items():
        folder = found.get(bench)
        now = None if folder is None else mean_ns(folder, "new")
        if now is None:
            print(f"skip  {bench}: not run")
            continue
        change = (now / before - 1) * 100
        slower = change > limit
        mark = "FAIL" if slower else "ok  "
        print(f"{mark}  {bench}: {now / 1e6:.2f} ms against {before / 1e6:.2f} ms ({change:+.1f} %)")
        if slower:
            failures.append(f"{bench} is {change:+.1f} % slower than stored, over {limit:g} %")
    return failures


def save(root: Path, file: Path) -> None:
    means = {bench: mean_ns(folder, "new") for bench, folder in benches(root).items()}
    file.parent.mkdir(parents=True, exist_ok=True)
    text = json.dumps({"mean_ns": {k: round(v) for k, v in means.items() if v is not None}}, indent=2)
    # LF on Windows too, as Biome and git keep it.
    file.write_text(text + "\n", encoding="utf-8", newline="\n")
    print(f"saved {len(means)} means to {file}")


def choose_base(event: str, before: str | None) -> str:
    """The commit CI measures this one against: on a push, the branch's tip before the
    push (`github.event.before`), so every commit the push brings counts (Review Focus 4);
    on a new branch or tag (forty zeros, or nothing), and on a pull request, whose merge
    commit's first parent is the base branch, the parent."""
    is_commit = before is not None and re.fullmatch(r"[0-9a-f]{40}|[0-9a-f]{64}", before) is not None
    if event == "push" and is_commit and before.strip("0") != "":
        return before
    return "HEAD^1"


def main() -> int:
    if sys.argv[1:2] == ["base"]:
        event = sys.argv[2] if len(sys.argv) > 2 else ""
        before = sys.argv[3] if len(sys.argv) > 3 else None
        print(choose_base(event, before))
        return 0
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("mode", choices=["compare", "stored", "save"])
    parser.add_argument("criterion", type=Path)
    parser.add_argument("file", type=Path, nargs="?")
    parser.add_argument("--limit", type=float, default=10.0)
    args = parser.parse_args()
    if not args.criterion.is_dir():
        print(f"no criterion folder at {args.criterion}", file=sys.stderr)
        return 2
    if args.mode == "save":
        if args.file is None:
            parser.error("save needs a file")
        save(args.criterion, args.file)
        return 0
    if args.mode == "stored" and args.file is None:
        parser.error("stored needs a file")
    failures = compare(args.criterion, args.limit) if args.mode == "compare" else stored(args.criterion, args.file, args.limit)
    if failures:
        print(f"\n{len(failures)} benchmarks got slower:", file=sys.stderr)
        for failure in failures:
            print(f"  {failure}", file=sys.stderr)
        return 1
    print("\nno benchmark got slower than the limit")
    return 0


if __name__ == "__main__":
    sys.exit(main())
