import { beforeEach, expect, test } from "bun:test";
import {
  type CaptureControls,
  type CaptureStart,
  registerCaptureCommands,
} from "./capture-commands";
import { menuEntries } from "./menus";
import { type AllControls, registerAllCommands } from "./register-all";
import { getCommand, listCommands, resetRegistryForTests } from "./registry";

const CTX = { area: "main" as const };
const started: CaptureStart[] = [];
const done: string[] = [];
const here = {
  isGif: false,
  isMp4: false,
  hasRecordedGif: false,
  isInCaptures: false,
};
const controls: CaptureControls = {
  start: (kind) => started.push(kind),
  isGifHere: () => here.isGif,
  makeMp4: () => done.push("makeMp4"),
  hasRecordedGif: () => here.hasRecordedGif,
  asMp4Instead: () => done.push("asMp4Instead"),
  isMp4Here: () => here.isMp4,
  trim: () => done.push("trim"),
  makeGif: () => done.push("makeGif"),
  goToCaptures: () => done.push("goToCaptures"),
  isInCaptures: () => here.isInCaptures,
  fileAway: () => done.push("fileAway"),
  chooseFolder: () => done.push("chooseFolder"),
};

beforeEach(() => {
  resetRegistryForTests();
  started.length = 0;
  done.length = 0;
  here.isGif = false;
  here.isMp4 = false;
  here.hasRecordedGif = false;
  here.isInCaptures = false;
  registerCaptureCommands(controls);
});

test("Ctrl+I goes to the Captures", async () => {
  const command = getCommand("capture.goTo");
  expect(command?.title).toBe("Go to Captures");
  expect(command?.keys).toEqual(["Ctrl+I"]);
  await command?.run(CTX);
  expect(done).toEqual(["goToCaptures"]);
});

test("Rename and file away… is the Captures place's, on Shift+F2", async () => {
  const command = getCommand("capture.fileAway");
  expect(command?.keys).toEqual(["Shift+F2"]);
  expect(rowItems()).not.toContain("Rename and file away…");
  here.isInCaptures = true;
  expect(rowItems()).toContain("Rename and file away…");
  await command?.run(CTX);
  expect(done).toEqual(["fileAway"]);
});

const paneItems = () =>
  menuEntries(listCommands(), "pane", CTX, () => []).flatMap((e) =>
    e.kind === "item" ? [{ title: e.title, isEnabled: e.isEnabled }] : [],
  );

const rowItems = () =>
  menuEntries(listCommands(), "row", CTX, () => []).flatMap((e) =>
    e.kind === "item" ? [e.title] : [],
  );

test("an MP4 under the cursor can be trimmed or made a GIF", async () => {
  expect(rowItems()).toEqual([]);
  here.isMp4 = true;
  expect(rowItems()).toEqual([
    "Trim the recording…",
    "Make a GIF of the recording…",
  ]);
  expect(paneItems().map((i) => i.title)).toContain("Trim the recording…");
  await getCommand("capture.trim")?.run(CTX);
  await getCommand("capture.makeGif")?.run(CTX);
  expect(done).toEqual(["trim", "makeGif"]);
});

test("a GIF under the cursor offers its MP4 from the row menu", async () => {
  here.isGif = true;
  expect(rowItems()).toEqual(["Make an MP4 of the recording"]);
  await getCommand("capture.makeGif")?.run(CTX);
  expect(done).toEqual(["makeMp4"]);
});

test("the captures are in the pane menu, in Part II's words and order", () => {
  expect(paneItems().map((i) => i.title)).toEqual([
    "Capture the whole screen",
    "Capture the front window",
    "Capture a region",
    "Capture the last region again",
    "Record an MP4",
    "Record a GIF",
    "Record the last region again (MP4)",
    "Record the last region again (GIF)",
    "Record 1280x720 here",
    "As MP4 instead",
    "Captures folder…",
  ]);
});

test("the capture group stays together in the whole pane menu", () => {
  // Menus sort every item by its order, so a group keeps together only in a range of
  // its own (the in-app check found Show this folder in the other pane in the middle).
  const inert: unknown = new Proxy(() => null, {
    get: () => inert,
    apply: () => null,
  });
  resetRegistryForTests();
  registerAllCommands(inert as AllControls);
  const captureIds = new Set(
    listCommands()
      .filter((c) =>
        c.menus?.some((m) => m.area === "pane" && m.group === "capture"),
      )
      .map((c) => c.id),
  );
  const entries = menuEntries(listCommands(), "pane", CTX, () => []);
  const at = entries.flatMap((e, i) =>
    e.kind === "item" && captureIds.has(e.id) ? [i] : [],
  );
  expect(at.length).toBe(13);
  expect((at.at(-1) ?? 0) - (at[0] ?? 0)).toBe(12);
});

test("all 13 capture commands are in the pane menu's capture group", () => {
  const capture = listCommands().filter((c) =>
    c.menus?.some((m) => m.area === "pane" && m.group === "capture"),
  );
  expect(capture.length).toBe(13);
});

test("Make an MP4 of the GIF shows with a GIF under the cursor", async () => {
  here.isGif = true;
  expect(paneItems().map((i) => i.title)).toContain("Make an MP4 of the GIF");
  await getCommand("capture.gifToMp4")?.run(CTX);
  expect(done).toEqual(["makeMp4"]);
});

test("As MP4 instead waits for a GIF to be recorded", async () => {
  const offered = () => paneItems().find((i) => i.title === "As MP4 instead");
  expect(offered()?.isEnabled).toBe(false);
  here.hasRecordedGif = true;
  expect(offered()?.isEnabled).toBe(true);
  await getCommand("capture.asMp4Instead")?.run(CTX);
  expect(done).toEqual(["asMp4Instead"]);
});

test("each recording asks the helper for its MP4 or GIF", async () => {
  for (const id of [
    "capture.recordMp4",
    "capture.recordGif",
    "capture.recordLastRegionMp4",
    "capture.recordLastRegionGif",
    "capture.recordHere",
  ]) {
    await getCommand(id)?.run(CTX);
  }
  expect(started).toEqual([
    "recordMp4",
    "recordGif",
    "recordLastRegionMp4",
    "recordLastRegionGif",
    "recordHere",
  ]);
});

test("each asks the helper for its capture", async () => {
  for (const id of [
    "capture.screen",
    "capture.window",
    "capture.region",
    "capture.lastRegion",
  ]) {
    await getCommand(id)?.run(CTX);
  }
  expect(started).toEqual(["screen", "window", "region", "lastRegion"]);
});
