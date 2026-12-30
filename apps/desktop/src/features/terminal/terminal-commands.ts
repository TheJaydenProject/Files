import { registerCommand } from "../../commands/registry";

/** What the terminal's commands ask of the panel. */
export interface TerminalControls {
  isShown(): boolean;
  toggle(): void;
  openHere(): void;
  openUnderCursor(): void;
  focusToggle(): void;
  followsPane(): boolean;
  toggleFollowsPane(): void;
  paneFollows(): boolean;
  togglePaneFollows(): void;
}

/**
 * The terminal's commands (Part II "Terminal"): Ctrl+J, the main menu's two items
 * after Disk usage, the pane menu's two, and the palette's focus and follow switches.
 */
export function registerTerminalCommands(controls: TerminalControls): void {
  registerCommand({
    id: "terminal.toggle",
    on: "window",
    areas: ["main"],
    title: "Show or hide the terminal",
    keys: ["Ctrl+J"],
    // Typing in the terminal is typing in a field; Ctrl+J still hides it.
    inFields: true,
    menus: [{ area: "main", group: "tools", order: 63 }],
    lit: () => controls.isShown(),
    run: () => controls.toggle(),
  });
  registerCommand({
    id: "terminal.open-here",
    on: "tab",
    areas: ["main"],
    title: "Open terminal here",
    menus: [
      { area: "main", group: "tools", order: 64 },
      { area: "pane", group: "terminal", order: 770 },
    ],
    run: () => controls.openHere(),
  });
  registerCommand({
    id: "terminal.open-under-cursor",
    on: "tab",
    areas: ["main"],
    title: "Open terminal in folder under cursor",
    menus: [{ area: "pane", group: "terminal", order: 771 }],
    run: () => controls.openUnderCursor(),
  });
  registerCommand({
    id: "terminal.focus",
    on: "window",
    areas: ["main"],
    title: "Focus terminal or list",
    run: () => controls.focusToggle(),
  });
  registerCommand({
    id: "terminal.follows-pane",
    on: "window",
    areas: ["main"],
    title: "Terminal follows pane",
    lit: () => controls.followsPane(),
    run: () => controls.toggleFollowsPane(),
  });
  registerCommand({
    id: "terminal.pane-follows",
    on: "window",
    areas: ["main"],
    title: "Pane follows terminal",
    lit: () => controls.paneFollows(),
    run: () => controls.togglePaneFollows(),
  });
}
