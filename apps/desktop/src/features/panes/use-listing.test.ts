import { expect, test } from "bun:test";
import type { ListingDelta_Serialize } from "../../bindings";
import { initialPane, paneReducer } from "./use-listing";

const initial = initialPane(String.raw`C:\Users\u`);

function delta(p: Partial<ListingDelta_Serialize>): ListingDelta_Serialize {
  return {
    version: 1,
    total: 0,
    rowsInView: 0,
    folders: 0,
    files: 0,
    bytes: 0,
    done: false,
    error: null,
    selectRow: null,
    ...p,
  };
}

test("a delta clamps the cursor to the rows in view", () => {
  const s = paneReducer(
    { ...initial, cursor: 9 },
    { type: "delta", delta: delta({ rowsInView: 3 }) },
  );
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

test("opening a new folder clears filter and error", () => {
  const s = paneReducer(
    { ...initial, filter: "doc", error: "gone", cursor: 4 },
    {
      type: "opened",
      view: {
        address: String.raw`C:\x`,
        canBack: true,
        canForward: false,
        selectName: null,
        version: 3,
      },
    },
  );
  expect([s.address, s.filter, s.error, s.cursor]).toEqual([
    String.raw`C:\x`,
    "",
    null,
    0,
  ]);
});

test("a view arriving after its own listing's delta keeps that delta", () => {
  // Small folders can finish reading before listingOpen's answer arrives.
  const view = {
    address: String.raw`C:\a`,
    canBack: true,
    canForward: false,
    selectName: "b",
    version: 5,
  };
  const early = paneReducer(initial, {
    type: "delta",
    delta: delta({ version: 6, rowsInView: 9, done: true, selectRow: 4 }),
  });
  const s = paneReducer(early, { type: "opened", view });
  expect([s.cursor, s.delta?.version]).toEqual([4, 6]);
});

test("moving is relative and stays within the rows", () => {
  const ten = { ...initial, delta: delta({ rowsInView: 10 }), cursor: 3 };
  expect(paneReducer(ten, { type: "move", by: 2 }).cursor).toBe(5);
  expect(paneReducer(ten, { type: "move", by: -20 }).cursor).toBe(0);
  expect(paneReducer(ten, { type: "move", by: 20 }).cursor).toBe(9);
});

test("a new filter puts the cursor on the first match", () => {
  const s = paneReducer(
    { ...initial, delta: delta({ rowsInView: 10 }), cursor: 6 },
    { type: "filter", text: "doc" },
  );
  expect([s.filter, s.cursor]).toEqual(["doc", 0]);
});

test("the last delta after going up puts the cursor on the folder", () => {
  const s = paneReducer(initial, {
    type: "delta",
    delta: delta({ rowsInView: 10, done: true, selectRow: 7 }),
  });
  expect(s.cursor).toBe(7);
});
