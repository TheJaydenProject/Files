import { beforeEach, expect, test } from "bun:test";
import {
  type ArchiveControls,
  registerArchiveCommands,
} from "./archive-commands";
import { menuEntries } from "./menus";
import {
  getCommand,
  listCommands,
  type MenuArea,
  resetRegistryForTests,
} from "./registry";

const CTX = { area: "main" as const };
let isInside = false;
let canExtract = false;
let canCompress = false;
let name: string | null = null;
const calls: string[] = [];
const controls: ArchiveControls = {
  isInside: () => isInside,
  askPassword: () => calls.push("ask"),
  canExtract: () => canExtract,
  extract: (to) => calls.push(`extract ${to}`),
  extractTo: () => calls.push("extract to"),
  canCompress: () => canCompress,
  compressAsk: () => calls.push("compress ask"),
  compress: (format) => calls.push(`compress ${format}`),
  compressName: () => name,
};

beforeEach(() => {
  resetRegistryForTests();
  isInside = false;
  canExtract = false;
  canCompress = false;
  name = null;
  calls.length = 0;
  registerArchiveCommands(controls);
});

const items = (area: MenuArea) =>
  menuEntries(listCommands(), area, CTX, () => []).flatMap((e) =>
    e.kind === "item" ? [e.title] : [],
  );

test("inside an archive, its password can be given again from the pane's menu", async () => {
  expect(items("pane")).toEqual([]);
  isInside = true;
  expect(items("pane")).toEqual(["Archive password…"]);
  await getCommand("archive.password")?.run(CTX);
  expect(calls).toEqual(["ask"]);
});

test("Alt+F9 extracts to a folder of its name and Alt+P asks how to compress", async () => {
  expect(getCommand("archive.extract-folder")?.keys).toEqual(["Alt+F9"]);
  expect(getCommand("archive.compress")?.keys).toEqual(["Alt+P"]);
  await getCommand("archive.extract-folder")?.run(CTX);
  await getCommand("archive.compress")?.run(CTX);
  expect(calls).toEqual(["extract ownFolder", "compress ask"]);
});

test("the archive menu extracts three ways, then compresses under the item's name", () => {
  canExtract = true;
  canCompress = true;
  name = "report";
  expect(items("archive")).toEqual([
    "Extract to a folder of its name",
    "Extract here",
    "Extract to…",
    'Compress to "report.zip"',
    'Compress to "report.7z"',
  ]);
  // Nothing to extract: only compressing is offered.
  canExtract = false;
  expect(items("archive")).toEqual([
    'Compress to "report.zip"',
    'Compress to "report.7z"',
  ]);
  // The palette names the one-click twins in words (Part II).
  expect(getCommand("archive.compress-zip")?.title).toBe(
    "Compress to a zip of its name",
  );
  expect(getCommand("archive.compress-7z")?.title).toBe(
    "Compress to a 7z of its name",
  );
});

test("the pane and row menus offer each way to extract, and compressing", () => {
  canExtract = true;
  canCompress = true;
  name = "pack";
  const extract = [
    "Extract here",
    "Extract to a folder of its name",
    "Extract to…",
    "Extract to the other pane",
  ];
  expect(items("pane")).toEqual([...extract, "Compress to zip or 7z…"]);
  expect(items("row")).toEqual([
    ...extract,
    "Compress to zip or 7z…",
    'Compress to "pack.zip"',
    'Compress to "pack.7z"',
  ]);
  // Neither has anything to act on: no archive items at all.
  canExtract = false;
  canCompress = false;
  expect([...items("pane"), ...items("row"), ...items("archive")]).toEqual([]);
});

test("each command extracts or compresses its own way", async () => {
  for (const id of [
    "archive.extract-here",
    "archive.extract-folder",
    "archive.extract-to",
    "archive.extract-other",
    "archive.compress",
    "archive.compress-zip",
    "archive.compress-7z",
  ]) {
    await getCommand(id)?.run(CTX);
  }
  expect(calls).toEqual([
    "extract here",
    "extract ownFolder",
    "extract to",
    "extract otherPane",
    "compress ask",
    "compress zip",
    "compress sevenZ",
  ]);
});
