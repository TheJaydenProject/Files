import { expect, test } from "bun:test";
import {
  decodeOutput,
  exitNote,
  inputGate,
  panelHeight,
  sizeAfterWheel,
  TERMINAL_SIZE,
} from "./terminal-model";

test("Ctrl+wheel changes the text a pixel a notch, within its range", () => {
  expect(TERMINAL_SIZE.normal).toBe(14);
  expect(sizeAfterWheel(14, -100)).toBe(15);
  expect(sizeAfterWheel(14, 100)).toBe(13);
  expect(sizeAfterWheel(14, 0)).toBe(14);
  expect(sizeAfterWheel(TERMINAL_SIZE.max, -1)).toBe(TERMINAL_SIZE.max);
  expect(sizeAfterWheel(TERMINAL_SIZE.min, 1)).toBe(TERMINAL_SIZE.min);
});

test("what the shell printed arrives as base64 bytes", () => {
  expect([...decodeOutput("aGk=")]).toEqual([104, 105]);
  expect([...decodeOutput("")]).toEqual([]);
});

test("a shell that ended says so, with its code when it failed", () => {
  expect(exitNote(0)).toBe("The shell ended.");
  expect(exitNote(null)).toBe("The shell ended.");
  expect(exitNote(1)).toBe("The shell ended (exit code 1).");
});

test("what the terminal sends before the shell has its id waits, then goes in order", () => {
  const sent: string[] = [];
  const gate = inputGate((id, data) => sent.push(`${id}:${data}`));
  // The console asks where the cursor is before terminal_open returns: the answer waits.
  gate.type("\x1b[1;1R");
  gate.type("a");
  expect(sent).toEqual([]);
  gate.open(7);
  expect(sent).toEqual(["7:\x1b[1;1Ra"]);
  gate.type("b");
  expect(sent).toEqual(["7:\x1b[1;1Ra", "7:b"]);
});

test("the panel keeps room for the panes above it", () => {
  expect(panelHeight(300, 900)).toBe(300);
  expect(panelHeight(20, 900)).toBe(80);
  expect(panelHeight(850, 900)).toBe(740);
});
