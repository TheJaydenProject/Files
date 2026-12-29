import { VIEWS, type ViewId } from "../features/panes/views/views";
import { zoomStep } from "../features/panes/zoom";
import { type MenuArea, registerCommand } from "./registry";

/** The active pane's view and zoom, which these commands read and change. */
export interface ViewPaneControls {
  /** Null while no pane is active. */
  view(): ViewId | null;
  setView(view: ViewId): void;
  zoom(): number | null;
  setZoom(zoom: number): void;
  /** "Keep the pane's zoom": a new view takes the zoom along instead of starting at 100%. */
  keepZoom(): boolean | null;
  setKeepZoom(on: boolean): void;
  /** Opens one of the view menus at the cursor, as the palette asks for them. */
  openMenu(area: MenuArea): void;
}

/**
 * The views (DESIGN Part II, "Panes, tabs, views", and the view, sort and group menus):
 * the seven views with their keys, the View submenu in the main and pane menus, and the
 * tile size and zoom items of the pane menu.
 */
export function registerViewCommands(pane: ViewPaneControls): void {
  VIEWS.forEach((view, i) => {
    registerCommand({
      id: `frame.view.${view.id}`,
      on: "tab",
      areas: ["main"],
      title: `${view.title} view`,
      keys: [view.key],
      menus: [{ area: "view", group: "views", order: 20 + i }],
      lit: () => pane.view() === view.id,
      run: () => pane.setView(view.id),
    });
  });

  const submenu = (
    id: string,
    title: string,
    area: MenuArea,
    menus: { area: MenuArea; group: string; order: number }[],
  ) =>
    registerCommand({
      id,
      on: "tab",
      areas: ["main"],
      title,
      submenu: area,
      menus,
      run: () => pane.openMenu(area),
    });
  // Part II: the main menu opens with "View, Settings"; the pane menu ends with View.
  submenu("frame.view-menu", "View", "view", [
    { area: "main", group: "settings", order: 5 },
    { area: "pane", group: "view", order: 900 },
  ]);
  // Also in the column titles' menu (Part II "Columns, sorting, grouping").
  submenu("view.sort-menu", "Sort By", "sort", [
    { area: "view", group: "arrange", order: 50 },
    { area: "header", group: "arrange", order: 20 },
  ]);
  submenu("view.group-menu", "Group By", "group", [
    { area: "view", group: "arrange", order: 60 },
    { area: "header", group: "arrange", order: 21 },
  ]);

  const tileSize = (id: string, title: string, by: 1 | -1, order: number) =>
    registerCommand({
      id,
      on: "tab",
      areas: ["main"],
      title,
      menus: [{ area: "pane", group: "zoom", order }],
      run: () => {
        const zoom = pane.zoom();
        if (zoom !== null) pane.setZoom(zoomStep(zoom, by));
      },
    });
  tileSize("view.larger-tiles", "Larger tiles", 1, 410);
  tileSize("view.smaller-tiles", "Smaller tiles", -1, 411);
  registerCommand({
    id: "view.keep-zoom",
    on: "tab",
    areas: ["main"],
    title: "Keep the pane's zoom",
    menus: [{ area: "pane", group: "zoom", order: 400 }],
    lit: () => pane.keepZoom() === true,
    run: () => {
      const on = pane.keepZoom();
      if (on !== null) pane.setKeepZoom(!on);
    },
  });
}
