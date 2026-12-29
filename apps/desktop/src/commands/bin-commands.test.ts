import { beforeEach, expect, test } from "bun:test";
import { type BinControls, registerBinCommands } from "./bin-commands";
import { menuEntries } from "./menus";
import {
  getCommand,
  listCommands,
  type MenuArea,
  resetRegistryForTests,
} from "./registry";

const CTX = { area: "main" as const };
let isBin = false;
const calls: string[] = [];
const controls: BinControls = {
  isBin: () => isBin,
  restore: () => calls.push("restore"),
};

beforeEach(() => {
  resetRegistryForTests();
  isBin = false;
  calls.length = 0;
  registerBinCommands(controls);
});

const items = (area: MenuArea) =>
  menuEntries(listCommands(), area, CTX, () => []).flatMap((e) =>
    e.kind === "item" ? [e.title] : [],
  );

test("Restore is in the Recycle Bin's row menu, and only there", async () => {
  expect(items("row")).toEqual([]);
  isBin = true;
  expect(items("row")).toEqual(["Restore"]);
  await getCommand("bin.restore")?.run(CTX);
  expect(calls).toEqual(["restore"]);
});
