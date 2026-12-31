# /// script
# requires-python = ">=3.12"
# dependencies = []
# ///
"""Fail when a colour token pair misses WCAG 2.2 AA contrast (DESIGN NFR-14, B-12).

Reads the dark theme (`:root`) and the light one (`:root[data-theme="light"]`) from the
tokens stylesheet and checks each pair the UI draws: text at 4.5:1, UI parts (control
borders, the cursor's outline, a chosen row against the list, badges) at 3:1. A colour
with alpha is laid over what it sits on first. The window materials (mica, acrylic) make
`--bg` see-through over the desktop, which no file can check; their pairs are judged on
the theme's own `--bg`.

Run from anywhere in the repo:
  uv run scripts/check-contrast.py apps/desktop/src/styles/tokens.css
"""

import re
import sys
from pathlib import Path

TEXT = 4.5
UI = 3.0

SURFACES = ["--bg", "--surface", "--surface-raised", "--surface-hover", "--surface-inactive"]

# (foreground, background, ratio, what it is)
PAIRS: list[tuple[str, str, float, str]] = [
    *[("--fg", s, TEXT, "text") for s in SURFACES],
    *[("--muted", s, TEXT, "secondary text") for s in SURFACES],
    *[("--accent", s, TEXT, "links and accented text") for s in SURFACES[:3]],
    *[("--error", s, TEXT, "problems") for s in SURFACES[:3]],
    *[("--lit", s, TEXT, "lit text") for s in SURFACES[:3]],
    ("--cursor-row-fg", "--cursor-row", TEXT, "the cursor's row"),
    ("--selected-row-fg", "--selected-row", TEXT, "a chosen row"),
    ("--cursor-row-key-border", "--cursor-row", UI, "a key's border on the cursor's row"),
    # Among chosen rows the cursor's fill differs by hue alone; its ring doesn't (B-16).
    ("--cursor-ring", "--cursor-row", UI, "the cursor's ring inside a selection"),
    *[("--control-border", s, UI, "control borders") for s in SURFACES[:3]],
    *[("--accent", s, UI, "focus rings") for s in SURFACES[:3]],
    ("--cursor-outline", "--surface", UI, "the cursor's outline"),
    ("--selected-row", "--surface", UI, "a chosen row against the list"),
    ("--cursor-row", "--surface", UI, "the cursor's row against the list"),
    *[
        (badge, "--surface", UI, "git badges against the list")
        for badge in ["--git-clean", "--git-untracked", "--git-modified", "--git-staged", "--git-conflict"]
    ],
    *[
        ("--git-on", badge, UI, "a git badge's mark")
        for badge in ["--git-clean", "--git-untracked", "--git-modified", "--git-staged", "--git-conflict"]
    ],
]


def blocks(css: str) -> dict[str, dict[str, str]]:
    """The custom properties of the dark (`:root`) and light theme blocks."""
    text = re.sub(r"/\*.*?\*/", "", css, flags=re.S)
    themes: dict[str, dict[str, str]] = {}
    for selector, body in re.findall(r"([^{}]+)\{([^{}]*)\}", text):
        selector = " ".join(selector.split())
        name = {":root": "dark", ':root[data-theme="light"]': "light"}.get(selector)
        if name is None:
            continue
        props = dict(re.findall(r"(--[\w-]+)\s*:\s*([^;]+);", body))
        themes.setdefault(name, {}).update({k: v.strip() for k, v in props.items()})
    # The light theme changes some tokens; the rest are the dark theme's.
    if "light" in themes:
        themes["light"] = {**themes.get("dark", {}), **themes["light"]}
    return themes


def colour(value: str) -> tuple[float, float, float, float]:
    """`#rgb`, `#rrggbb`, `rgb(r g b)` or `rgb(r g b / a%)` as 0..1 channels and alpha."""
    value = value.strip()
    if value.startswith("#"):
        digits = value[1:]
        if len(digits) == 3:
            digits = "".join(d * 2 for d in digits)
        r, g, b = (int(digits[i : i + 2], 16) / 255 for i in (0, 2, 4))
        return r, g, b, 1.0
    match = re.fullmatch(r"rgba?\(\s*([\d.]+)[\s,]+([\d.]+)[\s,]+([\d.]+)\s*(?:[/,]\s*([\d.]+)(%?))?\s*\)", value)
    if match is None:
        raise ValueError(f"not a colour this script reads: {value}")
    r, g, b = (float(match.group(i)) / 255 for i in (1, 2, 3))
    alpha = 1.0
    if match.group(4) is not None:
        alpha = float(match.group(4)) / (100 if match.group(5) == "%" else 1)
    return r, g, b, alpha


def over(top: tuple[float, float, float, float], under: tuple[float, float, float, float]) -> tuple[float, float, float]:
    """`top` laid over an opaque `under`."""
    a = top[3]
    return tuple(top[i] * a + under[i] * (1 - a) for i in range(3))  # type: ignore[return-value]


def luminance(rgb: tuple[float, float, float]) -> float:
    def channel(c: float) -> float:
        return c / 12.92 if c <= 0.04045 else ((c + 0.055) / 1.055) ** 2.4

    r, g, b = (channel(c) for c in rgb)
    return 0.2126 * r + 0.7152 * g + 0.0722 * b


def ratio(a: tuple[float, float, float], b: tuple[float, float, float]) -> float:
    la, lb = sorted((luminance(a), luminance(b)), reverse=True)
    return (la + 0.05) / (lb + 0.05)


def check(themes: dict[str, dict[str, str]]) -> list[str]:
    failures = []
    for theme, tokens in themes.items():
        for fg, bg, needed, what in PAIRS:
            if fg not in tokens or bg not in tokens:
                failures.append(f"{theme}: {fg} on {bg} ({what}): a token is missing")
                continue
            base = colour(tokens[bg])
            # A see-through background sits on the theme's own surface.
            back = over(base, colour(tokens["--surface"])) if base[3] < 1 else base[:3]
            front = over(colour(tokens[fg]), (*back, 1.0))
            got = ratio(front, back)
            mark = "ok  " if got >= needed else "FAIL"
            print(f"{mark} {theme:5} {got:5.2f}:1 (needs {needed}:1)  {fg} on {bg}: {what}")
            if got < needed:
                failures.append(f"{theme}: {fg} on {bg} ({what}) is {got:.2f}:1, needs {needed}:1")
    return failures


def main() -> int:
    if len(sys.argv) != 2:
        print("usage: check-contrast.py <tokens.css>", file=sys.stderr)
        return 2
    themes = blocks(Path(sys.argv[1]).read_text(encoding="utf-8"))
    if set(themes) != {"dark", "light"}:
        print(f"expected a dark and a light theme, found {sorted(themes)}", file=sys.stderr)
        return 2
    failures = check(themes)
    if failures:
        print(f"\n{len(failures)} pairs miss WCAG 2.2 AA:", file=sys.stderr)
        for failure in failures:
            print(f"  {failure}", file=sys.stderr)
        return 1
    print(f"\nevery pair meets WCAG 2.2 AA in both themes ({len(PAIRS)} pairs each)")
    return 0


if __name__ == "__main__":
    sys.exit(main())
