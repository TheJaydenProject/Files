import { expect, test } from "bun:test";
import { createDispatcher } from "./dispatcher";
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

test("unbound keys are not consumed", () => {
  const { dispatcher } = setup();
  expect(dispatcher.handle(f7, "main", false)).toBe(false);
});
