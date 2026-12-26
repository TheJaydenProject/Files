import { expect, test } from "bun:test";
import { createClickGuard, dropTarget, type TabStripRect } from "./tab-drag";

/** A click guard whose end-of-task callbacks run when the test says the task ended. */
function guardWithTasks() {
  const pending: (() => void)[] = [];
  const guard = createClickGuard((fn) => pending.push(fn));
  const endTask = () => {
    for (const fn of pending.splice(0)) fn();
  };
  return { guard, endTask };
}

test("the click a drag ends with is ignored, and only that one", () => {
  const { guard, endTask } = guardWithTasks();
  guard.arm();
  expect(guard.takes()).toBe(true);
  expect(guard.takes()).toBe(false);
  endTask();
  expect(guard.takes()).toBe(false);
});

// Final review M-13: a tab dropped on the other pane leaves its strip before the click
// comes, so that click never arrives; the next real click must still count.
test("a drag whose click never comes doesn't swallow the next click", () => {
  const { guard, endTask } = guardWithTasks();
  guard.arm();
  endTask();
  expect(guard.takes()).toBe(false);
});

/** Two strips side by side, each with three 100 px tabs, 32 px tall. */
const left: TabStripRect = {
  pane: 0,
  left: 0,
  top: 40,
  right: 600,
  bottom: 72,
  tabs: [
    { left: 0, right: 100 },
    { left: 100, right: 200 },
    { left: 200, right: 300 },
  ],
};
const right: TabStripRect = {
  pane: 1,
  left: 700,
  top: 40,
  right: 1300,
  bottom: 72,
  tabs: [
    { left: 700, right: 800 },
    { left: 800, right: 900 },
  ],
};
const strips = [left, right];

test("drop between tabs gives the right index", () => {
  expect(dropTarget({ x: 120, y: 56 }, strips)).toEqual({ pane: 0, index: 1 });
  expect(dropTarget({ x: 260, y: 56 }, strips)).toEqual({ pane: 0, index: 3 });
  expect(dropTarget({ x: 10, y: 56 }, strips)).toEqual({ pane: 0, index: 0 });
  // Past the last tab, in the strip's empty end: after the last tab.
  expect(dropTarget({ x: 500, y: 56 }, strips)).toEqual({ pane: 0, index: 3 });
});

test("drop on the other pane's strip moves panes", () => {
  expect(dropTarget({ x: 860, y: 50 }, strips)).toEqual({ pane: 1, index: 2 });
});

test("41 px outside gives tear-off", () => {
  expect(dropTarget({ x: 150, y: 72 + 41 }, strips)).toBe("tear-off");
  expect(dropTarget({ x: 150, y: 72 + 40 }, strips)).toEqual({
    pane: 0,
    index: 1,
  });
});

test("near a strip, the nearer one wins", () => {
  expect(dropTarget({ x: 680, y: 56 }, strips)).toEqual({ pane: 1, index: 0 });
  expect(dropTarget({ x: 620, y: 56 }, strips)).toEqual({ pane: 0, index: 3 });
});

test("with no strips measured, a drop tears off", () => {
  expect(dropTarget({ x: 0, y: 0 }, [])).toBe("tear-off");
});
