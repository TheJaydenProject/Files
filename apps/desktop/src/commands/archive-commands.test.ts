import { beforeEach, expect, test } from "bun:test";
import {
  type ArchiveControls,
  registerArchiveCommands,
} from "./archive-commands";
import { menuEntries } from "./menus";
import { getCommand, listCommands, resetRegistryForTests } from "./registry";

const CTX = { area: "main" as const };
let isInside = false;
const calls: string[] = [];
const controls: ArchiveControls = {
  isInside: () => isInside,
  askPassword: () => calls.push("ask"),
};

beforeEach(() => {
  resetRegistryForTests();
  isInside = false;
  calls.length = 0;
  registerArchiveCommands(controls);
});

const paneItems = () =>
  menuEntries(listCommands(), "pane", CTX, () => []).flatMap((e) =>
    e.kind === "item" ? [e.title] : [],
  );

test("inside an archive, its password can be given again from the pane's menu", async () => {
  expect(paneItems()).toEqual([]);
  isInside = true;
  expect(paneItems()).toEqual(["Archive password…"]);
  await getCommand("archive.password")?.run(CTX);
  expect(calls).toEqual(["ask"]);
});
