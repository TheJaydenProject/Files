import { expect, test } from "bun:test";
import { createDispatcher, fieldKeepsKey } from "./dispatcher";
import { buildKeymap } from "./keymap";
import type { KeyEventLike } from "./keys";
import type { Area, Command } from "./registry";

function command(id: string, keys: string[], areas: Area[]): Command {
  return { id, on: "window", areas, title: id, keys, run: () => {} };
}

function ev(p: Partial<KeyEventLike>): KeyEventLike {
  return {
    key: "",
    code: "",
    ctrlKey: false,
    altKey: false,
    shiftKey: false,
    metaKey: false,
    isComposing: false,
    ...p,
  };
}

const ctrlShiftQ = ev({
  key: "Q",
  code: "KeyQ",
  ctrlKey: true,
  shiftKey: true,
});
const ctrlK = ev({ key: "k", code: "KeyK", ctrlKey: true });
const v = ev({ key: "v", code: "KeyV" });
const f7 = ev({ key: "F7", code: "F7" });

function setup() {
  const keymap = buildKeymap(
    [
      command("editor.join", ["Ctrl+K V"], ["editor"]),
      command("app.exit", ["Ctrl+Shift+Q"], ["main"]),
    ],
    {},
  );
  const ran: string[] = [];
  let now = 0;
  const dispatcher = createDispatcher(
    keymap,
    (id) => ran.push(id),
    () => now,
  );
  return {
    dispatcher,
    ran,
    at: (ms: number) => {
      now = ms;
    },
  };
}

test("runs a matching chord", () => {
  const { dispatcher, ran } = setup();
  expect(dispatcher.handle(ctrlShiftQ, "main", false)).toBe(true);
  expect(ran).toEqual(["app.exit"]);
});

test("waits for the second chord", () => {
  const { dispatcher, ran } = setup();
  expect(dispatcher.handle(ctrlK, "editor", false)).toBe(true);
  expect(ran).toEqual([]);
  expect(dispatcher.handle(v, "editor", false)).toBe(true);
  expect(ran).toEqual(["editor.join"]);
});

test("a pending chord expires after 1500 ms", () => {
  const { dispatcher, ran, at } = setup();
  at(0);
  dispatcher.handle(ctrlK, "editor", false);
  at(1600);
  dispatcher.handle(v, "editor", false);
  expect(ran).toEqual([]);
});

test("ignores commands without inFields while typing", () => {
  const { dispatcher, ran } = setup();
  expect(dispatcher.handle(ctrlShiftQ, "main", true)).toBe(false);
  expect(ran).toEqual([]);
});

test("a modifier press keeps a pending chord", () => {
  // Reaching for Shift between Ctrl+K and V must not cancel the sequence.
  const { dispatcher, ran } = setup();
  dispatcher.handle(ctrlK, "editor", false);
  expect(
    dispatcher.handle(ev({ key: "Shift", code: "ShiftLeft" }), "editor", false),
  ).toBe(false);
  dispatcher.handle(v, "editor", false);
  expect(ran).toEqual(["editor.join"]);
});

test("no sequence starts while typing in a field", () => {
  // Ctrl+K belongs to the text box; the next V is just a letter.
  const { dispatcher, ran } = setup();
  expect(dispatcher.handle(ctrlK, "editor", true)).toBe(false);
  expect(dispatcher.handle(v, "editor", false)).toBe(false);
  expect(ran).toEqual([]);
});

test("a sequence begun where the field gave up its chord finishes there", () => {
  // The text editor keeps plain letters but not Ctrl chords: Ctrl+K starts the
  // sequence, so the V after it is the sequence's, not a letter for the text.
  const { dispatcher, ran } = setup();
  expect(dispatcher.handle(ctrlK, "editor", false)).toBe(true);
  expect(dispatcher.handle(v, "editor", true)).toBe(true);
  expect(ran).toEqual(["editor.join"]);
  // Without the Ctrl+K, a V in the field stays a letter.
  expect(dispatcher.handle(v, "editor", true)).toBe(false);
  expect(ran).toEqual(["editor.join"]);
});

test("a second chord that completes nothing is swallowed", () => {
  // Ctrl+K then F7 ends the sequence; F7 doesn't also act alone.
  const { dispatcher, ran } = setup();
  dispatcher.handle(ctrlK, "editor", false);
  expect(dispatcher.handle(f7, "editor", false)).toBe(true);
  expect(dispatcher.handle(v, "editor", false)).toBe(false);
  expect(ran).toEqual([]);
});

test("unbound keys are not consumed", () => {
  const { dispatcher } = setup();
  expect(dispatcher.handle(f7, "main", false)).toBe(false);
});

test("a slider keeps only the keys it moves with; a text box keeps them all", () => {
  expect(fieldKeepsKey("slider", ev({ key: "ArrowLeft" }))).toBe(true);
  expect(fieldKeepsKey("slider", ev({ key: "End" }))).toBe(true);
  expect(fieldKeepsKey("slider", ev({ key: "F9", code: "F9" }))).toBe(false);
  expect(
    fieldKeepsKey("slider", ev({ key: "=", code: "Equal", ctrlKey: true })),
  ).toBe(false);
  expect(fieldKeepsKey("text", ev({ key: "F9", code: "F9" }))).toBe(true);
  expect(fieldKeepsKey(null, ev({ key: "ArrowLeft" }))).toBe(false);
});
