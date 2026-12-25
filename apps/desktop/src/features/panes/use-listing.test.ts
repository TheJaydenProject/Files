import { expect, test } from "bun:test";
import type {
  ListingDelta_Serialize,
  PaneView_Serialize,
} from "../../bindings";
import { initialPane, type PaneState, paneReducer } from "./use-listing";

const initial = initialPane(String.raw`C:\Users\u`);

function delta(p: Partial<ListingDelta_Serialize>): ListingDelta_Serialize {
  return {
    version: 1,
    generation: 1,
    total: 0,
    rowsInView: 0,
    folders: 0,
    files: 0,
    bytes: 0,
    done: false,
    error: null,
    selectRow: null,
    live: false,
    ...p,
  };
}

function view(p: Partial<PaneView_Serialize>): PaneView_Serialize {
  return {
    address: String.raw`C:\x`,
    canBack: true,
    canForward: false,
    canUp: true,
    selectName: null,
    generation: 1,
    filter: "",
    ...p,
  };
}

test("a view says whether Back and Forward can go", () => {
  const opened = paneReducer(initial, {
    type: "opened",
    view: view({ canBack: true, canForward: false }),
  });
  expect([opened.canBack, opened.canForward]).toEqual([true, false]);
  const forward = paneReducer(opened, {
    type: "opened",
    view: view({ canBack: false, canForward: true }),
  });
  expect([forward.canBack, forward.canForward]).toEqual([false, true]);
});

test("a view says whether Up has somewhere to go", () => {
  const top = paneReducer(initial, {
    type: "opened",
    view: view({ address: "pc://This PC", canUp: false }),
  });
  expect(top.canUp).toBe(false);
  expect(paneReducer(top, { type: "opened", view: view({}) }).canUp).toBe(true);
});

/** A pane showing listing `generation` with `rows` rows. */
function showing(generation: number, rows: number, p: Partial<PaneState> = {}) {
  return {
    ...initial,
    generation,
    delta: delta({ generation, version: generation + 1, rowsInView: rows }),
    ...p,
  };
}

test("a delta clamps the cursor to the rows in view", () => {
  const s = paneReducer(showing(1, 10, { cursor: 9 }), {
    type: "delta",
    delta: delta({ generation: 1, version: 3, rowsInView: 3 }),
  });
  expect(s.cursor).toBe(2);
});

test("error delta shows its message", () => {
  const s = paneReducer(initial, {
    type: "delta",
    delta: delta({
      done: true,
      error: {
        code: "not_found",
        message: "That file or folder doesn't exist.",
        retryable: false,
        adminWouldHelp: false,
      },
    }),
  });
  expect(s.error).toBe("That file or folder doesn't exist.");
});

test("a view sets the address and the filter Rust reports", () => {
  const s = paneReducer(
    { ...initial, filter: "doc", editingPath: true },
    { type: "opened", view: view({ filter: "" }) },
  );
  expect([s.address, s.filter, s.editingPath]).toEqual([
    String.raw`C:\x`,
    "",
    false,
  ]);
});

test("F5 with a filter keeps showing the filter", () => {
  // Rust re-applies the filter to the fresh listing (final review I-1).
  let s = showing(5, 3, { filter: "doc" });
  s = paneReducer(s, {
    type: "opened",
    view: view({ generation: 8, filter: "doc" }),
  });
  s = paneReducer(s, {
    type: "delta",
    delta: delta({ generation: 8, version: 10, rowsInView: 3, done: true }),
  });
  expect(s.filter).toBe("doc");
});

test("a new folder starts at the top even when its deltas come first", () => {
  // A small folder can be read before entry_open answers (final review I-2).
  let s = showing(3, 40, { cursor: 12 });
  s = paneReducer(s, {
    type: "delta",
    delta: delta({ generation: 4, version: 5, rowsInView: 30, done: true }),
  });
  expect(s.cursor).toBe(0);
  s = paneReducer(s, { type: "opened", view: view({ generation: 4 }) });
  expect(s.cursor).toBe(0);
});

test("an older listing's delta is ignored", () => {
  const s = showing(6, 10, { cursor: 3 });
  const after = paneReducer(s, {
    type: "delta",
    delta: delta({ generation: 4, version: 99, rowsInView: 2 }),
  });
  expect(after).toBe(s);
});

test("a step that went nowhere changes nothing", () => {
  // Back with no history answers with the current view.
  const s = showing(5, 10, { cursor: 7, filter: "x" });
  const after = paneReducer(s, {
    type: "opened",
    view: view({ address: s.address, generation: 5, filter: "x" }),
  });
  expect([after.cursor, after.filter, after.delta]).toEqual([7, "x", s.delta]);
});

test("a view arriving after its own listing's delta keeps that delta", () => {
  const early = paneReducer(initial, {
    type: "delta",
    delta: delta({ generation: 5, version: 6, rowsInView: 9, selectRow: 4 }),
  });
  const s = paneReducer(early, {
    type: "opened",
    view: view({ generation: 5, selectName: "b" }),
  });
  expect([s.cursor, s.delta?.version]).toEqual([4, 6]);
});

test("moving is relative and stays within the rows", () => {
  const ten = showing(1, 10, { cursor: 3 });
  expect(paneReducer(ten, { type: "move", by: 2 }).cursor).toBe(5);
  expect(paneReducer(ten, { type: "move", by: -20 }).cursor).toBe(0);
  expect(paneReducer(ten, { type: "move", by: 20 }).cursor).toBe(9);
});

test("a new filter puts the cursor on the first match", () => {
  const s = paneReducer(showing(1, 10, { cursor: 6 }), {
    type: "filter",
    text: "doc",
  });
  expect([s.filter, s.cursor]).toEqual(["doc", 0]);
});

test("the last delta after going up puts the cursor on the folder", () => {
  let s = showing(1, 10, { cursor: 2 });
  s = paneReducer(s, {
    type: "delta",
    delta: delta({ generation: 2, version: 3, rowsInView: 10 }),
  });
  s = paneReducer(s, {
    type: "delta",
    delta: delta({
      generation: 2,
      version: 4,
      rowsInView: 10,
      done: true,
      selectRow: 7,
    }),
  });
  expect(s.cursor).toBe(7);
});

test("a change on disk keeps the cursor on its entry, unless the cursor moved meanwhile", () => {
  const s = showing(1, 10, { cursor: 4 });
  expect(paneReducer(s, { type: "follow", from: 4, row: 5 }).cursor).toBe(5);
  expect(paneReducer(s, { type: "follow", from: 3, row: 5 }).cursor).toBe(4);
  expect(paneReducer(s, { type: "follow", from: 4, row: 40 }).cursor).toBe(9);
});
