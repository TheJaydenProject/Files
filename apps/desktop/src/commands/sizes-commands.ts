import { registerCommand } from "./registry";

/** What the size commands ask of the window. */
export interface SizesControls {
  showsLocalFolder(): boolean;
  /** The row under the cursor is a folder. */
  cursorIsFolder(): boolean;
  /** A size walk this window started is running. */
  isCounting(): boolean;
  isAlwaysOn(): boolean;
  /** Counts the chosen folders, or (all) every folder shown. */
  calculate(all: boolean): void;
  toggleAlwaysOn(): void;
  stop(): void;
  /** The disk-usage view of the pane's folder, or of the cursor's folder row. */
  showUsage(of: "pane" | "row"): void;
}

/**
 * Folder sizes and Disk usage (DESIGN FR-8, Part II "File operations"): Calculate
 * folder sizes (`Shift+Alt+Enter`), of all folders (`Ctrl+Shift+Alt+Enter`), "Always
 * show folder sizes on local disks" (`sizes.always-on`), stop (also Esc, from the
 * pane), and the treemap (`Ctrl+Shift+U`).
 */
export function registerSizesCommands(controls: SizesControls): void {
  const local = () => controls.showsLocalFolder();
  const main = (order: number) => ({
    area: "main" as const,
    group: "sizes",
    order,
  });
  registerCommand({
    id: "sizes.calculate",
    on: "tab",
    areas: ["main"],
    title: "Calculate folder sizes",
    keys: ["Shift+Alt+Enter"],
    menus: [main(50)],
    when: local,
    run: () => controls.calculate(false),
  });
  registerCommand({
    id: "sizes.calculate-all",
    on: "tab",
    areas: ["main"],
    title: "Calculate sizes of all folders",
    keys: ["Ctrl+Shift+Alt+Enter"],
    menus: [main(51)],
    when: local,
    run: () => controls.calculate(true),
  });
  registerCommand({
    id: "sizes.always-on",
    on: "window",
    areas: ["main"],
    title: "Always show folder sizes on local disks",
    menus: [main(52)],
    lit: () => controls.isAlwaysOn(),
    run: () => controls.toggleAlwaysOn(),
  });
  registerCommand({
    id: "sizes.stop",
    on: "window",
    areas: ["main"],
    title: "Stop calculating folder sizes",
    menus: [main(53), { area: "pane", group: "sizes", order: 750 }],
    when: () => controls.isCounting(),
    run: () => controls.stop(),
  });
  registerCommand({
    id: "usage.show",
    on: "tab",
    areas: ["main"],
    title: "Disk usage",
    keys: ["Ctrl+Shift+U"],
    menus: [main(54), { area: "folder", group: "usage", order: 20 }],
    when: local,
    run: () => controls.showUsage("pane"),
  });
  registerCommand({
    id: "usage.show-row",
    on: "tab",
    areas: ["main"],
    title: "Disk usage of this folder",
    menus: [{ area: "row", group: "usage", order: 70 }],
    when: () => local() && controls.cursorIsFolder(),
    run: () => controls.showUsage("row"),
  });
}
