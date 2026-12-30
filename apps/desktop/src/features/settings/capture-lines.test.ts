import { expect, test } from "bun:test";
import {
  AFTER_EXPLORER_RESTART_MS,
  captureStatusLines,
  describeCaptureKeys,
  numberChoices,
  readAgainAfterRestart,
} from "./capture-lines";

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

test("a snip key changed since File Explorer started says to restart it", () => {
  const giveBack = "Restart File Explorer to give back Win+S and Win+Shift+S.";
  const take = "Restart File Explorer to let Files take Win+Shift+S.";
  // Turned off: Explorer still has Win+S and Win+Shift+S off until it restarts.
  expect(captureStatusLines(RUNNING, { on: false, explorerHas: true })).toEqual(
    [...describeCaptureKeys(RUNNING), giveBack],
  );
  // Said with the keys off too: the S is Explorer's, whatever the keys do.
  const off = { ...RUNNING, keysOn: false, held: [] };
  expect(captureStatusLines(off, { on: false, explorerHas: true })).toEqual([
    "The capture keys are off. The capture commands still work from the palette.",
    giveBack,
  ]);
  // Turned on: the take line once, even when the helper also names Explorer.
  const heldByExplorer = {
    ...RUNNING,
    failed: [{ chord: "Win+Shift+S", holder: "File Explorer" }],
  };
  const lines = captureStatusLines(heldByExplorer, {
    on: true,
    explorerHas: false,
  });
  expect(lines.filter((line) => line === take)).toHaveLength(1);
  // Nothing changed since Explorer started, or a data folder of its own (which never
  // moves the S): nothing to restart for.
  expect(
    captureStatusLines(RUNNING, { on: false, explorerHas: false }),
  ).toEqual(describeCaptureKeys(RUNNING));
  const own = { ...RUNNING, ownFolder: true };
  expect(captureStatusLines(own, { on: false, explorerHas: true })).toEqual(
    describeCaptureKeys(own),
  );
});

test("Settings reads the keys again as the new File Explorer starts", () => {
  const calls: string[] = [];
  readAgainAfterRestart(
    () => calls.push("read"),
    (_read, ms) => calls.push(`later ${ms}`),
  );
  // Now, then once the new Explorer is up and capture mode has taken the keys again.
  expect(calls).toEqual([
    "read",
    ...AFTER_EXPLORER_RESTART_MS.map((ms) => `later ${ms}`),
  ]);
  expect(AFTER_EXPLORER_RESTART_MS.length).toBeGreaterThan(0);
  expect(Math.max(...AFTER_EXPLORER_RESTART_MS)).toBeGreaterThanOrEqual(3_000);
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
