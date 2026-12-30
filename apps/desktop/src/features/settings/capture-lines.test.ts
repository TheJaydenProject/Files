import { expect, test } from "bun:test";
import { describeCaptureKeys, numberChoices } from "./capture-lines";

test("a drop-down's numbers keep a value set by hand, in order", () => {
  expect(numberChoices([2, 4, 8, 16], 8)).toEqual([2, 4, 8, 16]);
  expect(numberChoices([2, 4, 8, 16], 10)).toEqual([2, 4, 8, 10, 16]);
  expect(numberChoices([10, 15], 0)).toEqual([0, 10, 15]);
});

const RUNNING = {
  running: true,
  ownFolder: false,
  keysOn: true,
  held: ["PrtSc", "Alt+PrtSc", "Ctrl+PrtSc", "Shift+PrtSc", "Ctrl+Shift+PrtSc"],
  failed: [],
  fixes: [],
};

test("every key held says so in one line", () => {
  expect(describeCaptureKeys(RUNNING)).toEqual([
    "Held: PrtSc, Alt+PrtSc, Ctrl+PrtSc, Shift+PrtSc, Ctrl+Shift+PrtSc.",
  ]);
});

test("a key that failed names who holds it, then how to fix it", () => {
  const lines = describeCaptureKeys({
    ...RUNNING,
    held: ["Alt+PrtSc"],
    failed: [
      { chord: "PrtSc", holder: "ShareX" },
      { chord: "Win+Shift+S", holder: null },
    ],
    fixes: [
      "ShareX is running and may hold the PrtSc keys. Turn off its hotkeys, or quit it.",
    ],
  });
  expect(lines).toEqual([
    "Held: Alt+PrtSc.",
    "PrtSc is held by ShareX.",
    "Win+Shift+S is held by another program.",
    "ShareX is running and may hold the PrtSc keys. Turn off its hotkeys, or quit it.",
  ]);
});

test("Win+Shift+S still with File Explorer says to restart it", () => {
  const lines = describeCaptureKeys({
    ...RUNNING,
    failed: [{ chord: "Win+Shift+S", holder: "File Explorer" }],
  });
  expect(lines).toEqual([
    "Held: PrtSc, Alt+PrtSc, Ctrl+PrtSc, Shift+PrtSc, Ctrl+Shift+PrtSc.",
    "Win+Shift+S is held by File Explorer.",
    "Restart File Explorer to let Files take Win+Shift+S.",
  ]);
});

test("capture mode not running says how to start it (Part II's words)", () => {
  expect(describeCaptureKeys({ ...RUNNING, running: false, held: [] })).toEqual(
    [
      "Capture mode is not running. Turn on the keys in Settings, Captures (Files starts it with them), or start files.exe --capture",
    ],
  );
});

test("keys off, or a data folder of its own, leaves the keys alone", () => {
  expect(describeCaptureKeys({ ...RUNNING, keysOn: false, held: [] })).toEqual([
    "The capture keys are off. The capture commands still work from the palette.",
  ]);
  expect(
    describeCaptureKeys({ ...RUNNING, ownFolder: true, held: [] }),
  ).toEqual([
    "This Files keeps a data folder of its own (FILES_HOME), so it leaves the capture keys to your everyday Files.",
  ]);
});
