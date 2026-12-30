# /// script
# requires-python = ">=3.12"
# dependencies = []
# ///
"""Fail when a JavaScript package that ships in Files has a licence C-7 doesn't allow.

C-7 allows only licences compatible with Files' GPL-3.0-or-later, and deny.toml lists
them for cargo-deny; this
checks the same list against what ends up in the UI bundle: the `dependencies` of each
bun workspace package and everything they pull in, plus the workspace packages' own
licence fields. devDependencies (compiler, linter, bundler) are build tools that never
ship, so they aren't checked.

Run from anywhere in the repo, after `bun install`: uv run scripts/check-js-licenses.py
"""

import json
import sys
import tomllib
from pathlib import Path


def allowed_licences(repo: Path) -> set[str]:
    with open(repo / "deny.toml", "rb") as f:
        return set(tomllib.load(f)["licenses"]["allow"])


def workspace_folders(repo: Path) -> list[Path]:
    root = json.loads((repo / "package.json").read_text(encoding="utf-8"))
    folders = [repo]
    for pattern in root.get("workspaces", []):
        folders += [p.parent for p in sorted(repo.glob(f"{pattern}/package.json"))]
    return folders


def find_package(name: str, start: Path) -> Path | None:
    """Node's lookup: node_modules/<name> in `start` or the nearest folder above it.
    bun links packages into its store, so the result is the real folder, where the
    package's own dependencies sit next to it."""
    for folder in [start, *start.parents]:
        if (folder / "node_modules" / name / "package.json").is_file():
            return (folder / "node_modules" / name).resolve()
    return None


def licence_of(manifest: dict) -> str:
    value = manifest.get("license")
    if isinstance(value, dict):  # the old {"type": "MIT"} form
        value = value.get("type")
    if value is None and isinstance(manifest.get("licenses"), list):  # older still
        value = " OR ".join(
            entry["type"]
            for entry in manifest["licenses"]
            if isinstance(entry, dict) and entry.get("type")
        )
    return value or ""


def is_allowed(expression: str, allowed: set[str]) -> bool:
    """An SPDX expression: OR needs one allowed side, AND needs both, parentheses
    group, and `A WITH exception` passes when it is listed or A alone is."""
    tokens = expression.replace("(", " ( ").replace(")", " ) ").split()
    pos = 0

    def at(word: str) -> bool:
        return pos < len(tokens) and tokens[pos].upper() == word

    def take() -> str:
        nonlocal pos
        pos += 1
        return tokens[pos - 1]

    def either() -> bool:
        result = both()
        while at("OR"):
            take()
            result = both() or result  # both() first: it must consume its tokens
        return result

    def both() -> bool:
        result = single()
        while at("AND"):
            take()
            result = single() and result
        return result

    def single() -> bool:
        if pos >= len(tokens):
            return False
        if at("("):
            take()
            result = either()
            return at(")") and take() == ")" and result
        name = take()
        if at("WITH"):
            take()
            exception = take() if pos < len(tokens) else ""
            return f"{name} WITH {exception}" in allowed or name in allowed
        return name in allowed

    return bool(tokens) and either() and pos == len(tokens)


def find_problems(repo: Path) -> tuple[list[str], int]:
    allowed = allowed_licences(repo)
    problems: list[str] = []
    seen: set[Path] = set()
    # (package name, folder to look from, who needs it, whether it may be absent)
    queue: list[tuple[str, Path, str, bool]] = []
    for folder in workspace_folders(repo):
        manifest = json.loads((folder / "package.json").read_text(encoding="utf-8"))
        label = manifest.get("name", folder.name)
        licence = licence_of(manifest)
        if not is_allowed(licence, allowed):
            problems.append(f"{label} (this repo): licence {licence or 'missing'!r}")
        queue += [(dep, folder, label, False) for dep in manifest.get("dependencies", {})]
    while queue:
        name, start, needed_by, optional = queue.pop()
        found = find_package(name, start)
        if found is None:
            # Optional dependencies are often for other platforms and not installed.
            if not optional:
                problems.append(f"{name} (needed by {needed_by}) isn't installed; run bun install")
            continue
        if found in seen:
            continue
        seen.add(found)
        manifest = json.loads((found / "package.json").read_text(encoding="utf-8"))
        label = f"{manifest.get('name', name)}@{manifest.get('version', '?')}"
        licence = licence_of(manifest)
        if not is_allowed(licence, allowed):
            problems.append(f"{label} (needed by {needed_by}): licence {licence or 'missing'!r}")
        queue += [(dep, found, label, False) for dep in manifest.get("dependencies", {})]
        queue += [(dep, found, label, True) for dep in manifest.get("optionalDependencies", {})]
    return problems, len(seen)


def main() -> int:
    repo = Path(sys.argv[1]).resolve() if len(sys.argv) > 1 else Path(__file__).resolve().parent.parent
    problems, checked = find_problems(repo)
    for problem in problems:
        print(problem)
    if problems:
        print(f"{len(problems)} licence problem(s); allowed licences are listed in deny.toml (DESIGN C-7)")
        return 1
    print(f"{checked} shipped JavaScript packages checked; every licence is allowed")
    return 0


if __name__ == "__main__":
    sys.exit(main())
