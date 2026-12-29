import { beforeEach, expect, test } from "bun:test";
import type { GroupBy } from "../bindings";
import { type GroupControls, registerGroupCommands } from "./group-commands";
import { menuEntries } from "./menus";
import { getCommand, listCommands, resetRegistryForTests } from "./registry";

const CTX = { area: "main" as const };
let group: GroupBy | null = "none";
const calls: string[] = [];
const controls: GroupControls = {
  group: () => group,
  setGroup: (by) => {
    group = by;
    calls.push(by);
  },
};

beforeEach(() => {
  resetRegistryForTests();
  group = "none";
  calls.length = 0;
  registerGroupCommands(controls);
});

test("the Group menu: No groups, then a Group by item per groupable column", () => {
  const entries = menuEntries(listCommands(), "group", CTX, () => []);
  expect(entries.map((e) => (e.kind === "item" ? e.title : "|"))).toEqual([
    "No groups",
    "|",
    "Group by name",
    "Group by type",
    "Group by size",
    "Group by date modified",
    "Group by date created",
    "Group by date accessed",
  ]);
  expect(
    entries.flatMap((e) => (e.kind === "item" && e.isOn ? [e.title] : [])),
  ).toEqual(["No groups"]);
});

test("an item groups the pane by its column; No groups goes back", async () => {
  await getCommand("group.by-size")?.run(CTX);
  await getCommand("group.by-modified")?.run(CTX);
  await getCommand("group.none")?.run(CTX);
  expect(calls).toEqual(["size", "modified", "none"]);
});
