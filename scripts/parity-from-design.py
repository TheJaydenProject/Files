# /// script
# requires-python = ">=3.12"
# dependencies = []
# ///
"""Write tests/parity.toml from DESIGN.md Part II (roadmap rule 4, DESIGN 18).

Every key in Part II's keyboard tables, every menu item and every dialog becomes a row
tagged with the slice that delivers it, and apps/desktop/src/commands/parity.test.ts
checks the rows due by CURRENT_SLICE against the real registry. DESIGN.md stays local,
so CI only reads the committed file: run this again after Part II or a table below
changes. CURRENT_SLICE is carried over from the file it replaces.

    uv run scripts/parity-from-design.py DESIGN.md tests/parity.toml
"""

import json
import re
import sys
import tomllib
from pathlib import Path

# Keyboard sections: the area their keys work in and the slice DESIGN 18 gives them.
KEY_SECTIONS: dict[str, tuple[str, int]] = {
    "Main window: navigating": ("main", 2),
    "Main window: selecting and clipboard": ("main", 3),
    "Main window: file operations": ("main", 3),
    "Main window: tabs, panes, views, zoom": ("main", 2),
    "Main window: everything else": ("main", 2),
    "Image viewer": ("viewer", 5),
    "PDF": ("pdf", 10),
    "Books": ("book", 10),
    "Text editor window": ("editor", 8),
}

# Keys in another slice than their section's: (area, key pattern, slice).
KEY_SLICES: list[tuple[str, str, int]] = [
    # A Details row has no left or right neighbour; the grid views give these a move,
    # with Shift or Ctrl too.
    ("main", r"((Shift|Ctrl)\+)?(Left|Right)", 5),
    # Moving with Shift or Ctrl changes or keeps a selection, which Slice 3 brings.
    ("main", r"(Shift|Ctrl)\+(Up|Down|PageUp|PageDown|Home|End)", 3),
    ("main", r"F12", 5),  # the preview panel
    ("main", r"Ctrl\+B", 10),  # Go to Books
    ("main", r"Ctrl\+I", 9),  # Go to Captures
    ("main", r"Ctrl\+Shift\+[1-7]", 5),  # the seven views
    ("main", r"Ctrl\+\+", 5),  # size the columns to fit
    ("main", r"Ctrl\+Shift\+P|Ctrl\+K|Ctrl\+,|Ctrl\+Shift\+Q", 0),  # Slice 0's commands
    ("main", r"Ctrl\+J", 8),  # the terminal
    ("main", r"Ctrl\+Shift\+J", 3),  # notifications, which jobs bring
    ("main", r"Ctrl\+F|Ctrl\+E", 6),  # search
    ("main", r"Ctrl\+Shift\+S", 7),  # Connect...
    ("main", r"Ctrl\+Shift\+A", 3),  # Admin mode, with the elevated helper
    ("main", r"Ctrl\+Alt\+C", 5),  # copy the picture's image data
    ("main", r"Ctrl\+M|Alt\+F9|Alt\+P", 6),  # rename by rules, archives
    ("main", r"Shift\+Alt\+Enter|Ctrl\+Shift\+Alt\+Enter|Ctrl\+Shift\+U", 5),  # sizes
    ("main", r"F3", 8),  # open in the text editor
]

# Keys whose Files command lives in another area than Part II's table says.
KEY_AREAS: dict[tuple[str, str], str] = {
    # Esc closes the Settings window from its own area (Task 2.13); in the panes the
    # quick filter keeps Esc, which is no command.
    ("main", "Esc"): "settings",
}

# Keys in the tables that no command holds: the vim leader and CodeMirror's own keys.
KEY_SKIPS: set[tuple[str, str]] = {
    ("editor", ","),
    ("editor", "Ctrl+Alt+Up"),
    ("editor", "Ctrl+Alt+Down"),
}

# Keys Part II gives in prose rather than a table: (area, key, title, slice).
KEYS_BY_HAND: list[tuple[str, str, str, int]] = [
    # "Link window (remote PC)": F11 full screen; Ctrl+Shift+D delay details.
    ("link", "F11", "full screen", 11),
    ("link", "Ctrl+Shift+D", "delay details", 11),
]

# Menus: the slice their items come in unless MENU_SLICES says otherwise.
MENU_DEFAULTS: dict[str, int] = {
    "main": 3,
    "pane": 3,
    "row": 3,
    "tab": 2,
    "crumb": 2,
    "archive": 6,
    "folder": 3,
    "tree": 7,
    "view": 5,
    "sort": 2,
    "group": 5,
}

# Part II describes these menus in prose rather than lists, so their items are here.
MENUS_BY_HAND: dict[str, list[str]] = {
    "crumb": [
        "Open in new tab",
        "Open in other pane",
        "Map to a drive letter…",
        "Disconnect drive",
    ],
    "archive": [
        "Extract to a folder of its name",
        "Extract here",
        "Extract to…",
        'Compress to "<name>.zip"',
        'Compress to "<name>.7z"',
    ],
    "folder": ["What is holding this folder?", "Disk usage"],
    "tree": ["Map to a drive letter…", "Disconnect drive"],
    "view": ["Show git state", "<x> view", "Sort By", "Group By"],
    "sort": ["Sort by <column>", "Folders first"],
    "group": ["No groups", "Group by <column>"],
}

# One Part II item that is two in the registry.
ITEM_SPLITS: dict[str, list[str]] = {
    "Zoom the whole window in/out": [
        "Zoom the whole window in",
        "Zoom the whole window out",
    ],
    "Larger/Smaller tiles": ["Larger tiles", "Smaller tiles"],
    "Edit / Edit and upload / Copy to other pane / Reconnect": [
        "Edit",
        "Edit and upload",
        "Copy to other pane",
        "Reconnect",
    ],
    "Map/Disconnect drive": ["Map to a drive letter…", "Disconnect drive"],
    # A books pane's five items, one line in Part II.
    "Sync books / Connect the books' server / Books folder… / Upload again / Delete here": [
        "Sync books",
        "Connect the books' server",
        "Books folder…",
        "Upload again",
        "Delete here",
    ],
}

# Items in another slice than their menu's: (menu, item pattern, slice).
MENU_SLICES: list[tuple[str, str, int]] = [
    (
        "main",
        r"Exit Files|Go to folder…|Command palette…|Zoom the whole window (in|out)"
        r"|Keyboard shortcuts|Open the settings folder|Recent folders\.\.\.|Settings",
        2,
    ),
    ("main", r"Connect…|Connections…|Cache…", 7),
    ("main", r"Rename by rules…|Search names|Search contents", 6),
    (
        "main",
        r"Calculate folder sizes|Calculate sizes of all folders"
        r"|Always show folder sizes.*|Disk usage|View",
        5,
    ),
    ("main", r"Show or hide the terminal|Open terminal here|Open in text editor", 8),
    ("pane", r"Extract here.*|Compress to zip or 7z…|search items", 6),
    ("pane", r"Sync books|Connect the books' server|Books folder…|Upload again|Delete here", 10),
    ("pane", r"all 13 capture commands", 9),
    ("pane", r"Keep the pane's zoom|Larger tiles|Smaller tiles|size items.*|View", 5),
    ("pane", r"Edit|Edit and upload|Copy to other pane|Reconnect", 7),
    ("pane", r"Open terminal here.*", 8),
    (
        "pane",
        r"Show this folder in the other pane|Swap the panes|Close the other tabs"
        r"|Move the tab to the other pane|Remove this folder from the favourites",
        2,
    ),
    ("row", r"Map to a drive letter…|Disconnect drive", 7),
    # Part II's row items for the books panes ("Upload again / Delete here (books panes)").
    ("row", r"Upload again|Delete here", 10),
    ("row", r"Rename and file away…|Trim the recording…|Make a GIF/MP4.*", 9),
    ("row", r"Copy the picture|Copy <ALGO>|Copy the checksums|Disk usage of this folder", 5),
    ("tab", r"Copy folder path", 3),
    ("tab", r"Map to a drive letter…|Disconnect drive", 7),
    ("crumb", r"Map to a drive letter…|Disconnect drive", 7),
    ("folder", r"Disk usage", 5),
]

# Where Files words an item differently: (menu, Part II's item) -> Files' title.
MENU_WORDING: dict[tuple[str, str], str] = {
    # Part II folds the toggle and its Stop into one line; Files has an item for each.
    (
        "main",
        "Always show folder sizes on local disks + Stop…",
    ): "Always show folder sizes on local disks",
    # Part II's line names the pane's size items by their Stop.
    ("pane", "size items including Stop calculating folder sizes"): "Stop calculating folder sizes",
    # Part II counts the capture group; the first of its 13 stands for them.
    ("pane", "all 13 capture commands"): "Capture the whole screen",
    # Part II folds the pane's two terminal items into one line; Files has an item for each.
    ("pane", "Open terminal here / in folder under cursor"): "Open terminal here",
    # Slice 6's words, as tests/parity.toml has kept them.
    ("pane", "Extract here / to a folder of its name / to… / to the other pane"): "Extract here",
    ("pane", "search items"): "Search everywhere",
}

# Dialog groups and the slice each comes in, then the dialogs that differ.
DIALOG_DEFAULTS: dict[str, int] = {
    "File operations": 3,
    "Remotes": 7,
    "Archives": 6,
    "Captures": 9,
    "Palette": 0,
}
DIALOG_SLICES: dict[str, int] = {
    "rename.dialog": 6,
    "sizes.ask": 5,
    "goto.dialog": 2,
    "tree.recent": 2,
    "admin.choose": 3,
    "books.folder": 10,
    # Errors from a command the palette ran show with the notifications, in Slice 3.
    "palette.problem": 3,
}
# The command that opens each built dialog.
DIALOG_COMMANDS: dict[str, str] = {
    "palette.dialog": "palette.open",
    "goto.dialog": "places.go-to",
    "tree.recent": "places.recent",
    "ops.confirm": "ops.delete",
    "shell.props": "ops.properties",
    "palette.problem": "window.new",
    "ops.target": "ops.copy-to-folder",
    "held.what": "held.what",
    "admin.choose": "admin.run-as",
    "ops.ask:<job>": "ops.details",
    "ops.details": "ops.details",
    "ops.finished": "ops.finished",
    "sizes.ask": "sizes.calculate-all",
    "captures.trim": "capture.trim",
    "captures.gif": "capture.makeGif",
    "captures.fileAway": "capture.fileAway",
    "captures.folder": "capture.folder",
    # Exit asks it while a recording runs.
    "exit.ask": "app.exit",
    "net.dialog": "net.connect",
    "net.cache": "net.cache",
    "smb.signin": "smb.sign-in",
    "smb.map": "smb.map",
    "smb.ask": "smb.disconnect",
    # Slice 6's, as tests/parity.toml has kept them.
    "rename.dialog": "rename.rules",
    "archive.compress": "archive.compress",
    "archive.extractTo": "archive.extract-to",
    "archive.password": "archive.password",
    "books.folder": "books.folder",
}

MODIFIERS = {"Ctrl", "Alt", "Shift", "Win"}
# Part II's spellings that the key grammar (DESIGN 7.6) writes another way.
KEY_NAMES = {"Escape": "Esc"}


def part_two(text: str) -> tuple[str, re.Pattern[str]]:
    """Part II's text, and a pattern for the name it gives the reference app."""
    match = re.search(r"^# Part II: the (\S+) reference$", text, re.M)
    if match is None:
        sys.exit("DESIGN.md has no '# Part II: the <name> reference' heading.")
    name = re.escape(match.group(1))
    return text[match.end() :], re.compile(rf"\b{name}('s)?\b", re.I)


def section(text: str, heading: str) -> str:
    """The body of the '## <heading>' section, up to the next '## ' heading."""
    match = re.search(rf"^## {re.escape(heading)}.*$", text, re.M)
    if match is None:
        sys.exit(f"Part II has no '## {heading}' section.")
    rest = text[match.end() :]
    end = re.search(r"^## ", rest, re.M)
    return rest[: end.start()] if end else rest


def plain(text: str, reference: re.Pattern[str]) -> str:
    """Table or list text without code marks, naming Files where Part II names the app."""
    text = reference.sub(lambda m: "Files'" if m.group(1) else "Files", text)
    return " ".join(text.replace("`", "").split())


def split_alternatives(token: str) -> list[str]:
    """'Alt+Left/Right' is Alt+Left and Alt+Right; 'Up/Down' is Up and Down."""
    parts = token.split("/")
    if len(parts) == 1 or "" in parts:
        return [token]
    first = parts[0]
    prefix = first[: first.rfind("+") + 1] if "+" in first else ""
    return [first] + [p if "+" in p else prefix + p for p in parts[1:]]


def keys_of(cell: str, before: list[str]) -> tuple[list[str], bool]:
    """The keys a table cell names, and whether it reused the row before ("+ those")."""
    those = re.fullmatch(r"`(Ctrl|Alt|Shift)` \+ those", cell)
    if those:
        return [f"{those.group(1)}+{k}" for k in before], True
    tokens = re.findall(r"`([^`]+)`", cell)
    ranged = re.fullmatch(r"`(.*?)(\d)` \.\.\. `\1(\d)`", cell)
    if ranged:
        prefix, low, high = ranged.groups()
        tokens = [f"{prefix}{n}" for n in range(int(low), int(high) + 1)]
    keys: list[str] = []
    for token in tokens:
        for key in split_alternatives(token.strip()):
            key = KEY_NAMES.get(key, key)
            if key not in MODIFIERS and key not in keys:
                keys.append(key)
    return keys, False


def slice_of(rules: list[tuple[str, str, int]], place: str, what: str, default: int) -> int:
    for rule_place, pattern, slice_ in rules:
        if rule_place == place and re.fullmatch(pattern, what):
            return slice_
    return default


def key_rows(part: str, reference: re.Pattern[str]) -> list[dict]:
    keyboard = section(part, "Keyboard")
    rows: list[dict] = []
    seen: set[tuple[str, str]] = set()
    for block in re.split(r"^### ", keyboard, flags=re.M)[1:]:
        heading, _, body = block.partition("\n")
        place = next((v for k, v in KEY_SECTIONS.items() if heading.startswith(k)), None)
        if place is None:
            continue
        area, default = place
        in_table = False
        before: list[str] = []
        for line in body.splitlines():
            if not line.startswith("|"):
                in_table = False
                continue
            cells = [c.strip() for c in line.strip().strip("|").split("|")]
            if cells[0] == "Key":
                in_table = True
                continue
            if not in_table or set(cells[0]) <= {"-"}:
                continue
            keys, reused = keys_of(cells[0], before)
            if keys and not reused:
                before = keys
            action = cells[1] if len(cells) > 1 and cells[1] else cells[0]
            title = plain(action, reference)
            for key in keys:
                if (area, key) in KEY_SKIPS or (area, key) in seen:
                    continue
                seen.add((area, key))
                rows.append(
                    {
                        "area": KEY_AREAS.get((area, key), area),
                        "keys": key,
                        "title": title,
                        "slice": slice_of(KEY_SLICES, area, key, default),
                    }
                )
    return rows


def split_items(listed: str) -> list[str]:
    """Comma-separated items, ignoring commas inside parentheses."""
    items, depth, start = [], 0, 0
    for at, char in enumerate(listed):
        depth += {"(": 1, ")": -1}.get(char, 0)
        if char == "," and depth == 0:
            items.append(listed[start:at])
            start = at + 1
    items.append(listed[start:])
    return [i.strip() for i in items if i.strip()]


def menu_rows(part: str, reference: re.Pattern[str]) -> list[dict]:
    menus = section(part, "Menus, area by area")
    listed: dict[str, list[str]] = {}
    for paragraph in re.split(r"\n\s*\n", menus):
        match = re.match(r"\*\*(\w+)\*\*[^:]*:\s*(.*)", paragraph, re.S)
        if match is None or match.group(1) in MENUS_BY_HAND:
            continue
        menu, text = match.groups()
        # The list ends where a remark in parentheses begins: "Settings. (When ...)".
        text = re.split(r"\.\s+\(", " ".join(text.split()))[0].rstrip(".")
        items = [re.sub(r"\s*\([^()]*\)", "", plain(i, reference)) for i in split_items(text)]
        listed[menu] = [i.strip() for i in items if i.strip()]
    listed.update(MENUS_BY_HAND)
    rows: list[dict] = []
    for menu, items in listed.items():
        for item in (part for i in items for part in ITEM_SPLITS.get(i, [i])):
            row = {"menu": menu, "item": item}
            if (menu, item) in MENU_WORDING:
                row["files"] = MENU_WORDING[(menu, item)]
            row["slice"] = slice_of(MENU_SLICES, menu, item, MENU_DEFAULTS[menu])
            rows.append(row)
    return rows


def dialog_rows(part: str) -> list[dict]:
    dialogs = section(part, "Dialogs")
    rows: list[dict] = []
    group = None
    for line in dialogs.splitlines():
        heading = re.fullmatch(r"\*\*(.+?)\.\*\*", line.strip())
        if heading:
            group = heading.group(1)
            continue
        listed = re.match(r"- ((?:`[^`]+`(?:\s*[/,]\s*)?)+)", line)
        if listed is None or group not in DIALOG_DEFAULTS:
            continue
        for dialog in re.findall(r"`([^`]+)`", listed.group(1)):
            row = {"dialog": dialog}
            if dialog in DIALOG_COMMANDS:
                row["command"] = DIALOG_COMMANDS[dialog]
            row["slice"] = DIALOG_SLICES.get(dialog, DIALOG_DEFAULTS[group])
            rows.append(row)
    return rows


def toml_table(name: str, row: dict) -> list[str]:
    # A JSON string is a valid TOML basic string.
    values = [
        f"{k} = {v}" if isinstance(v, int) else f"{k} = {json.dumps(v, ensure_ascii=False)}"
        for k, v in row.items()
    ]
    return [f"[[{name}]]", *values, ""]


def main() -> None:
    if len(sys.argv) != 3:
        sys.exit("usage: uv run scripts/parity-from-design.py DESIGN.md tests/parity.toml")
    design, out = Path(sys.argv[1]), Path(sys.argv[2])
    part, reference = part_two(design.read_text(encoding="utf-8"))
    current, pending = 2, []
    if out.exists():
        kept = tomllib.loads(out.read_text(encoding="utf-8"))
        current = kept.get("CURRENT_SLICE", 2)
        pending = kept.get("PENDING_SLICES", [])
    keys, menus, dialogs = key_rows(part, reference), menu_rows(part, reference), dialog_rows(part)
    keys += [
        {"area": area, "keys": key, "title": title, "slice": slice_}
        for area, key, title, slice_ in KEYS_BY_HAND
    ]
    lines = [
        "# Generated by scripts/parity-from-design.py from DESIGN.md Part II: change the",
        "# script's tables and run it again. CURRENT_SLICE and PENDING_SLICES are the values",
        "# to edit here; parity.test.ts checks every row whose slice is at most CURRENT_SLICE",
        "# and not pending (a slice built out of order that hasn't landed yet).",
        f"CURRENT_SLICE = {current}",
        f"PENDING_SLICES = [{', '.join(str(s) for s in pending)}]",
        "",
    ]
    for name, rows in (("key", keys), ("menu", menus), ("dialog", dialogs)):
        for row in rows:
            lines += toml_table(name, row)
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_text("\n".join(lines), encoding="utf-8", newline="\n")
    print(f"{out}: {len(keys)} keys, {len(menus)} menu items, {len(dialogs)} dialogs")


if __name__ == "__main__":
    main()
