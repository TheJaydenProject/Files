import type { SortField, SortSpec } from "../bindings";
import { zoomStep } from "../features/panes/zoom";
import { registerCommand } from "./registry";

/** The active pane's sort and zoom, which these commands read and change. */
export interface PaneViewControls {
  /** Null while no pane is active. */
  sort(): SortSpec | null;
  setSort(sort: SortSpec): void;
  /** The pane's zoom in percent; null while no pane is active. */
  zoom(): number | null;
  setZoom(zoom: number): void;
}

export interface ViewControls {
  /** Shows or hides hidden and system files together (`[folders]` in config.toml). */
  toggleHidden(): void;
  /** Steps the whole window's zoom (`look.scale`) in, out, or back (0). */
  zoomWindow(by: 1 | -1 | 0): void;
}

/** The sort menu's columns: name, then the ones Part II names (Type sorts by its header). */
const COLUMNS: readonly [SortField, string][] = [
  ["name", "Sort by name"],
  ["size", "Sort by size"],
  ["modified", "Sort by modified"],
  ["created", "Sort by created"],
  ["accessed", "Sort by accessed"],
  ["extension", "Sort by extension"],
];

/**
 * Sorting and what the pane lists (DESIGN Part II, "Main window: tabs, panes, views,
 * zoom", and the sort menu). Every sort item shows whether it is the current one.
 */
export function registerPaneCommands(
  pane: PaneViewControls,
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

  const steps: readonly [string, string, string, 1 | -1 | 0][] = [
    ["zoom-in", "in", "=", 1],
    ["zoom-out", "out", "-", -1],
    ["zoom-reset", "back to 100%", "0", 0],
  ];
  for (const [id, words, key, by] of steps) {
    registerCommand({
      id: `view.${id}`,
      on: "tab",
      areas: ["main"],
      title: `Zoom this pane ${words}`,
      keys: [`Ctrl+${key}`],
      run: () => {
        const zoom = pane.zoom();
        if (zoom !== null) pane.setZoom(zoomStep(zoom, by));
      },
    });
    registerCommand({
      id: `window.${id}`,
      on: "window",
      areas: ["main"],
      title: `Zoom the whole window ${by === 0 ? "back to normal" : words}`,
      keys: [`Ctrl+Shift+${key}`],
      // The main menu has "Zoom the whole window in/out" (DESIGN Part II).
      ...(by !== 0 && {
        menus: [{ area: "main", group: "zoom", order: by === 1 ? 160 : 161 }],
      }),
      run: () => view.zoomWindow(by),
    });
  }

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
    { group: "direction", order: 140 },
    (s) => ({ ...s, descending: false }),
    (s) => !s.descending,
  );
  sortItem(
    "sort.descending",
    "Sort descending",
    { group: "direction", order: 150 },
    (s) => ({ ...s, descending: true }),
    (s) => s.descending,
  );
  sortItem(
    "sort.folders-first",
    "Folders first",
    { group: "folders", order: 160 },
    (s) => ({ ...s, foldersFirst: !s.foldersFirst }),
    (s) => s.foldersFirst,
    ["Ctrl+Shift+F"],
  );
}
