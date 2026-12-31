import type { DriveDto, DriveKindDto, GitBadge } from "../../bindings";
import {
  BIN_ADDRESS,
  BOOKS_ADDRESS,
  CAPTURES_ADDRESS,
  PC_ADDRESS,
} from "../panes/crumbs";

export type TreeNodeKind =
  | "home"
  | "favourite"
  | "pc"
  | "drive"
  | "folder"
  | "bin"
  | "captures"
  | "books"
  /** A WSL distro (B-29): `\\wsl.localhost\<name>`, read only once opened. Narrator hears
   * what it is (spokenName). */
  | "wsl";

/** One visible row of the folder tree. */
export interface TreeNode {
  /** Unique among the rows: the root it hangs under, then its place (lower-cased). */
  id: string;
  kind: TreeNodeKind;
  label: string;
  /** The place it opens in the pane (This PC's is the drives overview). */
  place: string | null;
  depth: number;
  isExpanded: boolean;
  /** The active pane's folder. */
  isSelected: boolean;
  /** False once its folder turned out to have no subfolders. */
  canExpand: boolean;
  /** A drive's space, for its free-space line. */
  drive?: DriveDto;
}

export interface Favourite {
  name: string;
  place: string;
}

export interface TreeInput {
  home: string;
  favourites: readonly Favourite[];
  drives: readonly DriveDto[];
  /** WSL's distros (B-29), as `[tree] wsl` shows them; none without WSL. */
  wsl?: readonly string[];
  activePath: string | null;
  /** `[tree] follow`: open the tree to the active folder. */
  follow: boolean;
  /** Rows the person opened, by id. */
  expanded: ReadonlySet<string>;
  /** Rows the person closed although follow would open them, by id. */
  collapsed?: ReadonlySet<string>;
  /** Subfolder names by folder, as Rust read and sorted them. */
  children: ReadonlyMap<string, readonly string[]>;
}

const KIND_NAMES: Record<DriveKindDto, string> = {
  fixed: "Local Disk",
  removable: "USB Drive",
  network: "Network Drive",
  optical: "DVD Drive",
  ram: "RAM Disk",
  unknown: "Drive",
};

/** "Data (D:)", or Explorer's name for the kind when the drive has no label. */
export function driveLabel(d: DriveDto): string {
  return `${d.label || KIND_NAMES[d.kind]} (${d.letter}:)`;
}

function join(parent: string, name: string): string {
  return parent.endsWith("\\") ? `${parent}${name}` : `${parent}\\${name}`;
}

const lower = (s: string) => s.toLowerCase();

/** A subfolder's place, lower-cased as row ids have it. */
export function childKey(parent: string, name: string): string {
  return lower(join(parent, name));
}

/**
 * What Narrator reads for a row whose label alone doesn't say what it is: a WSL distro's
 * is only its name, "Ubuntu" (13A fix X31). Undefined: the label as it is.
 */
export function spokenName(row: {
  kind: TreeNodeKind;
  label: string;
}): string | undefined {
  return row.kind === "wsl" ? `${row.label}, WSL distro` : undefined;
}

/** `place` is `folder` or a folder under it, as Windows compares names (any case). */
export function isInside(place: string, folder: string): boolean {
  const at = lower(place);
  const top = lower(folder).replace(/\\$/, "");
  return at === top || at.startsWith(`${top}\\`);
}

/**
 * The tree's git badges by place, lower-cased as row ids are: a folder's subfolder names
 * with the states gitBadges gave them, in the same order; a name without one is left out.
 */
export function gitBadgesByPlace(
  parent: string,
  names: readonly string[],
  states: readonly (GitBadge | null)[],
): [string, GitBadge][] {
  return names.flatMap((name, i) => {
    const state = states[i];
    return state === null || state === undefined
      ? []
      : [[childKey(parent, name), state] as [string, GitBadge]];
  });
}

/**
 * The places from a drive root down to `path`: "C:\Users\u" gives "C:\", "C:\Users",
 * "C:\Users\u". Empty for a path that isn't on a drive (a share, say).
 */
function chainOf(path: string): string[] {
  const match = /^([A-Za-z]):\\?(.*)$/.exec(path);
  if (match === null) return [];
  const root = `${(match[1] ?? "").toUpperCase()}:\\`;
  const chain = [root];
  for (const part of (match[2] ?? "").split("\\").filter((p) => p !== "")) {
    chain.push(join(chain.at(-1) ?? root, part));
  }
  return chain;
}

/**
 * The folder tree's visible rows, top to bottom (DESIGN Part II, "Panes, tabs, views"):
 * Home, favourites, then This PC with its drives. With follow on, the rows down to the
 * active folder and the folder itself open, and it is selected under its drive, even
 * before its parents' folders are read: the path alone gives the chain, and the rest
 * fills in as folders load.
 */
export function treeModel(input: TreeInput): TreeNode[] {
  const { drives, children, expanded } = input;
  const chain =
    input.follow && input.activePath ? chainOf(input.activePath) : [];
  const driveId = chain[0] === undefined ? null : `drive:${chain[0][0]}`;
  const onChain = new Set(chain.map(lower));
  const forced = new Set<string>();
  let selected: string | null = null;
  if (driveId !== null && drives.some((d) => `drive:${d.letter}` === driveId)) {
    forced.add("pc");
    forced.add(driveId);
    // The active folder opens too, showing its subfolders, as Explorer's tree does.
    for (const place of chain.slice(1))
      forced.add(`${driveId}>${lower(place)}`);
    selected =
      chain.length === 1 ? driveId : `${driveId}>${lower(chain.at(-1) ?? "")}`;
  }
  if (input.follow && input.activePath === PC_ADDRESS) selected = "pc";
  if (input.follow && input.activePath === BIN_ADDRESS) {
    forced.add("pc");
    selected = "bin";
  }
  if (input.follow && input.activePath === CAPTURES_ADDRESS) {
    forced.add("pc");
    selected = "captures";
  }
  if (input.follow && input.activePath === BOOKS_ADDRESS) selected = "books";
  const isOpen = (id: string) =>
    (expanded.has(id) || forced.has(id)) && !input.collapsed?.has(id);
  const canExpand = (place: string) => children.get(place)?.length !== 0;
  const rows: TreeNode[] = [];

  const folders = (rootId: string, parent: string, depth: number) => {
    const names = [...(children.get(parent) ?? [])];
    // The followed chain shows even before (or without, if filtered out) its folder.
    const next = onChain.has(lower(parent))
      ? chain[chain.findIndex((p) => lower(p) === lower(parent)) + 1]
      : undefined;
    const nextName = next?.slice(next.lastIndexOf("\\") + 1);
    if (nextName && !names.some((n) => lower(n) === lower(nextName))) {
      names.push(nextName);
    }
    for (const name of names) {
      const place = join(parent, name);
      const id = `${rootId}>${lower(place)}`;
      const isExpandable = canExpand(place);
      const isExpanded = isExpandable && isOpen(id);
      rows.push({
        id,
        kind: "folder",
        label: name,
        place,
        depth,
        isExpanded,
        isSelected: id === selected,
        canExpand: isExpandable,
      });
      if (isExpanded) folders(rootId, place, depth + 1);
    }
  };

  const root = (
    id: string,
    kind: TreeNodeKind,
    label: string,
    place: string,
  ) => {
    const isExpanded = canExpand(place) && isOpen(id);
    rows.push({
      id,
      kind,
      label,
      place,
      depth: 0,
      isExpanded,
      isSelected: id === selected,
      canExpand: canExpand(place),
    });
    if (isExpanded) folders(id, place, 1);
  };

  root("home", "home", "Home", input.home);
  for (const fav of input.favourites) {
    root(`fav:${lower(fav.place)}`, "favourite", fav.name, fav.place);
  }
  // This PC opens the drives overview; its children are the drives, not a folder's.
  const isPcOpen = isOpen("pc");
  rows.push({
    id: "pc",
    kind: "pc",
    label: "This PC",
    place: PC_ADDRESS,
    depth: 0,
    isExpanded: isPcOpen,
    isSelected: selected === "pc",
    canExpand: true,
  });
  if (isPcOpen) {
    for (const d of drives) {
      const id = `drive:${d.letter}`;
      const place = `${d.letter}:\\`;
      const isExpanded = canExpand(place) && isOpen(id);
      rows.push({
        id,
        kind: "drive",
        label: driveLabel(d),
        place,
        depth: 1,
        isExpanded,
        isSelected: id === selected,
        canExpand: canExpand(place),
        drive: d,
      });
      if (isExpanded) folders(id, place, 2);
    }
    // WSL's distros, after the drives (B-29): read only once opened, which starts WSL.
    for (const name of input.wsl ?? []) {
      const id = `wsl:${lower(name)}`;
      const place = `\\\\wsl.localhost\\${name}`;
      const isExpanded = canExpand(place) && isOpen(id);
      rows.push({
        id,
        kind: "wsl",
        label: name,
        place,
        depth: 1,
        isExpanded,
        isSelected: false,
        canExpand: canExpand(place),
      });
      if (isExpanded) folders(id, place, 2);
    }
    // After the drives (B-17): a place of its own, with no folders to open beneath it.
    rows.push({
      id: "bin",
      kind: "bin",
      label: "Recycle Bin",
      place: BIN_ADDRESS,
      depth: 1,
      isExpanded: false,
      isSelected: selected === "bin",
      canExpand: false,
    });
    // Every capture, newest first (FR-16): a place of its own, like the bin.
    rows.push({
      id: "captures",
      kind: "captures",
      label: "Captures",
      place: CAPTURES_ADDRESS,
      depth: 1,
      isExpanded: false,
      isSelected: selected === "captures",
      canExpand: false,
    });
  }
  // The Books shelf, after This PC (Part II's sidebar): a place of its own.
  rows.push({
    id: "books",
    kind: "books",
    label: "Books",
    place: BOOKS_ADDRESS,
    depth: 0,
    isExpanded: false,
    isSelected: selected === "books",
    canExpand: false,
  });
  return rows;
}

/** The keys that move the tree's cursor, open its row, or expand and collapse it. */
const TREE_KEYS = new Set([
  "ArrowDown",
  "ArrowUp",
  "PageDown",
  "PageUp",
  "Home",
  "End",
  "ArrowRight",
  "ArrowLeft",
  "Enter",
]);

/**
 * Whether the tree keeps a key: its moves, Enter and a letter to jump by. Held with Ctrl
 * or Alt they are the window's commands instead (Alt+Enter is Properties, not Enter).
 */
export function isTreeKey(e: {
  key: string;
  ctrlKey: boolean;
  altKey: boolean;
  metaKey: boolean;
}): boolean {
  if (e.ctrlKey || e.altKey || e.metaKey) return false;
  return TREE_KEYS.has(e.key) || e.key.length === 1;
}
