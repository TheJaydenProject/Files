import type { GroupBy } from "../bindings";
import { registerCommand } from "./registry";

/** The active pane's grouping, which these commands read and change. */
export interface GroupControls {
  /** Null while no pane is active. */
  group(): GroupBy | null;
  setGroup(by: GroupBy): void;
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
  ) =>
    registerCommand({
      id,
      on: "tab",
      areas: ["main"],
      title,
      menus: [{ area: "group", group, order }],
      lit: () => controls.group() === by,
      run: () => controls.setGroup(by),
    });
  item("group.none", "none", "No groups", "none", 10);
  GROUPS.forEach(([by, title], i) => {
    item(`group.by-${by}`, by, title, "columns", 20 + i);
  });
}
