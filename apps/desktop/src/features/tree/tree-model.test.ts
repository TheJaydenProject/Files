import { expect, test } from "bun:test";
import type { DriveDto } from "../../bindings";
import {
  driveLabel,
  gitBadgesByPlace,
  isInside,
  isTreeKey,
  spokenName,
  type TreeInput,
  type TreeNode,
  treeModel,
} from "./tree-model";

test("a WSL row tells Narrator it is a WSL distro (13A fix X31)", () => {
  expect(spokenName({ kind: "wsl", label: "Ubuntu" })).toBe(
    "Ubuntu, WSL distro",
  );
  // Other rows are read by their label as they are.
  expect(spokenName({ kind: "folder", label: "Ubuntu" })).toBeUndefined();
  expect(
    spokenName({ kind: "drive", label: "Local Disk (C:)" }),
  ).toBeUndefined();
});

const drive = (letter: string, label = ""): DriveDto => ({
  letter,
  label,
  filesystem: "NTFS",
  kind: "fixed",
  total: 1000,
  free: 400,
});

const base: TreeInput = {
  home: "C:\\Users\\u",
  favourites: [],
  drives: [drive("C"), drive("D", "Data")],
  activePath: null,
  follow: true,
  expanded: new Set(["pc"]),
  children: new Map(),
};

const row = (rows: TreeNode[], label: string) =>
  rows.find((r) => r.label === label);

test("follow expands to the active folder", () => {
  const rows = treeModel({ ...base, activePath: "C:\\Users\\u" });
  const c = row(rows, "Local Disk (C:)");
  const users = row(rows, "Users");
  const u = row(rows, "u");
  expect([
    c?.isExpanded,
    users?.isExpanded,
    u?.isExpanded,
    u?.isSelected,
  ]).toEqual([true, true, true, true]);
  expect([c?.depth, users?.depth, u?.depth]).toEqual([1, 2, 3]);
  expect(rows.filter((r) => r.isSelected).length).toBe(1);
});

test("without follow, nothing opens by itself", () => {
  const rows = treeModel({
    ...base,
    activePath: "C:\\Users\\u",
    follow: false,
    expanded: new Set(),
  });
  expect(rows.map((r) => r.label)).toEqual(["Home", "This PC", "Books"]);
});

test("the Books shelf is a place of its own after This PC, selected while it shows", () => {
  const rows = treeModel({ ...base, activePath: "books://Books" });
  const books = row(rows, "Books");
  expect([books?.kind, books?.place, books?.depth, books?.canExpand]).toEqual([
    "books",
    "books://Books",
    0,
    false,
  ]);
  expect(rows.at(-1)?.label).toBe("Books");
  expect(rows.filter((r) => r.isSelected).map((r) => r.label)).toEqual([
    "Books",
  ]);
});

test("loaded folders show under an expanded drive in Rust's order", () => {
  const rows = treeModel({
    ...base,
    expanded: new Set(["pc", "drive:C"]),
    children: new Map([["C:\\", ["Program Files", "Users", "Windows"]]]),
  });
  const under = rows.filter((r) => r.depth === 2).map((r) => r.label);
  expect(under).toEqual(["Program Files", "Users", "Windows"]);
  expect(row(rows, "Users")?.place).toBe("C:\\Users");
});

test("a folder known to have no subfolders can't be expanded", () => {
  const rows = treeModel({
    ...base,
    activePath: "C:\\Users\\u",
    children: new Map([["C:\\Users\\u", []]]),
  });
  expect(row(rows, "u")?.canExpand).toBe(false);
  expect(row(rows, "Users")?.canExpand).toBe(true);
});

test("the active folder is found whatever its case", () => {
  const rows = treeModel({
    ...base,
    activePath: "c:\\users\\U",
    children: new Map([["C:\\", ["Users", "Windows"]]]),
  });
  expect(rows.filter((r) => r.label.toLowerCase() === "users").length).toBe(1);
  expect(rows.find((r) => r.isSelected)?.label).toBe("U");
});

test("a drive root as the active folder selects the drive", () => {
  const rows = treeModel({ ...base, activePath: "D:\\" });
  expect(rows.find((r) => r.isSelected)?.label).toBe("Data (D:)");
});

test("a followed folder the person collapsed stays shut", () => {
  const rows = treeModel({
    ...base,
    activePath: "C:\\Users\\u",
    collapsed: new Set(["drive:C"]),
  });
  expect(row(rows, "Local Disk (C:)")?.isExpanded).toBe(false);
  expect(row(rows, "Users")).toBeUndefined();
});

test("This PC opens in the pane, and is selected while it shows there", () => {
  const rows = treeModel({ ...base, activePath: "pc://This PC" });
  const pc = row(rows, "This PC");
  expect([pc?.place, pc?.isSelected]).toEqual(["pc://This PC", true]);
  expect(rows.filter((r) => r.isSelected).length).toBe(1);
});

test("the Recycle Bin sits under This PC after the drives, selected while it shows", () => {
  const rows = treeModel({ ...base, activePath: "bin://Recycle Bin" });
  const pcRow = rows.findIndex((r) => r.label === "This PC");
  // This PC's rows end with the bin; the Books shelf comes after, at the top level.
  expect(rows.slice(pcRow + 1, -1).map((r) => r.label)).toEqual([
    "Local Disk (C:)",
    "Data (D:)",
    "Recycle Bin",
    "Captures",
  ]);
  const bin = row(rows, "Recycle Bin");
  expect([bin?.kind, bin?.place, bin?.depth, bin?.canExpand]).toEqual([
    "bin",
    "bin://Recycle Bin",
    1,
    false,
  ]);
  expect(rows.filter((r) => r.isSelected).map((r) => r.label)).toEqual([
    "Recycle Bin",
  ]);
  // This PC closed: no bin row either.
  const shut = treeModel({ ...base, expanded: new Set(), follow: false });
  expect(row(shut, "Recycle Bin")).toBeUndefined();
});

test("the Captures sit under This PC after the Recycle Bin, selected while they show", () => {
  const rows = treeModel({ ...base, activePath: "captures://Captures" });
  const captures = row(rows, "Captures");
  expect([
    captures?.kind,
    captures?.place,
    captures?.depth,
    captures?.canExpand,
  ]).toEqual(["captures", "captures://Captures", 1, false]);
  expect(rows.filter((r) => r.isSelected).map((r) => r.label)).toEqual([
    "Captures",
  ]);
});

test("WSL distros sit under This PC after the drives, and open like folders", () => {
  const wsl = ["Debian", "Ubuntu-24.04"];
  const rows = treeModel({ ...base, wsl, follow: false });
  const labels = rows.map((r) => r.label);
  expect(labels.slice(labels.indexOf("This PC"))).toEqual([
    "This PC",
    "Local Disk (C:)",
    "Data (D:)",
    "Debian",
    "Ubuntu-24.04",
    "Recycle Bin",
    "Captures",
    "Books",
  ]);
  const debian = row(rows, "Debian");
  expect(debian?.kind).toBe("wsl");
  expect(debian?.place).toBe("\\\\wsl.localhost\\Debian");
  expect(debian?.depth).toBe(1);
  // Nothing is read until it's opened: listing a distro starts WSL.
  expect(debian?.canExpand).toBe(true);
  expect(debian?.isExpanded).toBe(false);
  const opened = treeModel({
    ...base,
    wsl,
    follow: false,
    expanded: new Set(["pc", "wsl:debian"]),
    children: new Map([["\\\\wsl.localhost\\Debian", ["home", "etc"]]]),
  });
  expect(row(opened, "home")?.place).toBe("\\\\wsl.localhost\\Debian\\home");
  expect(row(opened, "home")?.depth).toBe(2);
});

test("without WSL, no distro rows", () => {
  const rows = treeModel({ ...base, follow: false });
  expect(rows.some((r) => r.kind === "wsl")).toBe(false);
});

test("drives are named as Explorer names them", () => {
  expect(driveLabel(drive("C"))).toBe("Local Disk (C:)");
  expect(driveLabel(drive("D", "Data"))).toBe("Data (D:)");
  expect(driveLabel({ ...drive("E"), kind: "removable" })).toBe(
    "USB Drive (E:)",
  );
});

test("a favourite whose folder is gone still shows, with nothing under it", () => {
  // Review Focus 3: the tree reads the folder, gets an error, and shows no subfolders.
  const gone = { name: "gone", place: "C:\\gone" };
  const rows = treeModel({
    ...base,
    favourites: [gone],
    expanded: new Set(["pc", "fav:c:\\gone"]),
    children: new Map([["C:\\gone", []]]),
  });
  const fav = row(rows, "gone");
  expect([fav?.kind, fav?.place, fav?.canExpand, fav?.isExpanded]).toEqual([
    "favourite",
    "C:\\gone",
    false,
    false,
  ]);
});

test("the tree keeps its own keys; with Ctrl or Alt they go on to the window", () => {
  const key = (
    k: string,
    mods: Partial<
      Record<"ctrlKey" | "altKey" | "metaKey" | "shiftKey", boolean>
    > = {},
  ) => ({
    key: k,
    ctrlKey: false,
    altKey: false,
    metaKey: false,
    shiftKey: false,
    ...mods,
  });
  for (const own of [
    "Enter",
    "ArrowDown",
    "ArrowLeft",
    "PageUp",
    "Home",
    "d",
  ]) {
    expect(isTreeKey(key(own))).toBe(true);
  }
  // Alt+Enter is Properties, not Enter; Ctrl+Enter and Ctrl+arrows are the window's too.
  expect(isTreeKey(key("Enter", { altKey: true }))).toBe(false);
  expect(isTreeKey(key("Enter", { ctrlKey: true }))).toBe(false);
  expect(isTreeKey(key("ArrowDown", { ctrlKey: true }))).toBe(false);
  expect(isTreeKey(key("Delete"))).toBe(false);
  expect(isTreeKey(key("F2"))).toBe(false);
});

test("a folder's git states key its subfolders by place, lower-cased, leaving out none", () => {
  expect(
    gitBadgesByPlace(
      String.raw`C:\Repo`,
      ["Src", "docs", "target"],
      ["modified", null, "untracked"],
    ),
  ).toEqual([
    [String.raw`c:\repo\src`, "modified"],
    [String.raw`c:\repo\target`, "untracked"],
  ]);
  expect(gitBadgesByPlace("C:\\", ["Repo"], ["clean"])).toEqual([
    [String.raw`c:\repo`, "clean"],
  ]);
});

test("a git change reaches only the tree's folders inside that work tree", () => {
  const repo = String.raw`C:\Code\repo`;
  expect(isInside(String.raw`c:\code\Repo\src`, repo)).toBe(true);
  expect(isInside(String.raw`C:\Code\repo`, repo)).toBe(true);
  expect(isInside(String.raw`C:\Code\repository`, repo)).toBe(false);
  expect(isInside(String.raw`C:\Code`, repo)).toBe(false);
  expect(isInside(String.raw`D:\repo`, repo)).toBe(false);
});
