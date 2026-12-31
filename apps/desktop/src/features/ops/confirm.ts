import { useSyncExternalStore } from "react";
import { getOverlay, setOverlay, subscribeOverlay } from "../../overlay";
import { mayAnswer } from "./ops-model";

/** A yes-or-no question before an operation (DESIGN Part II `ops.confirm`). */
export interface Confirmation {
  message: string;
  detail: string;
  /** The button that says yes: "Delete", "Delete permanently". */
  confirm: string;
  /** The button that says no, when "Cancel" isn't the word: "Keep". */
  cancel?: string;
  /** A problem to read, with its one button, not a question. */
  isNotice?: boolean;
  /** Yes ends work that isn't saved or finished (the quit question): Cancel has the
   * focus, and yes takes a deliberate press, never a held key or a click begun before the
   * question showed (review H9). */
  losesWork?: boolean;
  /** Raised by something outside Files (a web page's link): guarded the same way, so a
   * stray Enter or a click meant for the page never says yes (Link's K4). */
  guarded?: boolean;
}

/** Whether yes takes only a deliberate press: when it loses work, or when something
 * outside Files raised the question. */
export function isCareful(question: Confirmation): boolean {
  return question.losesWork === true || question.guarded === true;
}

/** The button a question starts on: its yes (Enter takes it, as ops.confirm says), or
 * Cancel when yes would lose work or the question came from outside Files. */
export function firstAnswer(question: Confirmation): "confirm" | "cancel" {
  return isCareful(question) && question.isNotice !== true
    ? "cancel"
    : "confirm";
}

/** A press on a question's yes button: a held key's repeat, how long the question had
 * been up, and whether it was answered already. */
export interface Press {
  isRepeat: boolean;
  shownMs: number;
  isAnswered: boolean;
}

/** Whether a press on yes counts: always, unless the question is careful. */
export function mayConfirm(question: Confirmation, press: Press): boolean {
  return !isCareful(question) || mayAnswer(press);
}

let pending: { question: Confirmation; answer(yes: boolean): void } | null =
  null;
const listeners = new Set<() => void>();

function notify(): void {
  for (const listener of listeners) listener();
}

/** Answers the open question, if any, and closes it. */
export function answerConfirmation(yes: boolean): void {
  const open = pending;
  if (open === null) return;
  pending = null;
  notify();
  if (getOverlay() === "confirm") setOverlay(null);
  open.answer(yes);
}

// Another overlay taking the window answers the question no.
subscribeOverlay(() => {
  if (pending !== null && getOverlay() !== "confirm") answerConfirmation(false);
});

/** Asks `question` over the window; true when the person says yes. */
export function askToConfirm(question: Confirmation): Promise<boolean> {
  answerConfirmation(false);
  return new Promise((resolve) => {
    pending = { question, answer: resolve };
    notify();
    setOverlay("confirm");
  });
}

export function pendingConfirmation(): Confirmation | null {
  return pending?.question ?? null;
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

export function usePendingConfirmation(): Confirmation | null {
  return useSyncExternalStore(subscribe, pendingConfirmation);
}

/** Shows `message` over the window with OK alone (DESIGN Part II `palette.problem`). */
export async function tellProblem(message: string): Promise<void> {
  await askToConfirm({ message, detail: "", confirm: "OK", isNotice: true });
}
