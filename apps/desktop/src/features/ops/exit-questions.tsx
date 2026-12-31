import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";
import { useEffect, useState } from "react";
import { commands, events, type QuitAsked } from "../../bindings";
import { ExitAskDialog } from "../capture/exit-ask-dialog";
import { askToConfirm, type Confirmation, tellProblem } from "./confirm";
import { ConfirmDialog } from "./confirm-dialog";
import { answerStaleCopy, quitQuestion } from "./ops-model";

/** A question Rust asks a window before Files quits: with work a quit would end (jobs,
 * the editor's unsaved text, programs in terminals), during a recording (exit.ask), or
 * when a different copy of Files was launched (Switch or Keep). */
export type ExitAsk =
  | { kind: "quit"; busy: QuitAsked }
  | { kind: "recording" }
  | { kind: "staleCopy"; message: string };

/** Where a window hears its exit questions: Tauri's events through the window, fakes in
 * tests. Each listen resolves to the function that stops it. */
export interface ExitAskSource {
  listenQuit(heard: (busy: QuitAsked) => void): Promise<() => void>;
  listenRecording(heard: () => void): Promise<() => void>;
  listenStaleCopy(heard: (message: string) => void): Promise<() => void>;
  /** Every listener is in place: Rust asks now a close held before then. */
  listening(): void;
  /** The page no longer listens (it unmounts): Rust holds no close for it (B-15). */
  stopped(): void;
}

/** Shows each exit question the window hears; the function returned stops listening. */
export function listenToExitAsks(
  source: ExitAskSource,
  show: (ask: ExitAsk) => void,
): () => void {
  const listening = [
    source.listenQuit((busy) => show({ kind: "quit", busy })),
    source.listenRecording(() => show({ kind: "recording" })),
    source.listenStaleCopy((message) => show({ kind: "staleCopy", message })),
  ];
  void Promise.all(listening).then(() => source.listening());
  return () => {
    source.stopped();
    for (const stop of listening) void stop.then((f) => f());
  };
}

/** Through this window: a question asked in another window never shows here. */
function thisWindow(): ExitAskSource {
  const here = getCurrentWebviewWindow();
  return {
    listenQuit: (heard) =>
      events.quitAsked(here).listen((e) => heard(e.payload)),
    listenRecording: (heard) =>
      events.exitDuringRecording(here).listen(() => heard()),
    listenStaleCopy: (heard) =>
      events.staleCopy(here).listen((e) => heard(e.payload.message)),
    listening: () => void commands.windowListening(),
    stopped: () => void commands.windowStoppedListening(),
  };
}

const stayHandlers = new Set<() => void>();

/** What this window does when an exit question ends and Files stays open: the editor
 * tells Rust again that its tabs hold changes, a reader lets its close start again. The
 * function returned stops it. */
export function onExitQuestionStay(handler: () => void): () => void {
  stayHandlers.add(handler);
  return () => {
    stayHandlers.delete(handler);
  };
}

/** An exit question ended, and Files stays open. */
export function exitQuestionStayed(): void {
  for (const handler of stayHandlers) handler();
}

/** How the quit question's answer is carried out: Tauri's commands, fakes in tests. */
export interface QuitAnswers {
  confirm(question: Confirmation): Promise<boolean>;
  quitAnyway(): void;
  stay(): void;
}

/** The quit question, asked with what Files is busy with: Quit anyway quits, Cancel (or
 * Esc) stays. */
export async function answerQuitAsk(
  busy: QuitAsked,
  answers: QuitAnswers,
): Promise<void> {
  if (await answers.confirm(quitQuestion(busy))) answers.quitAnyway();
  else answers.stay();
}

/**
 * The exit questions in a window without panes (a viewer, a reader, the editor), where
 * Rust asks them when it is the last window, or the window it chose as Files is told to
 * exit: the pane windows' own quit question (ops.confirm, Quit anyway or Cancel),
 * exit.ask, and the switch question.
 */
export function ExitQuestions() {
  const [isRecordingAsked, setIsRecordingAsked] = useState(false);
  useEffect(
    () =>
      listenToExitAsks(thisWindow(), (ask) => {
        if (ask.kind === "recording") {
          setIsRecordingAsked(true);
          return;
        }
        if (ask.kind === "staleCopy") {
          void answerStaleCopy(ask.message, {
            switchNow: (quitAnyway) => commands.instanceSwitch({ quitAnyway }),
            keep: () => commands.instanceKeep(),
            confirm: askToConfirm,
            // No notes here: a refusal shows as a problem with OK.
            notify: (message) => void tellProblem(message),
          });
          return;
        }
        void answerQuitAsk(ask.busy, {
          confirm: askToConfirm,
          quitAnyway: () => void commands.appQuitAnyway(),
          stay: exitQuestionStayed,
        });
      }),
    [],
  );
  return (
    <>
      <ConfirmDialog />
      {isRecordingAsked && (
        <ExitAskDialog
          onClose={() => {
            setIsRecordingAsked(false);
            exitQuestionStayed();
          }}
        />
      )}
    </>
  );
}
