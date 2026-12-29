import { beforeEach, expect, test } from "bun:test";
import {
  type ChecksumControls,
  registerChecksumCommands,
} from "./checksum-commands";
import { menuEntries } from "./menus";
import {
  getCommand,
  listCommands,
  type MenuArea,
  resetRegistryForTests,
} from "./registry";

const CTX = { area: "main" as const };
let columns: readonly string[] = ["name"];
let isReading = false;
let showsLocalFolder = true;
const calls: string[] = [];
const controls: ChecksumControls = {
  columns: () => columns,
  showsLocalFolder: () => showsLocalFolder,
  hasRow: () => true,
  isReading: () => isReading,
  read: (which, algos) => calls.push(`read ${which} ${algos.join(",")}`),
  stop: () => calls.push("stop"),
  copy: (algo) => calls.push(`copy ${algo ?? "all"}`),
  findDuplicates: () => calls.push("duplicates"),
};

beforeEach(() => {
  resetRegistryForTests();
  columns = ["name"];
  isReading = false;
  showsLocalFolder = true;
  calls.length = 0;
  registerChecksumCommands(controls);
});

const titles = (area: MenuArea) =>
  menuEntries(listCommands(), area, CTX, () => []).flatMap((e) =>
    e.kind === "item" ? [e.title] : [],
  );

test("the row menu copies the checksums, and each shown checksum column's own", () => {
  expect(titles("row")).toEqual(["Copy the checksums"]);
  columns = ["name", "md5", "sha256"];
  expect(titles("row")).toEqual([
    "Copy SHA-256",
    "Copy MD5",
    "Copy the checksums",
  ]);
});

test("reading starts on demand while a checksum column shows, and can be stopped", () => {
  expect(titles("header")).toEqual([]);
  columns = ["name", "crc32"];
  expect(titles("header")).toEqual([
    "Read the checksums",
    "Check the files against their checksums",
  ]);
  expect(titles("pane")).not.toContain("Stop reading the checksums");
  isReading = true;
  expect(titles("pane")).toContain("Stop reading the checksums");
});

test("Find duplicates looks in folders on this PC's drives", () => {
  expect(titles("pane")).toContain("Find duplicates…");
  showsLocalFolder = false;
  expect(titles("pane")).not.toContain("Find duplicates…");
});

test("the commands reach the controls", async () => {
  columns = ["name", "blake3"];
  for (const id of [
    "checksums.first",
    "checksums.check",
    "checksums.stop",
    "checksums.copy.blake3",
    "checksums.copy",
    "index.duplicates",
  ]) {
    await getCommand(id)?.run(CTX);
  }
  expect(calls).toEqual([
    "read notRead blake3",
    "read kept blake3",
    "stop",
    "copy blake3",
    "copy all",
    "duplicates",
  ]);
});

test("reading reads just the checksum columns shown, in Part II's order", async () => {
  columns = ["name", "md5", "size", "sha256"];
  await getCommand("checksums.first")?.run(CTX);
  expect(calls).toEqual(["read notRead sha256,md5"]);
});
