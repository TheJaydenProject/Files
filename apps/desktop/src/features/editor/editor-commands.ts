import { type Command, registerCommand } from "../../commands/registry";
import type { CloseWhich } from "./editor-tabs";

/** What the editor's commands ask of the editor window (and F3 of the main one). */
export interface EditorControls {
  /** Main window, F3: what is chosen in the pane, in the editor. */
  openChosen(): void;
  save(asNew: boolean): void;
  reload(): void;
  insertTime(): void;
  close(which: CloseWhich): void;
  stepTab(step: 1 | -1): void;
  newText(): void;
  open(): void;
  goTo(): void;
  isFollowing(): boolean;
  toggleFollow(): void;
  find(): void;
  findNext(): void;
  findPrevious(): void;
  isWrapped(): boolean;
  toggleWrap(): void;
  hasMinimap(): boolean;
  toggleMinimap(): void;
  openSettings(): void;
  textSize(how: "bigger" | "smaller" | "reset"): void;
}

/**
 * The text editor's commands (DESIGN FR-14, Part II "Text editor window"), in the
 * editor's own key area; F3 "Open in text editor" is the main window's.
 */
export function registerEditorCommands(controls: EditorControls): void {
  type Spec = Omit<Command, "on" | "areas"> & { on?: Command["on"] };
  /** A command for the text being edited. */
  const text = (command: Spec) =>
    registerCommand({ on: "window", areas: ["editor"], ...command });
  /** A command of the whole window: it works in the byte view and the JSON tree too. */
  const add = (command: Spec) =>
    registerCommand({
      on: "window",
      areas: ["editor", "bytes", "jsontree"],
      ...command,
    });

  registerCommand({
    id: "editor.edit",
    on: "tab",
    areas: ["main"],
    title: "Open in text editor",
    keys: ["F3"],
    // Part II puts the terminal's two items and this one after Disk usage.
    menus: [{ area: "main", group: "tools", order: 65 }],
    run: () => controls.openChosen(),
  });

  add({
    id: "editor.save",
    title: "Save",
    keys: ["Ctrl+S"],
    run: () => controls.save(false),
  });
  add({
    id: "editor.save-as",
    title: "Save as…",
    keys: ["Ctrl+Shift+S"],
    run: () => controls.save(true),
  });
  add({
    id: "editor.reload",
    title: "Reload the file",
    keys: ["F5"],
    run: () => controls.reload(),
  });
  text({
    id: "editor.insert-time",
    title: "Insert the time",
    keys: ["F4"],
    run: () => controls.insertTime(),
  });
  add({
    id: "editor.close-tab",
    title: "Close the tab",
    keys: ["Ctrl+W", "Ctrl+F4"],
    run: () => controls.close("this"),
  });
  add({
    id: "editor.close-others",
    title: "Close the other tabs",
    keys: ["Ctrl+Shift+O"],
    run: () => controls.close("others"),
  });
  add({
    id: "editor.close-right",
    title: "Close the tabs to the right",
    keys: ["Ctrl+Shift+W"],
    run: () => controls.close("right"),
  });
  add({
    id: "editor.next-tab",
    title: "Next tab",
    keys: ["Ctrl+Tab", "Ctrl+PageDown"],
    run: () => controls.stepTab(1),
  });
  add({
    id: "editor.previous-tab",
    title: "Previous tab",
    keys: ["Ctrl+Shift+Tab", "Ctrl+PageUp"],
    run: () => controls.stepTab(-1),
  });
  add({
    id: "editor.new",
    title: "New text",
    keys: ["Alt+N"],
    run: () => controls.newText(),
  });
  add({
    id: "editor.open",
    title: "Open…",
    keys: ["Ctrl+O"],
    run: () => controls.open(),
  });
  add({
    id: "editor.go-to",
    title: "Go to (a line, 50% or @byte)…",
    keys: ["Ctrl+G"],
    run: () => controls.goTo(),
  });
  add({
    id: "editor.follow",
    title: "Follow the end",
    keys: ["Alt+F"],
    lit: () => controls.isFollowing(),
    run: () => controls.toggleFollow(),
  });
  text({
    id: "editor.find",
    title: "Find",
    keys: ["Ctrl+F"],
    run: () => controls.find(),
  });
  text({
    id: "editor.find-next",
    title: "Find next",
    keys: ["F3"],
    run: () => controls.findNext(),
  });
  text({
    id: "editor.find-previous",
    title: "Find previous",
    keys: ["Shift+F3"],
    run: () => controls.findPrevious(),
  });
  text({
    id: "editor.wrap",
    title: "Wrap lines",
    short: "Wrap",
    keys: ["Alt+Z"],
    lit: () => controls.isWrapped(),
    run: () => controls.toggleWrap(),
  });
  text({
    id: "editor.minimap",
    title: "Minimap",
    keys: ["Alt+M"],
    lit: () => controls.hasMinimap(),
    run: () => controls.toggleMinimap(),
  });
  add({
    id: "editor.settings",
    title: "Editor settings",
    short: "Settings",
    keys: ["Ctrl+,"],
    run: () => controls.openSettings(),
  });
  text({
    id: "editor.text-bigger",
    title: "Bigger text",
    keys: ["Ctrl+="],
    run: () => controls.textSize("bigger"),
  });
  text({
    id: "editor.text-smaller",
    title: "Smaller text",
    keys: ["Ctrl+-"],
    run: () => controls.textSize("smaller"),
  });
  text({
    id: "editor.text-reset",
    title: "Text at its normal size",
    keys: ["Ctrl+0"],
    run: () => controls.textSize("reset"),
  });
}
