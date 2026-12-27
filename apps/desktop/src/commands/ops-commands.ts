import { registerCommand } from "./registry";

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
