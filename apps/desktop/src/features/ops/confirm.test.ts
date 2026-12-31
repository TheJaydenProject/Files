import { beforeEach, expect, test } from "bun:test";
import { closeOverlay, getOverlay, setOverlay } from "../../overlay";
import {
  answerConfirmation,
  answerOther,
  askInTurn,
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

test("a question asked in turn waits while the window is busy and is never answered for the person", async () => {
  // Review B-1: the partials dialog, the crash-report question or the palette used to
  // answer the start-up recovery question no before anyone saw it.
  const recovery = {
    message:
      "Windows ended your last session while Files' editor held unsaved text.",
    detail: "",
    confirm: "Open in the editor",
    other: "Leave them there",
    cancel: "Not now",
  };
  setOverlay("partials");
  const answer = askInTurn(recovery);
  expect(pendingConfirmation()).toBeNull();
  expect(getOverlay()).toBe("partials");
  // The partials dialog closes: the question shows.
  closeOverlay("partials");
  expect(pendingConfirmation()).toEqual(recovery);
  expect(getOverlay()).toBe("confirm");
  // The crash-report question takes the window, and gives it back once answered.
  const crash = askToConfirm(question);
  expect(pendingConfirmation()).toEqual(question);
  answerConfirmation(false);
  expect(await crash).toBe(false);
  expect(pendingConfirmation()).toEqual(recovery);
  // The palette opens over it and closes again.
  setOverlay("palette");
  expect(pendingConfirmation()).toBeNull();
  closeOverlay("palette");
  expect(pendingConfirmation()).toEqual(recovery);
  // Only the person answers it, with any of its three buttons.
  answerOther();
  expect(await answer).toBe("other");
  expect(pendingConfirmation()).toBeNull();
  expect(getOverlay()).toBeNull();
});

test("Esc answers a question asked in turn no, and Enter yes", async () => {
  const no = askInTurn(question);
  answerConfirmation(false);
  expect(await no).toBe("no");
  const yes = askInTurn(question);
  answerConfirmation(true);
  expect(await yes).toBe("yes");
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
