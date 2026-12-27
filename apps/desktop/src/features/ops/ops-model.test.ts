import { expect, test } from "bun:test";
import type {
  IpcError_Serialize as IpcError,
  ItemInfo_Serialize as ItemInfo,
  Question_Serialize as Question,
} from "../../bindings";
import {
  answersFor,
  clashKey,
  defaultAnswer,
  deleteQuestion,
  describeSide,
} from "./ops-model";

const now = Date.UTC(2026, 11, 23, 12, 0); // Wed 23 Dec 2026
const at = (d: number, h: number, m: number) => Date.UTC(2026, 11, d, h, m);
const file: ItemInfo = {
  name: "a",
  isDir: false,
  size: 1_258_291,
  modifiedMs: at(14, 9, 31),
};
const folder: ItemInfo = { ...file, isDir: true, size: null };

const failure = (error: Partial<IpcError>): Question => ({
  kind: "failed",
  item: "a.txt",
  error: {
    code: "in_use",
    message: "It's in use by another program.",
    retryable: false,
    adminWouldHelp: false,
    ...error,
  },
});

test("accelerators", () => {
  expect(["r", "s", "k", "m", "t", "d", "w"].map(clashKey)).toEqual([
    "replace",
    "skip",
    "keepBoth",
    "merge",
    "retry",
    "retryAsAdmin",
    "wait",
  ]);
  expect(clashKey("R")).toBe("replace");
  expect(clashKey("x")).toBeNull();
});

test("side text", () => {
  expect(describeSide(file, now, "UTC")).toBe("1.2 MB · 14 Dec 09:31");
  expect(describeSide(folder, now, "UTC")).toBe("folder · 14 Dec 09:31");
  expect(describeSide({ ...file, size: 4055 }, now, "UTC")).toBe(
    "3.96 KB · 14 Dec 09:31",
  );
});

test("a clash offers the answers that fit its two sides", () => {
  const clash = (source: ItemInfo, target: ItemInfo): Question => ({
    kind: "clash",
    source,
    target,
  });
  expect(answersFor(clash(file, file))).toEqual([
    "replace",
    "skip",
    "keepBoth",
  ]);
  expect(answersFor(clash(folder, folder))).toEqual([
    "skip",
    "keepBoth",
    "merge",
  ]);
  expect(answersFor(clash(file, folder))).toEqual(["skip", "keepBoth"]);
});

test("a failure offers Retry, Wait when it may pass, and admin when that helps", () => {
  expect(answersFor(failure({}))).toEqual(["skip", "retry"]);
  expect(answersFor(failure({ retryable: true }))).toEqual([
    "skip",
    "retry",
    "wait",
  ]);
  expect(answersFor(failure({ adminWouldHelp: true }))).toEqual([
    "skip",
    "retry",
    "retryAsAdmin",
  ]);
});

test("the default answer is Retry for a failure that may pass, else Skip", () => {
  expect(defaultAnswer(failure({ retryable: true }))).toBe("retry");
  expect(defaultAnswer(failure({}))).toBe("skip");
  expect(defaultAnswer({ kind: "clash", source: file, target: file })).toBe(
    "skip",
  );
});

test("Del asks about the bin in the item's own name", () => {
  expect(deleteQuestion(1, "a.txt", false, null)).toEqual({
    message: "Delete “a.txt”?",
    detail: "It goes to the recycle bin.",
    confirm: "Delete",
  });
  expect(deleteQuestion(1200, null, false, null)).toEqual({
    message: "Delete these 1,200 items?",
    detail: "They go to the recycle bin.",
    confirm: "Delete",
  });
});

test("a permanent delete says it can't be undone", () => {
  expect(deleteQuestion(1, "a.txt", true, null)).toEqual({
    message: "Delete “a.txt” permanently?",
    detail: "This can't be undone.",
    confirm: "Delete permanently",
  });
  expect(deleteQuestion(1, null, true, null).message).toBe(
    "Delete this item permanently?",
  );
});

test("where the place has no bin, Del offers a permanent delete and says why", () => {
  const why = "only fixed drives have a recycle bin";
  expect(deleteQuestion(2, null, false, why)).toEqual({
    message: `These 2 items can't go to the recycle bin: ${why}. Delete them permanently?`,
    detail: "This can't be undone.",
    confirm: "Delete permanently",
  });
  expect(deleteQuestion(1, "a.txt", false, why).message).toBe(
    `“a.txt” can't go to the recycle bin: ${why}. Delete it permanently?`,
  );
});
