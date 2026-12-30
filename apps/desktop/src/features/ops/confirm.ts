import { useSyncExternalStore } from "react";
import { getOverlay, setOverlay, subscribeOverlay } from "../../overlay";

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
}

/** The button a question starts on: its yes (Enter takes it, as ops.confirm says), or
 * Cancel when yes would lose work. */
export function firstAnswer(question: Confirmation): "confirm" | "cancel" {
  return question.losesWork === true && question.isNotice !== true
    ? "cancel"
    : "confirm";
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
