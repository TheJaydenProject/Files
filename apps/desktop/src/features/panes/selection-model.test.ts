import { expect, test } from "bun:test";
import {
  FOLLOWING,
  type Selecting,
  selectedCounts,
  selectionReducer,
} from "./selection-model";

const following = (anchor: number): Selecting => ({ anchor, isChosen: false });

test("Shift+Down extends from the anchor", () => {
  const first = selectionReducer(following(2), {
    type: "move",
    how: "extend",
    from: 2,
    to: 3,
  });
  expect(first.ask).toEqual({ kind: "range", from: 2, to: 3 });
  const second = selectionReducer(first.next, {
    type: "move",
    how: "extend",
    from: 3,
    to: 4,
  });
  expect(second.ask).toEqual({ kind: "range", from: 2, to: 4 });
  expect(second.next).toEqual({ anchor: 2, isChosen: true });
});

test("a plain move after choosing makes the cursor's row the selection again", () => {
  const chosen: Selecting = { anchor: 2, isChosen: true };
  const moved = selectionReducer(chosen, {
    type: "move",
    how: "plain",
    from: 2,
    to: 3,
  });
  expect(moved.ask).toEqual({ kind: "followCursor" });
  expect(moved.next).toEqual({ anchor: 3, isChosen: false });
  // Following already, a move asks nothing of Rust.
  const again = selectionReducer(moved.next, {
    type: "move",
    how: "plain",
    from: 3,
    to: 4,
  });
  expect(again.ask).toBeNull();
});

test("Ctrl+movement keeps the row it leaves chosen, asking once", () => {
  const first = selectionReducer(following(2), {
    type: "move",
    how: "keep",
    from: 2,
    to: 3,
  });
  expect(first.ask).toEqual({ kind: "keep", cursor: 2 });
  const second = selectionReducer(first.next, {
    type: "move",
    how: "keep",
    from: 3,
    to: 4,
  });
  expect(second.ask).toBeNull();
  expect(second.next.isChosen).toBe(true);
});

test("Space toggles the cursor's row and anchors a later Shift range there", () => {
  const toggled = selectionReducer(following(0), {
    type: "toggle",
    row: 5,
    cursor: 5,
  });
  expect(toggled.ask).toEqual({ kind: "toggle", row: 5, cursor: 5 });
  const extended = selectionReducer(toggled.next, {
    type: "move",
    how: "extend",
    from: 5,
    to: 7,
  });
  expect(extended.ask).toEqual({ kind: "range", from: 5, to: 7 });
});

test("select all, none and invert ask Rust and count as chosen", () => {
  const cases = [
    [{ type: "all" }, { kind: "all" }],
    [{ type: "clear" }, { kind: "clear" }],
    [
      { type: "invert", cursor: 4 },
      { kind: "invert", cursor: 4 },
    ],
  ] as const;
  for (const [action, ask] of cases) {
    const result = selectionReducer(following(4), action);
    expect(result.ask).toEqual(ask);
    expect(result.next).toEqual({ anchor: 4, isChosen: true });
  }
});

test("a new listing follows the cursor again", () => {
  const reset = selectionReducer(
    { anchor: 9, isChosen: true },
    { type: "reset", cursor: 0 },
  );
  expect(reset).toEqual({ next: FOLLOWING, ask: null });
});

test("a group's header under the cursor counts nothing", () => {
  const header = {
    isDir: false,
    size: null,
    group: { title: "Tiny", count: 3 },
  };
  expect(selectedCounts(false, header, null)).toEqual({
    folders: 0,
    files: 0,
    bytes: 0,
  });
});

test("following, the cursor's row is what the status line counts", () => {
  const file = { isDir: false, size: 4055 };
  expect(selectedCounts(false, file, null)).toEqual({
    folders: 0,
    files: 1,
    bytes: 4055,
  });
  expect(selectedCounts(false, { isDir: true, size: null }, null)).toEqual({
    folders: 1,
    files: 0,
    bytes: 0,
  });
  expect(selectedCounts(false, undefined, null)).toEqual({
    folders: 0,
    files: 0,
    bytes: 0,
  });
  const fromRust = { folders: 2, files: 3, bytes: 10 };
  expect(selectedCounts(true, file, fromRust)).toEqual(fromRust);
  // Chosen, before Rust's counts arrive: nothing yet.
  expect(selectedCounts(true, file, null)).toEqual({
    folders: 0,
    files: 0,
    bytes: 0,
  });
});
