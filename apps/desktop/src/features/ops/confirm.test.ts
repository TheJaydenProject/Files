import { beforeEach, expect, test } from "bun:test";
import { getOverlay, setOverlay } from "../../overlay";
import {
  answerConfirmation,
  askToConfirm,
  focusesCancel,
  mayConfirm,
  pendingConfirmation,
} from "./confirm";

beforeEach(() => setOverlay(null));

const question = {
  message: "Delete “a.txt”?",
  detail: "It goes to the recycle bin.",
  confirm: "Delete",
};

test("a question covers the window until it is answered", async () => {
  const answer = askToConfirm(question);
  expect(getOverlay()).toBe("confirm");
  expect(pendingConfirmation()).toEqual(question);
  answerConfirmation(true);
  expect(await answer).toBe(true);
  expect(getOverlay()).toBeNull();
  expect(pendingConfirmation()).toBeNull();
});

test("Esc or Cancel answers no", async () => {
  const answer = askToConfirm(question);
  answerConfirmation(false);
  expect(await answer).toBe(false);
});

test("a question Files raises itself starts on its yes button and takes a press at once", () => {
  expect(focusesCancel(question)).toBe(false);
  expect(
    mayConfirm(question, { isRepeat: false, shownMs: 0, isAnswered: false }),
  ).toBe(true);
});

test("another overlay opening answers no", async () => {
  const answer = askToConfirm(question);
  setOverlay("palette");
  expect(await answer).toBe(false);
  expect(pendingConfirmation()).toBeNull();
});
