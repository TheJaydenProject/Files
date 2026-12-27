import type { TabTarget } from "./frame-commands";
import { registerCommand, unregisterCommand } from "./registry";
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
  /** Copies (F7) or moves (F8) what is selected into the other pane's folder. */
  toOtherPane(mode: "copy" | "move"): void;
  /** Copy to folder… and Move to folder…: asks which folder, then copies or moves. */
  toFolder(mode: "copy" | "move"): void;
  /** What is holding this?: the programs holding what is selected (held.what). */
  showHolders(): void;
  /** What is holding this folder?: the programs holding the folder shown. */
  showFolderHolders(): void;
  /** The pane shows a folder on this PC's own drives: not a network place, not This PC. */
  showsLocalFolder(): boolean;
  /** Admin mode is on: the elevated helper runs (DESIGN §7.4). */
  adminIsOn(): boolean;
  /** Ctrl+Shift+A: admin mode on, through Windows' prompt, or off. */
  toggleAdmin(): void;
  /** The cursor's row is a program Windows can run as administrator. */
  canRunAsAdmin(): boolean;
  /** Run as administrator… (admin.choose): asks, then starts it through its own prompt. */
  runAsAdmin(): void;
  /** Finished jobs… (ops.finished): the history from journal.db. */
  showFinished(): void;
  /** Job details (ops.details): to the running jobs' cards. */
  showJobDetails(): void;
  /** A job is running or waiting, with a card. */
  hasJobs(): boolean;
  /** Files' own menu for the row under the cursor (the ContextMenu key). */
  filesMenu(): void;
  /** The Windows menu for what is selected, at `at` (viewport pixels) or the cursor's row. */
  windowsMenu(at?: { x: number; y: number }): void;
  /** Runs a pinned Windows menu entry on what is selected. */
  runPinned(verb: string, title: string): void;
}

/** A row menu's place for order in group (Part II: the row menu adds to the shared set). */
const row = (group: string, order: number) => ({
  area: "row" as const,
  group,
  order,
});

/** The ids of the pinned Windows menu entries registered now. */
let pinnedIds: string[] = [];

/**
 * The Windows menu entries pinned into the row menu (`[[context_menu.pinned]]`), made
 * anew whenever the settings change.
 */
export function registerPinnedCommands(
  ops: OpsControls,
  pinned: readonly { verb: string; title: string }[],
): void {
  for (const id of pinnedIds) unregisterCommand(id);
  pinnedIds = pinned.map((entry, index) => {
    const id = `shell.pinned.${index}`;
    registerCommand({
      id,
      on: "tab",
      areas: ["main"],
      title: entry.title,
      menus: [row("pinned", 50 + index)],
      run: () => ops.runPinned(entry.verb, entry.title),
    });
    return id;
  });
}

/**
 * New, rename and duplicate (DESIGN Part II "file operations"): their keys, their main
 * menu entries and the toolbar slots Part II gives them.
 */
// F2 renames the row under the cursor, in place; Duplicate and Delete act on what is
// selected, which is that row until rows are chosen (Task 3.7).
export function registerOpsCommands(ops: OpsControls): void {
  const main = (order: number, group = "files") => [
    { area: "main" as const, group, order },
  ];
  // Admin mode toggles in the main menu beside Exit (Part II's grouping); its pill is the
  // toolbar's slot 950, kept when the File buttons are off.
  registerCommand({
    id: "ops.finished",
    on: "window",
    areas: ["main"],
    title: "Finished jobs…",
    menus: main(111),
    run: () => ops.showFinished(),
  });
  registerCommand({
    id: "ops.details",
    on: "window",
    areas: ["main"],
    title: "Job details",
    enabled: () => ops.hasJobs(),
    run: () => ops.showJobDetails(),
  });
  registerCommand({
    id: "admin.toggle",
    on: "tab",
    areas: ["main"],
    title: "Admin mode",
    keys: ["Ctrl+Shift+A"],
    menus: [{ area: "main", group: "exit", order: 19 }],
    bar: 950,
    barKept: true,
    lit: () => ops.adminIsOn(),
    run: () => ops.toggleAdmin(),
  });
  registerCommand({
    id: "admin.run-as",
    on: "tab",
    areas: ["main"],
    title: "Run as administrator…",
    menus: [row("open", 12)],
    when: () => ops.canRunAsAdmin(),
    run: () => ops.runAsAdmin(),
  });
  registerCommand({
    id: "held.what",
    on: "tab",
    areas: ["main"],
    title: "What is holding this?",
    menus: [{ area: "main", group: "held", order: 35 }, row("held", 50)],
    enabled: () => ops.hasRow(),
    run: () => ops.showHolders(),
  });
  // Only local folders: Windows can't say who holds a network folder (Part II).
  registerCommand({
    id: "held.what-folder",
    on: "tab",
    areas: ["main"],
    title: "What is holding this folder?",
    menus: [
      { area: "folder", group: "held", order: 10 },
      { area: "pane", group: "held", order: 90 },
    ],
    enabled: () => ops.showsLocalFolder(),
    run: () => ops.showFolderHolders(),
  });
  // F7 and F8: Norton Commander's keys, deliberately (Part II).
  registerCommand({
    id: "ops.copy-to-other",
    on: "tab",
    areas: ["main"],
    title: "Copy Files",
    keys: ["F7"],
    menus: main(100),
    bar: 10,
    icon: "copy",
    enabled: () => ops.hasRow(),
    run: () => ops.toOtherPane("copy"),
  });
  registerCommand({
    id: "ops.move-to-other",
    on: "tab",
    areas: ["main"],
    title: "Move",
    keys: ["F8"],
    menus: main(101),
    bar: 20,
    icon: "move",
    enabled: () => ops.hasRow(),
    run: () => ops.toOtherPane("move"),
  });
  registerCommand({
    id: "ops.copy-to-folder",
    on: "tab",
    areas: ["main"],
    title: "Copy to folder…",
    menus: main(102),
    enabled: () => ops.hasRow(),
    run: () => ops.toFolder("copy"),
  });
  registerCommand({
    id: "ops.move-to-folder",
    on: "tab",
    areas: ["main"],
    title: "Move to folder…",
    menus: main(103),
    enabled: () => ops.hasRow(),
    run: () => ops.toFolder("move"),
  });
  registerCommand({
    id: "ops.rename",
    on: "tab",
    areas: ["main"],
    title: "Rename",
    keys: ["F2"],
    menus: [...main(104), row("files", 30)],
    bar: 30,
    icon: "rename",
    enabled: () => ops.hasRow(),
    run: () => ops.rename(),
  });
  registerCommand({
    id: "ops.new-folder",
    on: "tab",
    areas: ["main"],
    title: "New Folder",
    keys: ["Ctrl+N", "Ctrl+Shift+N"],
    menus: main(105),
    bar: 40,
    icon: "newFolder",
    enabled: () => ops.canMake(),
    run: () => ops.newFolder(),
  });
  registerCommand({
    id: "ops.new",
    on: "tab",
    areas: ["main"],
    title: "New…",
    menus: main(106),
    enabled: () => ops.canMake(),
    run: () => ops.newNamed(),
  });
  registerCommand({
    id: "ops.new-text-file",
    on: "tab",
    areas: ["main"],
    title: "New text file",
    menus: main(107),
    enabled: () => ops.canMake(),
    run: () => ops.newTextFile(),
  });
  registerCommand({
    id: "ops.duplicate",
    on: "tab",
    areas: ["main"],
    title: "Duplicate",
    menus: [...main(108), row("files", 31)],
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
    menus: [...main(130, "clipboard"), row("clipboard", 20)],
    when: () => ops.hasRow(),
    run: () => ops.copy(true),
  });
  registerCommand({
    id: "ops.copy",
    on: "tab",
    areas: ["main"],
    title: "Copy",
    keys: ["Ctrl+C"],
    menus: [...main(131, "clipboard"), row("clipboard", 21)],
    when: () => ops.hasRow(),
    run: () => ops.copy(false),
  });
  registerCommand({
    id: "ops.paste",
    on: "tab",
    areas: ["main"],
    title: "Paste",
    keys: ["Ctrl+V"],
    menus: main(132, "clipboard"),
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
    menus: [row("clipboard", 23)],
    enabled: () => ops.hasRow(),
    run: () => ops.copyPicture(),
  });
  registerCommand({
    id: "ops.copy-path",
    on: "tab",
    areas: ["main"],
    title: "Copy path",
    keys: ["Ctrl+Shift+C"],
    menus: [
      { area: "pane", group: "clipboard", order: 50 },
      row("clipboard", 22),
    ],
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
    menus: [row("system", 61)],
    bar: 60,
    icon: "properties",
    enabled: () => ops.hasRow(),
    run: () => ops.properties(),
  });
  registerCommand({
    id: "ops.open-with",
    on: "tab",
    areas: ["main"],
    title: "Open with…",
    keys: ["Ctrl+Shift+O"],
    menus: [row("open", 11)],
    enabled: () => ops.hasRow(),
    run: () => ops.openWith(),
  });
  // Part II: the ContextMenu key shows Files' menu, Shift+F10 the Windows menu.
  registerCommand({
    id: "menus.files",
    on: "tab",
    areas: ["main"],
    title: "Files' menu",
    keys: ["ContextMenu"],
    palette: false,
    run: () => ops.filesMenu(),
  });
  registerCommand({
    id: "menus.windows",
    on: "tab",
    areas: ["main"],
    title: "Windows menu…",
    keys: ["Shift+F10"],
    menus: [row("system", 60)],
    enabled: () => ops.hasRow(),
    // From a menu it opens where that menu was.
    run: (_ctx, args) => ops.windowsMenu(pointOf(args)),
  });
  registerCommand({
    id: "ops.delete",
    on: "tab",
    areas: ["main"],
    title: "Delete",
    keys: ["Del"],
    menus: [...main(109), row("delete", 40)],
    bar: 50,
    icon: "delete",
    enabled: () => ops.hasRow(),
    run: () => ops.delete(false),
  });
  registerCommand({
    id: "ops.delete-permanently",
    on: "tab",
    areas: ["main"],
    title: "Delete permanently…",
    keys: ["Shift+Del"],
    menus: [...main(110), row("delete", 41)],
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
    menus: main(140, "rename"),
    run: () => ops.undo(true),
  });
}

/** A point a menu passes as its args ({ x, y } in viewport pixels), if any. */
function pointOf(args: unknown): { x: number; y: number } | undefined {
  if (typeof args !== "object" || args === null) return undefined;
  const { x, y } = args as Record<string, unknown>;
  return typeof x === "number" && typeof y === "number" ? { x, y } : undefined;
}
