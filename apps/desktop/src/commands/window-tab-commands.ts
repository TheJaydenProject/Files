import { registerCommand } from "./registry";

/** What the window-tab commands ask of the window (DESIGN FR-2: window tabs). */
export interface WindowTabControls {
  /** A new window tab on the folders the panes show, after the shown one. */
  newTab(): void;
  /** On `index` (the window tab whose menu ran it), or else the shown one. */
  close(index?: number): void;
  closeOthers(index?: number): void;
  next(): void;
  previous(): void;
  move(by: 1 | -1, index?: number): void;
  toNewWindow(index?: number): void;
  /** How many window tabs the window has. */
  count(): number;
}

/** A window tab's menu passes the window tab it was opened on; keys pass nothing. */
function windowTabIndex(args: unknown): number | undefined {
  if (typeof args !== "object" || args === null) return undefined;
  const { index } = args as Record<string, unknown>;
  return typeof index === "number" ? index : undefined;
}

/**
 * Window tabs, beyond Part II's keys: Ctrl+Alt sits beside the pane tabs' own keys
 * (Ctrl+T, Ctrl+W, Ctrl+PageDown), which Part II already gives to the panes. Each has
 * a menu or palette way that needs no dragging (WCAG 2.5.7).
 */
export function registerWindowTabCommands(w: WindowTabControls): void {
  const hasOthers = () => w.count() > 1;
  registerCommand({
    id: "window-tabs.new",
    on: "window",
    areas: ["main"],
    title: "New window tab",
    keys: ["Ctrl+Alt+T"],
    menus: [
      { area: "windowTab", group: "new", order: 10 },
      { area: "main", group: "palette", order: 122 },
    ],
    run: () => w.newTab(),
  });
  registerCommand({
    id: "window-tabs.close",
    on: "window",
    areas: ["main"],
    title: "Close the window tab",
    keys: ["Ctrl+Alt+W"],
    menus: [{ area: "windowTab", group: "close", order: 20 }],
    enabled: hasOthers,
    run: (_ctx, args) => w.close(windowTabIndex(args)),
  });
  registerCommand({
    id: "window-tabs.close-others",
    on: "window",
    areas: ["main"],
    title: "Close the other window tabs",
    menus: [{ area: "windowTab", group: "close", order: 30 }],
    enabled: hasOthers,
    run: (_ctx, args) => w.closeOthers(windowTabIndex(args)),
  });
  registerCommand({
    id: "window-tabs.next",
    on: "window",
    areas: ["main"],
    title: "Next window tab",
    keys: ["Ctrl+Alt+PageDown"],
    run: () => w.next(),
  });
  registerCommand({
    id: "window-tabs.previous",
    on: "window",
    areas: ["main"],
    title: "Previous window tab",
    keys: ["Ctrl+Alt+PageUp"],
    run: () => w.previous(),
  });
  registerCommand({
    id: "window-tabs.move-left",
    on: "window",
    areas: ["main"],
    title: "Move the window tab left",
    menus: [{ area: "windowTab", group: "move", order: 40 }],
    run: (_ctx, args) => w.move(-1, windowTabIndex(args)),
  });
  registerCommand({
    id: "window-tabs.move-right",
    on: "window",
    areas: ["main"],
    title: "Move the window tab right",
    menus: [{ area: "windowTab", group: "move", order: 50 }],
    run: (_ctx, args) => w.move(1, windowTabIndex(args)),
  });
  registerCommand({
    id: "window-tabs.to-new-window",
    on: "window",
    areas: ["main"],
    title: "Open the window tab in a new window",
    menus: [{ area: "windowTab", group: "move", order: 60 }],
    enabled: hasOthers,
    run: (_ctx, args) => w.toNewWindow(windowTabIndex(args)),
  });
}
