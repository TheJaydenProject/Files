import type { SortField, SortSpec } from "../bindings";
import { registerCommand } from "./registry";

/** The active pane's sort, which the sort commands read and change. */
export interface SortControls {
  /** Null while no pane is active. */
  sort(): SortSpec | null;
  setSort(sort: SortSpec): void;
}

export interface ViewControls {
  /** Shows or hides hidden and system files together (`[folders]` in config.toml). */
  toggleHidden(): void;
}

const COLUMNS: readonly [SortField, string][] = [
  ["name", "Sort by name"],
  ["size", "Sort by size"],
  ["modified", "Sort by modified"],
];

/**
 * Sorting and what the pane lists (DESIGN Part II, "Main window: tabs, panes, views,
 * zoom", and the sort menu). Every sort item shows whether it is the current one.
 */
export function registerPaneCommands(
  pane: SortControls,
  view: ViewControls,
): void {
  registerCommand({
    id: "view.toggle-hidden",
    on: "window",
    areas: ["main"],
    title: "Show or hide hidden and system files",
    keys: ["Ctrl+H"],
    run: () => view.toggleHidden(),
  });

  const sortItem = (
    id: string,
    title: string,
    menu: { group: string; order: number },
    change: (s: SortSpec) => SortSpec,
    isCurrent: (s: SortSpec) => boolean,
    keys?: string[],
  ) =>
    registerCommand({
      id,
      on: "tab",
      areas: ["main"],
      title,
      keys,
      menus: [{ area: "sort", ...menu }],
      lit: () => {
        const sort = pane.sort();
        return sort !== null && isCurrent(sort);
      },
      run: () => {
        const sort = pane.sort();
        if (sort !== null) pane.setSort(change(sort));
      },
    });

  COLUMNS.forEach(([field, title], i) => {
    sortItem(
      `sort.by-${field}`,
      title,
      { group: "column", order: 10 + i * 10 },
      (s) => ({ ...s, field }),
      (s) => s.field === field,
    );
  });
  sortItem(
    "sort.ascending",
    "Sort ascending",
    { group: "direction", order: 40 },
    (s) => ({ ...s, descending: false }),
    (s) => !s.descending,
  );
  sortItem(
    "sort.descending",
    "Sort descending",
    { group: "direction", order: 50 },
    (s) => ({ ...s, descending: true }),
    (s) => s.descending,
  );
  sortItem(
    "sort.folders-first",
    "Folders first",
    { group: "folders", order: 60 },
    (s) => ({ ...s, foldersFirst: !s.foldersFirst }),
    (s) => s.foldersFirst,
    ["Ctrl+Shift+F"],
  );
}
