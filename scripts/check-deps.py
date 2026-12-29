# /// script
# requires-python = ">=3.12"
# dependencies = []
# ///
"""Fail when a Rust crate breaks the dependency rules (DESIGN 6.3).

The direction is apps -> feature crates -> files-win / files-core, never back:
- no crate in crates/ depends on tauri (feature crates must test without a window);
- files-core depends on no other files-* crate, and files-win only on files-core;
- no crate in crates/ depends on a crate in apps/;
- every library but files-win forbids unsafe code at its root.

Run from anywhere in the repo: uv run scripts/check-deps.py
"""

import json
import subprocess
import sys
from pathlib import Path


def load_metadata() -> dict:
    result = subprocess.run(
        ["cargo", "metadata", "--format-version", "1", "--no-deps"],
        check=True,
        capture_output=True,
        text=True,
    )
    return json.loads(result.stdout)


def find_problems(metadata: dict) -> list[str]:
    root = Path(metadata["workspace_root"]).resolve()
    problems: list[str] = []
    for package in metadata["packages"]:
        name = package["name"]
        home = Path(package["manifest_path"]).resolve().parent.relative_to(root)
        is_feature_crate = home.parts[0] == "crates"
        for dep in package["dependencies"]:
            dep_name = dep["name"]
            dep_path = dep.get("path")
            dep_home = (
                Path(dep_path).resolve().relative_to(root).parts[0]
                if dep_path
                else None
            )
            if is_feature_crate and (dep_name == "tauri" or dep_name.startswith("tauri-")):
                problems.append(
                    f"{name} -> {dep_name}: feature crates must not depend on tauri"
                )
            if is_feature_crate and dep_home == "apps":
                problems.append(
                    f"{name} -> {dep_name}: crates in crates/ must not depend on apps/"
                )
            if name == "files-core" and dep_name.startswith("files-"):
                problems.append(
                    f"{name} -> {dep_name}: files-core depends on no other files-* crate"
                )
            if name == "files-win" and dep_name.startswith("files-") and dep_name != "files-core":
                problems.append(
                    f"{name} -> {dep_name}: files-win may depend only on files-core"
                )
        # Only files-win may hold unsafe code: every other library says so at its root.
        if name != "files-win":
            for target in package["targets"]:
                if "lib" not in target["kind"]:
                    continue
                source = Path(target["src_path"]).read_text(encoding="utf-8")
                if "#![forbid(unsafe_code)]" not in source:
                    problems.append(
                        f"{name}: its lib.rs must start with #![forbid(unsafe_code)]"
                    )
    return problems


def main() -> int:
    problems = find_problems(load_metadata())
    for problem in problems:
        print(f"check-deps: {problem} (DESIGN 6.3)", file=sys.stderr)
    if problems:
        return 1
    print("check-deps: dependency rules hold")
    return 0


if __name__ == "__main__":
    sys.exit(main())
