import { beforeEach, expect, test } from "bun:test";
import { closeOverlay, getOverlay, setOverlay } from "../../overlay";
import {
  answerConfirmation,
  askToConfirm,
  firstAnswer,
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
  expect(firstAnswer(question)).toBe("confirm");
  expect(
    mayConfirm(question, { isRepeat: false, shownMs: 0, isAnswered: false }),
  ).toBe(true);
});

test("a question whose yes loses work starts on Cancel; Delete's starts on yes", () => {
  // Review H9: a stray Enter or a held key mustn't quit and lose unsaved work.
  const quit = { ...question, confirm: "Quit anyway", losesWork: true };
  expect(firstAnswer(quit)).toBe("cancel");
  expect(
    mayConfirm(quit, { isRepeat: true, shownMs: 400, isAnswered: false }),
  ).toBe(false);
  expect(firstAnswer(question)).toBe("confirm");
  // A notice has only its one button.
  expect(firstAnswer({ ...question, confirm: "OK", isNotice: true })).toBe(
    "confirm",
  );
});

test("another overlay opening answers no", async () => {
  const answer = askToConfirm(question);
  setOverlay("palette");
  expect(await answer).toBe(false);
  expect(pendingConfirmation()).toBeNull();
});

test("a dialog closing late leaves the question that took its place", async () => {
  // Review H4: "Stop it and exit" stops the recording, Rust asks the quit question at
  // once, and only then does exit.ask's own reply arrive and close it.
  setOverlay("exitAsk");
  const quit = {
    message: "A job is still running. Quit anyway?",
    detail: "",
    confirm: "Quit anyway",
  };
  const answer = askToConfirm(quit);
  closeOverlay("exitAsk");
  expect(getOverlay()).toBe("confirm");
  expect(pendingConfirmation()).toEqual(quit);
  answerConfirmation(true);
  expect(await answer).toBe(true);
  // Still its own overlay, a dialog closing closes it.
  setOverlay("exitAsk");
  closeOverlay("exitAsk");
  expect(getOverlay()).toBeNull();
});
