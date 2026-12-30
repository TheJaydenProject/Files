import { beforeEach, expect, test } from "bun:test";
import {
  type CaptureControls,
  type CaptureStart,
  registerCaptureCommands,
} from "./capture-commands";
import { menuEntries } from "./menus";
import { getCommand, listCommands, resetRegistryForTests } from "./registry";

const CTX = { area: "main" as const };
const started: CaptureStart[] = [];
const controls: CaptureControls = {
  start: (kind) => started.push(kind),
};

beforeEach(() => {
  resetRegistryForTests();
  started.length = 0;
  registerCaptureCommands(controls);
});

test("the still captures are in the pane menu, in Part II's words", () => {
  const items = menuEntries(listCommands(), "pane", CTX, () => []).flatMap(
    (e) => (e.kind === "item" ? [e.title] : []),
  );
  expect(items).toEqual([
    "Capture the whole screen",
    "Capture the front window",
    "Capture a region",
    "Capture the last region again",
    "Record an MP4",
    "Record the last region again (MP4)",
    "Record 1280x720 here",
  ]);
});

test("each recording asks the helper for its MP4", async () => {
  for (const id of [
    "capture.recordMp4",
    "capture.recordLastRegionMp4",
    "capture.recordHere",
  ]) {
    await getCommand(id)?.run(CTX);
  }
  expect(started).toEqual(["recordMp4", "recordLastRegionMp4", "recordHere"]);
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
