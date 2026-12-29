import type { GroupBy } from "../bindings";
import { registerCommand } from "./registry";

/** The active pane's grouping, which these commands read and change. */
export interface GroupControls {
  /** Null while no pane is active. */
  group(): GroupBy | null;
  setGroup(by: GroupBy): void;
  /** The tab's columns: a checksum column groups only while it is shown. */
  columns(): readonly string[] | null;
}

/** The Group menu's items in Part II's order, after No groups. */
const GROUPS: readonly [GroupBy, string][] = [
  ["name", "Group by name"],
  ["type", "Group by type"],
  ["size", "Group by size"],
  ["modified", "Group by date modified"],
  ["created", "Group by date created"],
  ["accessed", "Group by date accessed"],
];

/** The checksum columns, which group too (Part II): their ids are their groupings. */
const CHECKSUM_GROUPS: readonly [GroupBy, string][] = [
  ["sha256", "Group by SHA-256"],
  ["md5", "Group by MD5"],
  ["sha1", "Group by SHA-1"],
  ["crc32", "Group by CRC32"],
  ["blake3", "Group by BLAKE3"],
  ["sha512", "Group by SHA-512"],
];

/**
 * The Group menu (DESIGN Part II "Columns, sorting, grouping"): No groups, then a
 * Group by item per column with groups; the one in use is ticked.
 */
export function registerGroupCommands(controls: GroupControls): void {
  const item = (
    id: string,
    by: GroupBy,
    title: string,
    group: string,
    order: number,
    when?: () => boolean,
  ) =>
    registerCommand({
      id,
      on: "tab",
      areas: ["main"],
      title,
      menus: [{ area: "group", group, order }],
      when,
      lit: () => controls.group() === by,
      run: () => controls.setGroup(by),
    });
  item("group.none", "none", "No groups", "none", 10);
  GROUPS.forEach(([by, title], i) => {
    item(`group.by-${by}`, by, title, "columns", 20 + i);
  });
  // The Git column's states, while the column shows (as the checksum columns').
  item(
    "group.by-git",
    "git",
    "Group by git state",
    "columns",
    30,
    () => controls.columns()?.includes("git") ?? false,
  );
  CHECKSUM_GROUPS.forEach(([by, title], i) => {
    item(
      `group.by-${by}`,
      by,
      title,
      "columns",
      40 + i,
      () => controls.columns()?.includes(by) ?? false,
    );
  });
}
