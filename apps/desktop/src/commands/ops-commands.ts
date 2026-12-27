import type { TabTarget } from "./frame-commands";
import { registerCommand } from "./registry";
import { tabTarget } from "./tab-commands";

/** What the file-operation commands ask of the window. */
export interface OpsControls {
  /** Whether the source pane shows a folder new items can go in (This PC isn't one). */
  canMake(): boolean;
  /** Whether a row is under the cursor: the folder isn't empty. */
  hasRow(): boolean;
  newFolder(): void;
  newTextFile(): void;
  /** Asks for a name with its extension, then makes that file (New…). */
  newNamed(): void;
  /** Edits the name of the row under the cursor where it is. */
  rename(): void;
  /** Copies what is selected beside itself, "a - Copy.txt". */
  duplicate(): void;
  /** Deletes what is selected, to the recycle bin or permanently, asking as Part II says. */
  delete(permanently: boolean): void;
  /** Puts what is selected on the clipboard as files, to copy or (`isCut`) move. */
  copy(isCut: boolean): void;
  /** Pastes files or a picture from the clipboard into the source pane's folder. */
  paste(): void;
  /** Puts the picture in the selected file on the clipboard. */
  copyPicture(): void;
  /** Puts the selected paths on the clipboard as text, one per line. */
  copyPaths(): void;
  /** Puts the folder of a tab on the clipboard as text. */
  copyFolderPath(target?: TabTarget): void;
  /** What the clipboard holds, as last asked: the Paste item's wording. */
  clipboardHolds(): "files" | "picture" | "nothing";
  /** Files' own Properties for what is selected. */
  properties(): void;
  /** Windows' Open with dialog for the selected file. */
  openWith(): void;
  /** Undoes the newest operation, or with `onlyRename` the newest rename (DESIGN B-8). */
  undo(onlyRename: boolean): void;
}

/**
 * New, rename and duplicate (DESIGN Part II "file operations"): their keys, their main
 * menu entries and the toolbar slots Part II gives them.
 */
// F2 renames the row under the cursor, in place; Duplicate and Delete act on what is
// selected, which is that row until rows are chosen (Task 3.7).
export function registerOpsCommands(ops: OpsControls): void {
  const main = (order: number) => [
    { area: "main" as const, group: "files", order },
  ];
  registerCommand({
    id: "ops.rename",
    on: "tab",
    areas: ["main"],
    title: "Rename",
    keys: ["F2"],
    menus: main(110),
    bar: 30,
    enabled: () => ops.hasRow(),
    run: () => ops.rename(),
  });
  registerCommand({
    id: "ops.new-folder",
    on: "tab",
    areas: ["main"],
    title: "New Folder",
    keys: ["Ctrl+N", "Ctrl+Shift+N"],
    menus: main(111),
    bar: 40,
    enabled: () => ops.canMake(),
    run: () => ops.newFolder(),
  });
  registerCommand({
    id: "ops.new",
    on: "tab",
    areas: ["main"],
    title: "New…",
    menus: main(112),
    enabled: () => ops.canMake(),
    run: () => ops.newNamed(),
  });
  registerCommand({
    id: "ops.new-text-file",
    on: "tab",
    areas: ["main"],
    title: "New text file",
    menus: main(113),
    enabled: () => ops.canMake(),
    run: () => ops.newTextFile(),
  });
  registerCommand({
    id: "ops.duplicate",
    on: "tab",
    areas: ["main"],
    title: "Duplicate",
    menus: main(114),
    enabled: () => ops.hasRow(),
    run: () => ops.duplicate(),
  });
  // Cut and Copy show only with something to act on; Paste stays, greyed with nothing
  // to paste, and says "Paste picture" for a picture (Part II).
  registerCommand({
    id: "ops.cut",
    on: "tab",
    areas: ["main"],
    title: "Cut",
    keys: ["Ctrl+X"],
    menus: main(105),
    when: () => ops.hasRow(),
    run: () => ops.copy(true),
  });
  registerCommand({
    id: "ops.copy",
    on: "tab",
    areas: ["main"],
    title: "Copy",
    keys: ["Ctrl+C"],
    menus: main(106),
    when: () => ops.hasRow(),
    run: () => ops.copy(false),
  });
  registerCommand({
    id: "ops.paste",
    on: "tab",
    areas: ["main"],
    title: "Paste",
    keys: ["Ctrl+V"],
    menus: main(107),
    menuText: () =>
      ops.clipboardHolds() === "picture" ? "Paste picture" : "Paste",
    enabled: () => ops.canMake() && ops.clipboardHolds() !== "nothing",
    run: () => ops.paste(),
  });
  registerCommand({
    id: "ops.copy-picture",
    on: "tab",
    areas: ["main"],
    title: "Copy the picture",
    keys: ["Ctrl+Alt+C"],
    enabled: () => ops.hasRow(),
    run: () => ops.copyPicture(),
  });
  registerCommand({
    id: "ops.copy-path",
    on: "tab",
    areas: ["main"],
    title: "Copy path",
    keys: ["Ctrl+Shift+C"],
    menus: [{ area: "pane", group: "clipboard", order: 50 }],
    enabled: () => ops.hasRow(),
    run: () => ops.copyPaths(),
  });
  registerCommand({
    id: "tabs.copy-folder-path",
    on: "tab",
    areas: ["main"],
    title: "Copy folder path",
    menus: [{ area: "tab", group: "tab", order: 75 }],
    run: (_ctx, args) => ops.copyFolderPath(tabTarget(args)),
  });
  registerCommand({
    id: "ops.properties",
    on: "tab",
    areas: ["main"],
    title: "Properties",
    keys: ["Alt+Enter"],
    enabled: () => ops.hasRow(),
    run: () => ops.properties(),
  });
  registerCommand({
    id: "ops.open-with",
    on: "tab",
    areas: ["main"],
    title: "Open with…",
    keys: ["Ctrl+Shift+O"],
    enabled: () => ops.hasRow(),
    run: () => ops.openWith(),
  });
  registerCommand({
    id: "ops.delete",
    on: "tab",
    areas: ["main"],
    title: "Delete",
    keys: ["Del"],
    enabled: () => ops.hasRow(),
    run: () => ops.delete(false),
  });
  registerCommand({
    id: "ops.delete-permanently",
    on: "tab",
    areas: ["main"],
    title: "Delete permanently…",
    keys: ["Shift+Del"],
    enabled: () => ops.hasRow(),
    run: () => ops.delete(true),
  });
  registerCommand({
    id: "ops.undo",
    on: "window",
    areas: ["main"],
    title: "Undo",
    keys: ["Ctrl+Z"],
    run: () => ops.undo(false),
  });
  // Part II's main menu has only "Undo rename"; it stays, beside Ctrl+Z undoing anything.
  registerCommand({
    id: "ops.undo-rename",
    on: "window",
    areas: ["main"],
    title: "Undo rename",
    menus: main(115),
    run: () => ops.undo(true),
  });
}
