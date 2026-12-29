import { beforeEach, expect, test } from "bun:test";
import type { GroupBy } from "../bindings";
import { type GroupControls, registerGroupCommands } from "./group-commands";
import { menuEntries } from "./menus";
import { getCommand, listCommands, resetRegistryForTests } from "./registry";

const CTX = { area: "main" as const };
let group: GroupBy | null = "none";
let columns: readonly string[] = ["name", "size"];
const calls: string[] = [];
const controls: GroupControls = {
  group: () => group,
  setGroup: (by) => {
    group = by;
    calls.push(by);
  },
  columns: () => columns,
};

beforeEach(() => {
  resetRegistryForTests();
  group = "none";
  columns = ["name", "size"];
  calls.length = 0;
  registerGroupCommands(controls);
});

test("a checksum column's Group by item shows only while the column does", async () => {
  const titles = () =>
    menuEntries(listCommands(), "group", CTX, () => []).flatMap((e) =>
      e.kind === "item" ? [e.title] : [],
    );
  expect(titles().some((t) => t.includes("SHA"))).toBe(false);
  columns = ["name", "sha256", "crc32"];
  expect(titles().slice(-2)).toEqual(["Group by SHA-256", "Group by CRC32"]);
  await getCommand("group.by-sha256")?.run(CTX);
  expect(calls).toEqual(["sha256"]);
});

test("the Git column's Group by item shows only while the column does", async () => {
  const titles = () =>
    menuEntries(listCommands(), "group", CTX, () => []).flatMap((e) =>
      e.kind === "item" ? [e.title] : [],
    );
  expect(titles()).not.toContain("Group by git state");
  columns = ["git", "name"];
  expect(titles()).toContain("Group by git state");
  await getCommand("group.by-git")?.run(CTX);
  expect(calls).toEqual(["git"]);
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
