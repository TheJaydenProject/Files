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
  /** A third answer's button, between yes and no: "Leave them there". */
  other?: string;
  /** Lines listed under the detail: each kept copy and the file it came from. */
  items?: readonly string[];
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

/** The person's answer: yes, the third button, or no (Esc, Cancel). */
export type Answer = "yes" | "other" | "no";

/** How a question closed: answered, or put aside by another question or overlay. */
type Outcome = Answer | "displaced";

interface Asked {
  question: Confirmation;
  close(outcome: Outcome): void;
}

let pending: Asked | null = null;
/** Questions asked in turn, waiting for the window to be free, first asked first. */
const waiting: Asked[] = [];
const listeners = new Set<() => void>();

function notify(): void {
  for (const listener of listeners) listener();
}

function closePending(outcome: Outcome): void {
  const open = pending;
  if (open === null) return;
  pending = null;
  notify();
  if (getOverlay() === "confirm") setOverlay(null);
  open.close(outcome);
  showWaiting();
}

/** Answers the open question, if any, and closes it. */
export function answerConfirmation(yes: boolean): void {
  closePending(yes ? "yes" : "no");
}

/** Answers the open question with its third button. */
export function answerOther(): void {
  closePending("other");
}

function show(asked: Asked): void {
  pending = asked;
  notify();
  setOverlay("confirm");
}

/** The first question asked in turn, once no question or overlay holds the window. */
function showWaiting(): void {
  if (pending !== null || getOverlay() !== null) return;
  const next = waiting.shift();
  if (next !== undefined) show(next);
}

// Another overlay taking the window answers the question no (one asked in turn waits
// instead); the window coming free shows the next question asked in turn.
subscribeOverlay(() => {
  if (pending !== null && getOverlay() !== "confirm") closePending("displaced");
  else showWaiting();
});

/** Asks `question` over the window; true when the person says yes. */
export function askToConfirm(question: Confirmation): Promise<boolean> {
  return new Promise((resolve) => {
    // The question it replaces is answered no (or waits, if asked in turn) only once
    // this one holds the window, so a waiting question can't slip in between.
    const replaced = pending;
    show({ question, close: (outcome) => resolve(outcome === "yes") });
    replaced?.close("displaced");
  });
}

/**
 * Asks `question` once the window is free of other questions and overlays, and asks it
 * again whenever one of them takes the window before the person answers (the start-up
 * recovery question, review B-1); only the person's own answer settles it.
 */
export function askInTurn(question: Confirmation): Promise<Answer> {
  return new Promise((resolve) => {
    const asked: Asked = {
      question,
      close: (outcome) => {
        if (outcome === "displaced") waiting.unshift(asked);
        else resolve(outcome);
      },
    };
    waiting.push(asked);
    showWaiting();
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
