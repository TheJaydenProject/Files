import { beforeEach, expect, test } from "bun:test";
import { buildKeymap } from "./keymap";
import { formatSequence, parseSequence } from "./keys";
import { menuEntries } from "./menus";
import {
  getCommand,
  listCommands,
  type MenuArea,
  resetRegistryForTests,
} from "./registry";
import { registerSizesCommands, type SizesControls } from "./sizes-commands";

const CTX = { area: "main" as const };
let isCounting = false;
let isAlwaysOn = false;
let cursorIsFolder = true;
const calls: string[] = [];
const controls: SizesControls = {
  showsLocalFolder: () => true,
  cursorIsFolder: () => cursorIsFolder,
  isCounting: () => isCounting,
  isAlwaysOn: () => isAlwaysOn,
  calculate: (all) => calls.push(all ? "all" : "chosen"),
  toggleAlwaysOn: () => calls.push("always"),
  stop: () => calls.push("stop"),
  showUsage: (of) => calls.push(`usage ${of}`),
};

beforeEach(() => {
  resetRegistryForTests();
  isCounting = false;
  isAlwaysOn = false;
  cursorIsFolder = true;
  calls.length = 0;
  registerSizesCommands(controls);
});

const titles = (area: MenuArea) =>
  menuEntries(listCommands(), area, CTX, () => []).flatMap((e) =>
    e.kind === "item" ? [e.isOn ? `[x] ${e.title}` : e.title] : [],
  );

test("Part II's size keys run the size commands", async () => {
  const keymap = buildKeymap(listCommands(), {});
  for (const keys of [
    "Shift+Alt+Enter",
    "Ctrl+Shift+Alt+Enter",
    "Ctrl+Shift+U",
  ]) {
    const id = keymap.lookup("main", formatSequence(parseSequence(keys)));
    await getCommand(id ?? "")?.run(CTX);
  }
  expect(calls).toEqual(["chosen", "all", "usage pane"]);
});

test("the main menu holds the size items; Stop shows while a count runs", () => {
  expect(titles("main")).toEqual([
    "Calculate folder sizes",
    "Calculate sizes of all folders",
    "Always show folder sizes on local disks",
    "Disk usage",
  ]);
  isCounting = true;
  isAlwaysOn = true;
  expect(titles("main")).toContain("Stop calculating folder sizes");
  expect(titles("main")).toContain(
    "[x] Always show folder sizes on local disks",
  );
  expect(titles("pane")).toEqual(["Stop calculating folder sizes"]);
});

test("a folder's row and the folder area offer its disk usage", async () => {
  expect(titles("row")).toEqual(["Disk usage of this folder"]);
  expect(titles("folder")).toEqual(["Disk usage"]);
  cursorIsFolder = false;
  expect(titles("row")).toEqual([]);
  await getCommand("usage.show-row")?.run(CTX);
  await getCommand("sizes.always-on")?.run(CTX);
  await getCommand("sizes.stop")?.run(CTX);
  expect(calls).toEqual(["usage row", "always", "stop"]);
});
