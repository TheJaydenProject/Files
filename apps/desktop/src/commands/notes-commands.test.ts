import { beforeEach, expect, test } from "bun:test";
import { type NotesControls, registerNotesCommands } from "./notes-commands";
import { type Ctx, getCommand, resetRegistryForTests } from "./registry";

const CTX: Ctx = { area: "main" };
let calls: string[] = [];
let hasFinished = false;

const controls: NotesControls = {
  show: () => calls.push("show"),
  clearFinished: () => calls.push("clear"),
  hasFinished: () => hasFinished,
};

beforeEach(() => {
  resetRegistryForTests();
  registerNotesCommands(controls);
  calls = [];
  hasFinished = false;
});

test("Ctrl+Shift+J shows the notifications; clearing waits for a finished one", async () => {
  const show = getCommand("notes.show");
  const clear = getCommand("notes.clear-finished");
  expect([show?.title, show?.keys]).toEqual([
    "Notifications",
    ["Ctrl+Shift+J"],
  ]);
  expect([clear?.title, clear?.keys]).toEqual([
    "Clear finished notifications",
    undefined,
  ]);
  expect(clear?.enabled?.(CTX)).toBe(false);
  hasFinished = true;
  expect(clear?.enabled?.(CTX)).toBe(true);
  await show?.run(CTX);
  await clear?.run(CTX);
  expect(calls).toEqual(["show", "clear"]);
});
