import type { FrameControls, TabCommand, TabTarget } from "./frame-commands";
import { registerCommand } from "./registry";

/** A tab menu passes the tab it was opened on; keys pass nothing. */
export function tabTarget(args: unknown): TabTarget | undefined {
  if (typeof args !== "object" || args === null) return undefined;
  const { pane, index } = args as Record<string, unknown>;
  return typeof pane === "number" && typeof index === "number"
    ? { pane, index }
    : undefined;
}

/** A crumb menu passes the pane tab it came from and the crumb's folder. */
function crumbTarget(
  args: unknown,
): { tab: number; place: string } | undefined {
  if (typeof args !== "object" || args === null) return undefined;
  const { tab, place } = args as Record<string, unknown>;
  return typeof tab === "number" && typeof place === "string"
    ? { tab, place }
    : undefined;
}

/**
 * Tabs and panes (DESIGN Part II, "Main window: tabs, panes, views, zoom" and
 * "Menus, area by area": the tab menu, in its order).
 */
export function registerTabCommands(frame: FrameControls): void {
  const tab = (
    id: string,
    title: string,
    keys: string[],
    command: TabCommand,
    menuOrder?: { group: string; order: number },
    paneOrder?: number,
  ) =>
    registerCommand({
      id,
      on: "tab",
      areas: ["main"],
      title,
      keys,
      menus: menuOrder && [
        { area: "tab", ...menuOrder },
        // From the pane menu it acts on the pane's shown tab (Part II's pane menu).
        ...(paneOrder === undefined
          ? []
          : [{ area: "pane" as const, group: "panes", order: paneOrder }]),
      ],
      run: (_ctx, args) => frame.tabs(command, tabTarget(args)),
    });

  tab("tabs.new", "New tab", ["Ctrl+T"], "new");
  tab("tabs.close", "Close the tab", ["Ctrl+W", "Ctrl+F4"], "close", {
    group: "close",
    order: 30,
  });
  tab(
    "tabs.close-others",
    "Close the other tabs",
    ["Ctrl+Shift+D"],
    "closeOthers",
    { group: "close", order: 40 },
    30,
  );
  tab(
    "tabs.close-right",
    "Close the tabs to the right",
    ["Ctrl+Shift+W"],
    "closeRight",
    { group: "close", order: 50 },
  );
  tab("tabs.close-all", "Close all the tabs", [], "closeAll", {
    group: "close",
    order: 60,
  });
  tab("tabs.duplicate", "Duplicate the tab", [], "duplicate", {
    group: "tab",
    order: 70,
  });
  registerCommand({
    id: "tabs.reopen-closed",
    on: "tab",
    areas: ["main"],
    title: "Reopen the closed tab",
    keys: ["Ctrl+Shift+T"],
    menus: [{ area: "tab", group: "tab", order: 80 }],
    enabled: () => frame.canReopenTab(),
    run: () => frame.tabs("reopen"),
  });
  tab(
    "tabs.move-to-other-pane",
    "Move the tab to the other pane",
    [],
    "moveToOtherPane",
    { group: "tab", order: 90 },
    40,
  );
  tab("tabs.next", "Next tab", ["Ctrl+Tab"], "next");
  tab("tabs.previous", "Previous tab", ["Ctrl+Shift+Tab"], "previous");
  // In the tab menu too, beyond Part II's list: each tab drag (B-13) then has a way
  // that needs no dragging (WCAG 2.5.7).
  tab(
    "tabs.move-left",
    "Move the tab left",
    ["Ctrl+Shift+PageUp"],
    "moveLeft",
    { group: "move", order: 100 },
  );
  tab(
    "tabs.move-right",
    "Move the tab right",
    ["Ctrl+Shift+PageDown"],
    "moveRight",
    { group: "move", order: 110 },
  );
  tab(
    "tabs.move-to-new-window",
    "Open the tab in a new window",
    [],
    "moveToNewWindow",
    { group: "move", order: 120 },
  );
  // Nine near-identical rows would crowd the palette; the keys are the point.
  for (let n = 1; n <= 9; n++) {
    registerCommand({
      id: `tabs.jump-${n}`,
      on: "window",
      areas: ["main"],
      title: n === 9 ? "Jump to the last tab" : `Jump to tab ${n}`,
      keys: [`Ctrl+${n}`],
      palette: false,
      run: () => frame.jumpToTab(n),
    });
  }

  registerCommand({
    id: "frame.swap-panes",
    on: "window",
    areas: ["main"],
    title: "Swap the panes",
    keys: ["Ctrl+U"],
    menus: [{ area: "pane", group: "panes", order: 20 }],
    run: () => frame.swapPanes(),
  });
  registerCommand({
    id: "frame.show-in-other",
    on: "window",
    areas: ["main"],
    title: "Show this folder in the other pane",
    menus: [{ area: "pane", group: "panes", order: 10 }],
    run: () => frame.showFolderIn("other"),
  });
  registerCommand({
    id: "frame.show-in-left",
    on: "window",
    areas: ["main"],
    title: "Show this folder in the left pane",
    keys: ["Ctrl+Shift+Left"],
    run: () => frame.showFolderIn("left"),
  });
  registerCommand({
    id: "frame.show-in-right",
    on: "window",
    areas: ["main"],
    title: "Show this folder in the right pane",
    keys: ["Ctrl+Shift+Right"],
    run: () => frame.showFolderIn("right"),
  });

  // The crumb menu (Part II): only a crumb says which folder, so not in the palette.
  const crumb = (
    id: string,
    title: string,
    where: "newTab" | "otherPane",
    order: number,
  ) =>
    registerCommand({
      id,
      on: "tab",
      areas: ["main"],
      title,
      menus: [{ area: "crumb", group: "open", order }],
      palette: false,
      run: (_ctx, args) => {
        const target = crumbTarget(args);
        if (target !== undefined) {
          frame.openPlace(target.place, target.tab, where);
        }
      },
    });
  crumb("frame.crumb.open-new-tab", "Open in new tab", "newTab", 10);
  crumb("frame.crumb.open-other-pane", "Open in other pane", "otherPane", 20);
}
