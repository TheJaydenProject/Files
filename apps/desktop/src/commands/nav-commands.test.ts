import { beforeEach, expect, test } from "bun:test";
import { createDispatcher } from "./dispatcher";
import { buildKeymap } from "./keymap";
import type { KeyEventLike } from "./keys";
import { type PaneControls, registerNavCommands } from "./nav-commands";
import { getCommand, listCommands, resetRegistryForTests } from "./registry";

beforeEach(() => resetRegistryForTests());

const EVENTS: Record<string, Partial<KeyEventLike>> = {
  Up: { key: "ArrowUp", code: "ArrowUp" },
  Down: { key: "ArrowDown", code: "ArrowDown" },
  Left: { key: "ArrowLeft", code: "ArrowLeft" },
  Right: { key: "ArrowRight", code: "ArrowRight" },
  PageUp: { key: "PageUp", code: "PageUp" },
  PageDown: { key: "PageDown", code: "PageDown" },
  Home: { key: "Home", code: "Home" },
  End: { key: "End", code: "End" },
  Enter: { key: "Enter", code: "Enter" },
  "Ctrl+Enter": { key: "Enter", code: "Enter", ctrlKey: true },
  "Shift+Enter": { key: "Enter", code: "Enter", shiftKey: true },
  "Alt+Left": { key: "ArrowLeft", code: "ArrowLeft", altKey: true },
  "Alt+Right": { key: "ArrowRight", code: "ArrowRight", altKey: true },
  "Alt+Up": { key: "ArrowUp", code: "ArrowUp", altKey: true },
  F5: { key: "F5", code: "F5" },
  F4: { key: "F4", code: "F4" },
  "Ctrl+L": { key: "l", code: "KeyL", ctrlKey: true },
  "Alt+D": { key: "d", code: "KeyD", altKey: true },
  R: { key: "r", code: "KeyR" },
};

/** Real registry, keymap and dispatcher; the pane is a recording fake. */
function setup() {
  const calls: unknown[][] = [];
  const pane: PaneControls = {
    moveCursor: (by) => calls.push(["moveCursor", by]),
    open: () => calls.push(["open"]),
    back: () => calls.push(["back"]),
    forward: () => calls.push(["forward"]),
    up: () => calls.push(["up"]),
    refresh: () => calls.push(["refresh"]),
    editPath: () => calls.push(["editPath"]),
    openElsewhere: (where) => calls.push(["openElsewhere", where]),
  };
  registerNavCommands(pane);
  const dispatcher = createDispatcher(buildKeymap(listCommands(), {}), (id) => {
    void getCommand(id)?.run({ area: "main" });
  });
  const press = (keys: string): boolean =>
    dispatcher.handle(
      {
        key: "",
        code: "",
        ctrlKey: false,
        altKey: false,
        shiftKey: false,
        metaKey: false,
        isComposing: false,
        ...EVENTS[keys],
      },
      "main",
      false,
    );
  return { calls, press };
}

test("keys route to the right pane actions", () => {
  const { calls, press } = setup();
  for (const k of [
    "Down",
    "End",
    "Enter",
    "Alt+Left",
    "Alt+Right",
    "Alt+Up",
    "F5",
    "Ctrl+L",
  ]) {
    press(k);
  }
  expect(calls).toEqual([
    ["moveCursor", "down"],
    ["moveCursor", "end"],
    ["open"],
    ["back"],
    ["forward"],
    ["up"],
    ["refresh"],
    ["editPath"],
  ]);
});

test("the other cursor keys move by row, page and to the start", () => {
  const { calls, press } = setup();
  for (const k of ["Up", "PageUp", "PageDown", "Home"]) press(k);
  expect(calls).toEqual([
    ["moveCursor", "up"],
    ["moveCursor", "pageUp"],
    ["moveCursor", "pageDown"],
    ["moveCursor", "home"],
  ]);
});

test("Left and Right move the cursor across a grid of cells", () => {
  const { calls, press } = setup();
  press("Left");
  press("Right");
  expect(calls).toEqual([
    ["moveCursor", "left"],
    ["moveCursor", "right"],
  ]);
});

test("F4 and Alt+D also edit the path", () => {
  const { calls, press } = setup();
  press("F4");
  press("Alt+D");
  expect(calls).toEqual([["editPath"], ["editPath"]]);
});

test("letters are not commands", () => {
  const { calls, press } = setup();
  expect(press("R")).toBe(false);
  expect(calls).toEqual([]);
});

test("Ctrl+Enter opens in the other pane and Shift+Enter in a new tab", () => {
  const { calls, press } = setup();
  press("Ctrl+Enter");
  press("Shift+Enter");
  expect(calls).toEqual([
    ["openElsewhere", "otherPane"],
    ["openElsewhere", "newTab"],
  ]);
});
