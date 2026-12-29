import { expect, test } from "bun:test";
import type { CompareRow, SyncAction, SyncEntry } from "../../bindings";
import {
  actionText,
  countsText,
  leftAloneText,
  pairProblem,
  planText,
  replaceForGoodQuestion,
  shownRows,
  sideText,
  stateWord,
} from "./compare-model";

const now = Date.UTC(2026, 11, 23, 12, 0);

function entry(path: string, size: number, isDir = false): SyncEntry {
  return { path, isDir, size, modifiedMs: now - 3_600_000 };
}

function row(path: string, state: CompareRow["state"]): CompareRow {
  const side = entry(path, 10);
  return {
    path,
    state,
    left: state === "rightOnly" ? null : side,
    right: state === "leftOnly" ? null : side,
    itemsInside: 0,
    bytesInside: 0,
  };
}

function action(path: string, more: Partial<SyncAction> = {}): SyncAction {
  return {
    path,
    toRight: true,
    isDir: false,
    replaces: false,
    items: 1,
    bytes: 2048,
    fromSeen: null,
    toSeen: null,
    ...more,
  };
}

const BOTH_HAVE_BINS = { left: null, right: null };
const USB_ON_THE_RIGHT = {
  left: null,
  right: "only fixed drives have a recycle bin",
};

test("each state reads as words", () => {
  expect(stateWord("leftOnly")).toBe("Only on the left");
  expect(stateWord("rightNewer")).toBe("Newer on the right");
  expect(stateWord("different")).toBe("Different, same date");
  expect(stateWord("conflict")).toBe("Changed on both sides");
});

test("identical items show only when asked", () => {
  const rows = [row("a", "same"), row("b", "leftOnly"), row("c", "conflict")];
  expect(shownRows(rows, false).map((r) => r.path)).toEqual(["b", "c"]);
  expect(shownRows(rows, true)).toHaveLength(3);
});

test("the counts say how the folders stand, in a fixed order", () => {
  expect(
    countsText([
      row("a", "same"),
      row("b", "leftOnly"),
      row("c", "leftOnly"),
      row("d", "rightNewer"),
      row("e", "conflict"),
    ]),
  ).toBe(
    "2 only on the left · 1 newer on the right · 1 changed on both sides · 1 the same",
  );
  expect(countsText([row("a", "same")])).toBe("1 the same: the folders agree");
  expect(countsText([])).toBe("Both folders are empty.");
});

test("a side's detail: a folder, or a file's size and date; nothing when absent", () => {
  expect(sideText(entry("x", 2048), now, "UTC")).toBe("2.00 KB · Today 11:00");
  expect(sideText(entry("d", 0, true), now, "UTC")).toBe("Folder");
  expect(sideText(null, now, "UTC")).toBe("");
});

test("the plan says what a sync copies, which way, and what it replaces", () => {
  const copies = [
    action("new.txt"),
    action("old.txt", { replaces: true, bytes: 1024 }),
    action("pack", { isDir: true, items: 4, bytes: 4096 }),
  ];
  expect(planText(copies, "leftToRight")).toBe(
    "Copies 6 items (7.00 KB) to the right, replacing 1 older file there. Undo puts it all back.",
  );
  expect(
    planText([action("a"), action("b", { toRight: false, items: 2 })], "both"),
  ).toBe(
    "Copies 1 item to the right and 2 items to the left (4.00 KB). Undo puts it all back.",
  );
  expect(planText([], "rightToLeft")).toBe(
    "Nothing to copy that way: the folders already agree.",
  );
  expect(actionText(action("docs\\new.txt"))).toBe("→ docs\\new.txt");
  expect(
    actionText(action("old.txt", { toRight: false, replaces: true })),
  ).toBe("← old.txt, replacing the older one");
  expect(actionText(action("pack", { isDir: true, items: 4 }))).toBe(
    "→ pack, a folder with 3 items",
  );
});

test("where there is no recycle bin, the plan says the files it replaces go for good", () => {
  const copies = [
    action("new.txt"),
    action("old.txt", { replaces: true, bytes: 1024 }),
  ];
  expect(planText(copies, "leftToRight", BOTH_HAVE_BINS)).toBe(
    "Copies 2 items (3.00 KB) to the right, replacing 1 older file there. Undo puts it all back.",
  );
  expect(planText(copies, "leftToRight", USB_ON_THE_RIGHT)).toBe(
    "Copies 2 items (3.00 KB) to the right, replacing 1 older file there. The right folder has no recycle bin (only fixed drives have a recycle bin), so the file it replaces there goes for good. Undo puts back the rest.",
  );
  // Only replacing there goes for good: what goes the other way keeps its undo.
  const both = [
    action("a.txt", { replaces: true }),
    action("b.txt", { replaces: true }),
    action("c.txt", { toRight: false, replaces: true }),
  ];
  expect(planText(both, "both", USB_ON_THE_RIGHT)).toBe(
    "Copies 2 items to the right and 1 item to the left (6.00 KB), replacing 3 older files there. The right folder has no recycle bin (only fixed drives have a recycle bin), so the 2 files it replaces there go for good. Undo puts back the rest.",
  );
  // Nothing left for undo when every copy replaces a file for good.
  expect(
    planText([action("old.txt", { replaces: true })], "leftToRight", {
      left: null,
      right: "network places have no recycle bin",
    }),
  ).toBe(
    "Copies 1 item (2.00 KB) to the right, replacing 1 older file there. The right folder has no recycle bin (network places have no recycle bin), so the file it replaces there goes for good.",
  );
});

test("replacing for good is agreed to first, in the words Del uses where there is no bin", () => {
  const copies = [
    action("new.txt"),
    action("a.txt", { replaces: true }),
    action("b.txt", { replaces: true }),
  ];
  expect(replaceForGoodQuestion(copies, USB_ON_THE_RIGHT)).toEqual({
    message:
      "The 2 older files the sync replaces on the right can't go to the recycle bin: only fixed drives have a recycle bin. Replace them for good?",
    detail: "This can't be undone.",
    confirm: "Replace for good",
  });
  expect(
    replaceForGoodQuestion([action("a.txt", { replaces: true })], {
      left: null,
      right: "only fixed drives have a recycle bin",
    })?.message,
  ).toBe(
    "The older file the sync replaces on the right can't go to the recycle bin: only fixed drives have a recycle bin. Replace it for good?",
  );
  expect(
    replaceForGoodQuestion(
      [
        action("a.txt", { replaces: true }),
        action("b.txt", { toRight: false, replaces: true }),
      ],
      {
        left: "only fixed drives have a recycle bin",
        right: "only fixed drives have a recycle bin",
      },
    )?.message,
  ).toBe(
    "The 2 older files the sync replaces can't go to the recycle bin: neither folder has one. Replace them for good?",
  );
  // Nothing to agree to: no file replaced where there is no bin.
  expect(replaceForGoodQuestion(copies, BOTH_HAVE_BINS)).toBeNull();
  expect(
    replaceForGoodQuestion([action("new.txt")], USB_ON_THE_RIGHT),
  ).toBeNull();
});

test("what a sync leaves alone is said, never done quietly", () => {
  const rows = [
    row("a", "leftOnly"),
    row("b", "rightOnly"),
    row("c", "rightNewer"),
    row("d", "conflict"),
    row("e", "different"),
  ];
  expect(leftAloneText(rows, "leftToRight")).toBe(
    "Left as they are: 1 changed on both sides, 1 different with the same date, 2 only or newer on the right (sync both ways to copy those).",
  );
  expect(leftAloneText(rows, "both")).toBe(
    "Left as they are: 1 changed on both sides, 1 different with the same date.",
  );
  expect(leftAloneText([row("a", "leftOnly")], "leftToRight")).toBeNull();
});

test("comparing needs a folder on this PC in each pane, and two different ones", () => {
  expect(pairProblem(String.raw`C:\a`, String.raw`D:\b`)).toBeNull();
  expect(pairProblem(String.raw`\\srv\share\a`, String.raw`C:\b`)).toBeNull();
  expect(pairProblem("pc://This PC", String.raw`C:\b`)).toBe(
    "Compare needs a folder on this PC in each pane.",
  );
  expect(pairProblem(String.raw`C:\a`, null)).toBe(
    "Compare needs a folder on this PC in each pane.",
  );
  expect(pairProblem(String.raw`C:\Work`, String.raw`c:\work`)).toBe(
    "Both panes show the same folder.",
  );
});
