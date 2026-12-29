import { beforeEach, expect, test } from "bun:test";
import { type MarksControls, registerMarksCommands } from "./marks-commands";
import { menuEntries } from "./menus";
import { getCommand, listCommands, resetRegistryForTests } from "./registry";

const CTX = { area: "main" as const };
let showsLocalFolder = true;
const calls: string[] = [];
const controls: MarksControls = {
  showsLocalFolder: () => showsLocalFolder,
  selectMarked: () => calls.push("select"),
};

beforeEach(() => {
  resetRegistryForTests();
  showsLocalFolder = true;
  calls.length = 0;
  registerMarksCommands(controls);
});

test("the pane menu selects the pictures marked in the viewer", async () => {
  const titles = () =>
    menuEntries(listCommands(), "pane", CTX, () => []).flatMap((e) =>
      e.kind === "item" ? [e.title] : [],
    );
  expect(titles()).toEqual(["Select the marked files"]);
  await getCommand("marks.select")?.run(CTX);
  expect(calls).toEqual(["select"]);
  showsLocalFolder = false;
  expect(titles()).toEqual([]);
});
