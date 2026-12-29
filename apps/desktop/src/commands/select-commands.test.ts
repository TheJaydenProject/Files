import { beforeEach, expect, test } from "bun:test";
import { createDispatcher } from "./dispatcher";
import { buildKeymap } from "./keymap";
import { formatSequence, type KeyEventLike, parseSequence } from "./keys";
import { getCommand, listCommands, resetRegistryForTests } from "./registry";
import { registerSelectCommands, type SelectControls } from "./select-commands";

beforeEach(() => resetRegistryForTests());

const EVENTS: Record<string, Partial<KeyEventLike>> = {
  Space: { key: " ", code: "Space" },
  "Ctrl+Space": { key: " ", code: "Space", ctrlKey: true },
  "Ctrl+A": { key: "a", code: "KeyA", ctrlKey: true },
  "Ctrl+D": { key: "d", code: "KeyD", ctrlKey: true },
  "Ctrl+Shift+I": { key: "I", code: "KeyI", ctrlKey: true, shiftKey: true },
  "Shift+Down": { key: "ArrowDown", code: "ArrowDown", shiftKey: true },
  "Shift+End": { key: "End", code: "End", shiftKey: true },
  "Ctrl+Up": { key: "ArrowUp", code: "ArrowUp", ctrlKey: true },
  "Ctrl+PageDown": { key: "PageDown", code: "PageDown", ctrlKey: true },
};

/** Real registry, keymap and dispatcher; the pane is a recording fake. */
function setup() {
  const calls: unknown[][] = [];
  const select: SelectControls = {
    moveSelecting: (by, how) => calls.push(["move", by, how]),
    toggle: () => calls.push(["toggle"]),
    all: () => calls.push(["all"]),
    none: () => calls.push(["none"]),
    invert: () => calls.push(["invert"]),
  };
  registerSelectCommands(select);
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

test("the selecting keys reach the pane", () => {
  const { calls, press } = setup();
  for (const keys of Object.keys(EVENTS)) {
    expect(press(keys)).toBe(true);
  }
  expect(calls).toEqual([
    ["toggle"],
    ["toggle"],
    ["all"],
    ["none"],
    ["invert"],
    ["move", "down", "extend"],
    ["move", "end", "extend"],
    ["move", "up", "keep"],
    ["move", "pageDown", "keep"],
  ]);
});

test("Shift and Ctrl go with each key that moves the cursor, Left and Right too", () => {
  setup();
  const keymap = buildKeymap(listCommands(), {});
  expect(keymap.conflicts).toEqual([]);
  for (const modifier of ["Shift", "Ctrl"]) {
    for (const key of [
      "Up",
      "Down",
      "Left",
      "Right",
      "PageUp",
      "PageDown",
      "Home",
      "End",
    ]) {
      const spelled = formatSequence(parseSequence(`${modifier}+${key}`));
      expect(keymap.lookup("main", spelled)).toBeDefined();
    }
  }
});
