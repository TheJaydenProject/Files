import { beforeEach, expect, test } from "bun:test";
import {
  type ColumnsControls,
  registerColumnsCommands,
} from "./columns-commands";
import { buildKeymap } from "./keymap";
import { menuEntries } from "./menus";
import {
  getCommand,
  listCommands,
  type MenuArea,
  resetRegistryForTests,
} from "./registry";

const CTX = { area: "main" as const };
let columns: string[] = [];
let isPc = false;
const calls: string[] = [];
const controls: ColumnsControls = {
  columns: () => columns,
  setColumns: (next) => {
    columns = next;
    calls.push(`columns ${next.join(",")}`);
  },
  isPc: () => isPc,
  fit: (id) => calls.push(`fit ${id ?? "all"}`),
  focusHeader: () => calls.push("header"),
};

beforeEach(() => {
  resetRegistryForTests();
  columns = ["name", "size", "type", "modified", "attr"];
  isPc = false;
  calls.length = 0;
  registerColumnsCommands(controls);
});

const entries = (area: MenuArea) =>
  menuEntries(listCommands(), area, CTX, () => []);
const titles = (area: MenuArea) =>
  entries(area).map((e) => (e.kind === "item" ? e.title : "|"));

test("Ctrl++ sizes every column to fit; the header can be reached from the palette", async () => {
  const km = buildKeymap(listCommands(), {});
  expect([km.invalid, km.conflicts]).toEqual([[], []]);
  expect(km.lookup("main", "Ctrl++")).toBe("columns.fit-all");
  await getCommand("columns.fit-all")?.run(CTX);
  await getCommand("columns.go-to-header")?.run(CTX);
  expect(calls).toEqual(["fit all", "header"]);
});

test("the header menu: Columns, then sizing; Size column to fit takes the column clicked", async () => {
  const header = entries("header");
  expect(header[0]).toMatchObject({ title: "Columns", submenu: "columns" });
  expect(titles("header")).toEqual(
    expect.arrayContaining(["Size column to fit", "Size all columns to fit"]),
  );
  await getCommand("columns.fit")?.run(CTX, { column: "type" });
  expect(calls).toEqual(["fit type"]);
});

test("the Columns menu groups a folder's columns by subject and ticks the shown ones", async () => {
  expect(titles("columns")).toEqual([
    "Git",
    "Size",
    "Type",
    "Attr",
    "|",
    "Extension",
    "Path",
    "|",
    "Modified",
    "Created",
    "Accessed",
    "|",
    "Dimensions",
    "|",
    "SHA-256",
    "MD5",
    "SHA-1",
    "CRC32",
    "BLAKE3",
    "SHA-512",
  ]);
  const ticked = entries("columns").flatMap((e) =>
    e.kind === "item" && e.isOn === true ? [e.title] : [],
  );
  expect(ticked).toEqual(["Size", "Type", "Attr", "Modified"]);
  await getCommand("columns.show.dims")?.run(CTX);
  await getCommand("columns.show.attr")?.run(CTX);
  expect(calls).toEqual([
    "columns name,size,type,modified,attr,dims",
    "columns name,size,type,modified,dims",
  ]);
});

test("This PC's columns are fixed: no Columns menu there", () => {
  isPc = true;
  expect(titles("header")).not.toContain("Columns");
  expect(titles("columns")).toEqual([]);
});
