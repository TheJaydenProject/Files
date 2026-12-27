import { beforeEach, expect, test } from "bun:test";
import { type OpsControls, registerOpsCommands } from "./ops-commands";
import { type Ctx, getCommand, resetRegistryForTests } from "./registry";

const CTX: Ctx = { area: "main" };
let calls: string[] = [];
let canMake = true;
let hasRow = true;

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
};

beforeEach(() => {
  resetRegistryForTests();
  registerOpsCommands(controls);
  calls = [];
  canMake = true;
  hasRow = true;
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
