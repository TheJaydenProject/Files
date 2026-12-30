import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";
import { useEffect, useState } from "react";
import { commands, events, type QuitAsked } from "../../bindings";
import { ExitAskDialog } from "../capture/exit-ask-dialog";
import { askToConfirm, tellProblem } from "./confirm";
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
  return () => {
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
  };
}

/** Whether the window `label` asks its exit questions with ExitQuestions: any window but
 * one of panes ("main", "files-2"), which asks them through its own dialogs. */
export function asksWithExitQuestions(label: string): boolean {
  return label !== "main" && !/^files-\d+$/.test(label);
}

/**
 * The exit questions in a window without panes (a viewer, a reader, the editor), where
 * Rust asks them when it is the last window, or the window it chose as Files is told to
 * exit: the pane windows' own quit question (ops.confirm, Quit anyway or Cancel),
 * exit.ask, and the switch question. `onStay` runs when a question closes and Files
 * stays open.
 */
export function ExitQuestions({ onStay }: { onStay?: () => void }) {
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
        void askToConfirm(quitQuestion(ask.busy)).then((isWanted) => {
          if (isWanted) void commands.appQuitAnyway();
          else onStay?.();
        });
      }),
    [onStay],
  );
  return (
    <>
      <ConfirmDialog />
      {isRecordingAsked && (
        <ExitAskDialog
          onClose={() => {
            setIsRecordingAsked(false);
            onStay?.();
          }}
        />
      )}
    </>
  );
}
