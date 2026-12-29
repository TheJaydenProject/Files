import { beforeEach, expect, test } from "bun:test";
import {
  type CompareControls,
  registerCompareCommands,
} from "./compare-commands";
import { menuEntries } from "./menus";
import { getCommand, listCommands, resetRegistryForTests } from "./registry";

const CTX = { area: "main" as const };
let canCompare = true;
const opened: string[] = [];
const controls: CompareControls = {
  canCompare: () => canCompare,
  open: (mode) => opened.push(mode),
};

beforeEach(() => {
  resetRegistryForTests();
  canCompare = true;
  opened.length = 0;
  registerCompareCommands(controls);
});

const mainMenu = () =>
  menuEntries(listCommands(), "main", CTX, () => []).flatMap((e) =>
    e.kind === "item" ? [`${e.title}${e.isEnabled ? "" : " (greyed)"}`] : [],
  );

test("compare and sync the two panes from the main menu, greyed when they can't be", async () => {
  expect(mainMenu()).toEqual(["Compare the two panes…", "Sync the two panes…"]);
  await getCommand("compare.panes")?.run(CTX);
  await getCommand("compare.sync")?.run(CTX);
  expect(opened).toEqual(["compare", "sync"]);
  canCompare = false;
  expect(mainMenu()).toEqual([
    "Compare the two panes… (greyed)",
    "Sync the two panes… (greyed)",
  ]);
});
