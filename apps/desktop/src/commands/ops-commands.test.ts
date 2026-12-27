import { beforeEach, expect, test } from "bun:test";
import { menuEntries } from "./menus";
import { registerNavCommands } from "./nav-commands";
import {
  type OpsControls,
  registerOpsCommands,
  registerPinnedCommands,
} from "./ops-commands";
import {
  type Ctx,
  getCommand,
  listCommands,
  resetRegistryForTests,
} from "./registry";

const CTX: Ctx = { area: "main" };
let calls: string[] = [];
let canMake = true;
let hasRow = true;
let holds: "files" | "picture" | "nothing" = "nothing";
let isLocal = true;
let adminOn = false;
let isProgram = false;
let hasJobs = false;

const controls: OpsControls = {
  canMake: () => canMake,
  hasRow: () => hasRow,
  newFolder: () => calls.push("newFolder"),
  newTextFile: () => calls.push("newTextFile"),
  newNamed: () => calls.push("newNamed"),
  rename: () => calls.push("rename"),
  duplicate: () => calls.push("duplicate"),
  undo: (onlyRename) => calls.push(onlyRename ? "undoRename" : "undo"),
  delete: (permanently) =>
    calls.push(permanently ? "deletePermanently" : "delete"),
  copy: (isCut) => calls.push(isCut ? "cut" : "copy"),
  paste: () => calls.push("paste"),
  copyPicture: () => calls.push("copyPicture"),
  copyPaths: () => calls.push("copyPaths"),
  copyFolderPath: (target) =>
    calls.push(`copyFolderPath ${target?.pane}:${target?.index}`),
  clipboardHolds: () => holds,
  properties: () => calls.push("properties"),
  openWith: () => calls.push("openWith"),
  filesMenu: () => calls.push("filesMenu"),
  windowsMenu: () => calls.push("windowsMenu"),
  runPinned: (verb) => calls.push(`pinned ${verb}`),
  toOtherPane: (mode) => calls.push(`other ${mode}`),
  toFolder: (mode) => calls.push(`folder ${mode}`),
  showHolders: () => calls.push("holders"),
  showFolderHolders: () => calls.push("folderHolders"),
  showsLocalFolder: () => isLocal,
  adminIsOn: () => adminOn,
  toggleAdmin: () => calls.push("toggleAdmin"),
  canRunAsAdmin: () => isProgram,
  runAsAdmin: () => calls.push("runAsAdmin"),
  showFinished: () => calls.push("finished"),
  showJobDetails: () => calls.push("details"),
  hasJobs: () => hasJobs,
};

beforeEach(() => {
  resetRegistryForTests();
  registerOpsCommands(controls);
  calls = [];
  canMake = true;
  hasRow = true;
  holds = "nothing";
  isLocal = true;
  adminOn = false;
  isProgram = false;
  hasJobs = false;
});

const command = (id: string) => {
  const found = getCommand(id);
  if (found === undefined) throw new Error(`${id} isn't registered`);
  return found;
};

test("the keys Part II gives new folder and rename", () => {
  expect(command("ops.new-folder").keys).toEqual(["Ctrl+N", "Ctrl+Shift+N"]);
  expect(command("ops.rename").keys).toEqual(["F2"]);
});

test("each is in the main menu under Part II's words", () => {
  const titles = [
    "ops.rename",
    "ops.new-folder",
    "ops.new",
    "ops.new-text-file",
    "ops.duplicate",
  ].map((id) => {
    const c = command(id);
    expect(c.menus?.some((m) => m.area === "main")).toBe(true);
    return c.title;
  });
  expect(titles).toEqual([
    "Rename",
    "New Folder",
    "New…",
    "New text file",
    "Duplicate",
  ]);
});

test("new items are greyed where nothing can be made, rows without a row", () => {
  canMake = false;
  for (const id of ["ops.new-folder", "ops.new", "ops.new-text-file"]) {
    expect(command(id).enabled?.(CTX)).toBe(false);
  }
  hasRow = false;
  for (const id of ["ops.rename", "ops.duplicate"]) {
    expect(command(id).enabled?.(CTX)).toBe(false);
  }
});

test("each runs its own control", async () => {
  for (const id of [
    "ops.new-folder",
    "ops.new-text-file",
    "ops.new",
    "ops.rename",
    "ops.duplicate",
  ]) {
    await command(id).run(CTX);
  }
  expect(calls).toEqual([
    "newFolder",
    "newTextFile",
    "newNamed",
    "rename",
    "duplicate",
  ]);
});

test("Ctrl+Z undoes the newest operation, and Undo rename stays in the main menu", async () => {
  expect(command("ops.undo").keys).toEqual(["Ctrl+Z"]);
  const undoRename = command("ops.undo-rename");
  expect(undoRename.title).toBe("Undo rename");
  expect(undoRename.menus?.some((m) => m.area === "main")).toBe(true);
  await command("ops.undo").run(CTX);
  await undoRename.run(CTX);
  expect(calls).toEqual(["undo", "undoRename"]);
});

test("Del deletes to the bin and Shift+Del permanently, after asking", async () => {
  expect(command("ops.delete").keys).toEqual(["Del"]);
  expect(command("ops.delete").title).toBe("Delete");
  expect(command("ops.delete-permanently").keys).toEqual(["Shift+Del"]);
  expect(command("ops.delete-permanently").title).toBe("Delete permanently…");
  await command("ops.delete").run(CTX);
  await command("ops.delete-permanently").run(CTX);
  expect(calls).toEqual(["delete", "deletePermanently"]);
  hasRow = false;
  expect(command("ops.delete").enabled?.(CTX)).toBe(false);
});

test("the clipboard keys Part II gives", async () => {
  expect(command("ops.copy").keys).toEqual(["Ctrl+C"]);
  expect(command("ops.cut").keys).toEqual(["Ctrl+X"]);
  expect(command("ops.paste").keys).toEqual(["Ctrl+V"]);
  expect(command("ops.copy-picture").keys).toEqual(["Ctrl+Alt+C"]);
  expect(command("ops.copy-path").keys).toEqual(["Ctrl+Shift+C"]);
  for (const id of [
    "ops.copy",
    "ops.cut",
    "ops.paste",
    "ops.copy-picture",
    "ops.copy-path",
  ]) {
    await command(id).run(CTX);
  }
  expect(calls).toEqual(["copy", "cut", "paste", "copyPicture", "copyPaths"]);
});

test("Paste says Paste picture for a picture, and is greyed with nothing to paste", () => {
  const paste = command("ops.paste");
  expect(paste.menus?.some((m) => m.area === "main")).toBe(true);
  holds = "picture";
  expect([paste.menuText?.(CTX), paste.enabled?.(CTX)]).toEqual([
    "Paste picture",
    true,
  ]);
  holds = "files";
  expect([paste.menuText?.(CTX), paste.enabled?.(CTX)]).toEqual([
    "Paste",
    true,
  ]);
  holds = "nothing";
  expect(paste.enabled?.(CTX)).toBe(false);
  holds = "files";
  canMake = false;
  expect(paste.enabled?.(CTX)).toBe(false);
});

test("Cut and Copy show with something to act on; the two path copies have their menus", async () => {
  expect(command("ops.copy").menus?.some((m) => m.area === "main")).toBe(true);
  hasRow = false;
  expect([
    command("ops.copy").when?.(CTX),
    command("ops.cut").when?.(CTX),
  ]).toEqual([false, false]);
  expect(command("ops.copy-path").menus?.some((m) => m.area === "pane")).toBe(
    true,
  );
  const folderPath = command("tabs.copy-folder-path");
  expect(folderPath.title).toBe("Copy folder path");
  expect(folderPath.menus?.some((m) => m.area === "tab")).toBe(true);
  await folderPath.run(CTX, { pane: 1, index: 2 });
  expect(calls).toEqual(["copyFolderPath 1:2"]);
});

test("Alt+Enter shows Properties and Ctrl+Shift+O Open with", async () => {
  expect(command("ops.properties").keys).toEqual(["Alt+Enter"]);
  expect(command("ops.properties").title).toBe("Properties");
  expect(command("ops.open-with").keys).toEqual(["Ctrl+Shift+O"]);
  expect(command("ops.open-with").title).toBe("Open with…");
  await command("ops.properties").run(CTX);
  await command("ops.open-with").run(CTX);
  expect(calls).toEqual(["properties", "openWith"]);
});

test("ContextMenu opens Files' menu and Shift+F10 the Windows menu", async () => {
  expect(command("menus.files").keys).toEqual(["ContextMenu"]);
  expect(command("menus.windows").keys).toEqual(["Shift+F10"]);
  expect(command("menus.windows").title).toBe("Windows menu…");
  await command("menus.files").run(CTX);
  await command("menus.windows").run(CTX);
  expect(calls).toEqual(["filesMenu", "windowsMenu"]);
});

test("a row's menu holds the shared commands, in their groups", () => {
  const inert = new Proxy({}, { get: () => () => null });
  registerNavCommands(inert as Parameters<typeof registerNavCommands>[0]);
  const row = menuEntries(listCommands(), "row", CTX, () => []).map((e) =>
    e.kind === "item" ? e.title : "—",
  );
  expect(row).toEqual([
    "Open",
    "Open with…",
    "—",
    "Cut",
    "Copy",
    "Copy path",
    "Copy the picture",
    "—",
    "Rename",
    "Duplicate",
    "—",
    "Delete",
    "Delete permanently…",
    "—",
    "What is holding this?",
    "—",
    "Windows menu…",
    "Properties",
  ]);
});

test("pinned Windows menu entries join the row menu, and a new list replaces the old", async () => {
  registerPinnedCommands(controls, [
    { verb: "scan", title: "Scan with Defender" },
    { verb: "edit", title: "Edit" },
  ]);
  const titles = () =>
    menuEntries(listCommands(), "row", CTX, () => [])
      .filter((e) => e.kind === "item" && e.id.startsWith("shell.pinned."))
      .map((e) => (e.kind === "item" ? e.title : ""));
  expect(titles()).toEqual(["Scan with Defender", "Edit"]);
  await command("shell.pinned.0").run(CTX);
  expect(calls).toEqual(["pinned scan"]);
  registerPinnedCommands(controls, [{ verb: "edit", title: "Edit" }]);
  expect(titles()).toEqual(["Edit"]);
});

test("F7 copies and F8 moves to the other pane; Copy and Move to folder ask where", async () => {
  expect([
    command("ops.copy-to-other").keys,
    command("ops.copy-to-other").title,
  ]).toEqual([["F7"], "Copy Files"]);
  expect([
    command("ops.move-to-other").keys,
    command("ops.move-to-other").title,
  ]).toEqual([["F8"], "Move"]);
  expect(command("ops.copy-to-folder").title).toBe("Copy to folder…");
  expect(command("ops.move-to-folder").title).toBe("Move to folder…");
  for (const id of [
    "ops.copy-to-other",
    "ops.move-to-other",
    "ops.copy-to-folder",
    "ops.move-to-folder",
  ]) {
    await command(id).run(CTX);
  }
  expect(calls).toEqual([
    "other copy",
    "other move",
    "folder copy",
    "folder move",
  ]);
});

test("What is holding this? asks about the selection; the folder's, about the folder shown", async () => {
  expect(command("held.what").title).toBe("What is holding this?");
  expect(command("held.what-folder").title).toBe(
    "What is holding this folder?",
  );
  const areas = (id: string) => command(id).menus?.map((m) => m.area);
  expect(areas("held.what")).toEqual(["main", "row"]);
  // The folder area is the pane's: its menu is what a right-click on the pane opens.
  expect(areas("held.what-folder")).toEqual(["folder", "pane"]);
  await command("held.what").run(CTX);
  await command("held.what-folder").run(CTX);
  expect(calls).toEqual(["holders", "folderHolders"]);
  hasRow = false;
  isLocal = false;
  expect(command("held.what").enabled?.(CTX)).toBe(false);
  expect(command("held.what-folder").enabled?.(CTX)).toBe(false);
});

test("Ctrl+Shift+A turns admin mode on or off; Run as administrator… shows on programs", async () => {
  const admin = command("admin.toggle");
  expect([admin.title, admin.keys, admin.bar, admin.barKept]).toEqual([
    "Admin mode",
    ["Ctrl+Shift+A"],
    950,
    true,
  ]);
  expect(admin.lit?.(CTX)).toBe(false);
  adminOn = true;
  expect(admin.lit?.(CTX)).toBe(true);
  const runAs = command("admin.run-as");
  expect(runAs.title).toBe("Run as administrator…");
  expect(runAs.when?.(CTX)).toBe(false);
  isProgram = true;
  expect(runAs.when?.(CTX)).toBe(true);
  await admin.run(CTX);
  await runAs.run(CTX);
  expect(calls).toEqual(["toggleAdmin", "runAsAdmin"]);
});

test("Finished jobs… opens the history; Job details reaches the running jobs' cards", async () => {
  const finished = command("ops.finished");
  expect(finished.title).toBe("Finished jobs…");
  expect(finished.menus?.map((m) => m.area)).toEqual(["main"]);
  const details = command("ops.details");
  expect(details.title).toBe("Job details");
  expect(details.enabled?.(CTX)).toBe(false);
  hasJobs = true;
  expect(details.enabled?.(CTX)).toBe(true);
  await finished.run(CTX);
  await details.run(CTX);
  expect(calls).toEqual(["finished", "details"]);
});
