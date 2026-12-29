import type { Flow } from "./grid-window";

/** A tab's `view` in state.toml (DESIGN 8.3, Part II "Panes, tabs, views"). */
export type ViewId =
  | "details"
  | "detailsThumbs"
  | "thumbnails"
  | "tiles"
  | "large"
  | "small"
  | "list";

/** The seven views with their titles and keys, in Part II's order. */
export const VIEWS: readonly { id: ViewId; title: string; key: string }[] = [
  { id: "details", title: "Details", key: "Ctrl+Shift+1" },
  { id: "thumbnails", title: "Thumbnails", key: "Ctrl+Shift+2" },
  { id: "detailsThumbs", title: "Details + Thumbnails", key: "Ctrl+Shift+3" },
  { id: "tiles", title: "Tiles", key: "Ctrl+Shift+4" },
  { id: "large", title: "Large Icons", key: "Ctrl+Shift+5" },
  { id: "small", title: "Small Icons", key: "Ctrl+Shift+6" },
  { id: "list", title: "List", key: "Ctrl+Shift+7" },
];

/** A view as state.toml spells it; anything else (a hand edit) shows as details. */
export function viewOf(value: string): ViewId {
  return VIEWS.find((v) => v.id === value)?.id ?? "details";
}

/** How a view draws at a zoom. */
export interface ViewLayout {
  /** Rows under column titles, or cells. */
  kind: "rows" | "cells";
  flow: Flow;
  /** The picture's size in CSS pixels: what the status line's zoom shows in icon views. */
  icon: number;
  /** A cell, or in the row views a row (its height). */
  cell: { w: number; h: number };
  /** Files show thumbnails rather than their type's icon. */
  showsThumbs: boolean;
}

/** Each view's picture at 100%; the zoom (50 to 300%) scales it. */
const ICON: Record<ViewId, number> = {
  details: 16,
  detailsThumbs: 48,
  thumbnails: 128,
  tiles: 48,
  large: 96,
  small: 16,
  list: 16,
};

/** A view's rows or cells at `zoom` percent. Text stays its size in the icon views. */
export function viewLayout(view: ViewId, zoom: number): ViewLayout {
  const icon = Math.round((ICON[view] * zoom) / 100);
  const cells = (
    w: number,
    h: number,
    flow: Flow = "rows",
    showsThumbs = true,
  ): ViewLayout => ({
    kind: "cells",
    flow,
    icon,
    cell: { w, h },
    showsThumbs,
  });
  switch (view) {
    case "details":
      return {
        kind: "rows",
        flow: "rows",
        icon,
        // ROW_HEIGHT, with the zoom.
        cell: { w: icon, h: Math.round((24 * zoom) / 100) },
        showsThumbs: false,
      };
    case "detailsThumbs":
      return {
        kind: "rows",
        flow: "rows",
        icon,
        cell: { w: icon, h: icon + Math.round((8 * zoom) / 100) },
        showsThumbs: true,
      };
    case "thumbnails":
      return cells(icon + 32, icon + 44);
    case "large":
      return cells(icon + 40, icon + 44);
    case "tiles":
      // Picture on the left; name, type and size beside it. Two fit a pane half a
      // 1080p screen wide.
      return cells(icon + 196, Math.max(icon + 16, 64));
    case "small":
      return cells(icon + 204, icon + 8, "rows", false);
    case "list":
      return cells(icon + 244, icon + 8, "columns", false);
  }
}
