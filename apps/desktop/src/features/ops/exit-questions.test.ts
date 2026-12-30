import { expect, test } from "bun:test";
import type { QuitAsked } from "../../bindings";
import {
  asksWithExitQuestions,
  type ExitAsk,
  listenToExitAsks,
} from "./exit-questions";

test("every window that isn't a pane window shows the exit questions itself", () => {
  // Left as the last window, a viewer, a reader or the editor is where Rust asks; with
  // nothing there to show the question, the close waited with nothing on screen.
  for (const label of ["viewer-1", "editor", "pdf-2", "book-12"]) {
    expect(asksWithExitQuestions(label)).toBe(true);
  }
  // A window of panes asks through its own dialogs.
  for (const label of ["main", "files-2", "files-17"]) {
    expect(asksWithExitQuestions(label)).toBe(false);
  }
});

test("a window shows each exit question it hears, until it stops listening", async () => {
  const quitHeard: ((busy: QuitAsked) => void)[] = [];
  const recordingHeard: (() => void)[] = [];
  const staleHeard: ((message: string) => void)[] = [];
  const stopped: string[] = [];
  const shown: ExitAsk[] = [];
  const stop = listenToExitAsks(
    {
      listenQuit: async (heard) => {
        quitHeard.push(heard);
        return () => stopped.push("quit");
      },
      listenRecording: async (heard) => {
        recordingHeard.push(heard);
        return () => stopped.push("recording");
      },
      // A reader or the editor alone hears the switch question too (review H6).
      listenStaleCopy: async (heard) => {
        staleHeard.push(heard);
        return () => stopped.push("staleCopy");
      },
    },
    (ask) => shown.push(ask),
  );
  const busy = { jobs: 1, unsaved: false, programs: 0 };
  for (const heard of quitHeard) heard(busy);
  for (const heard of recordingHeard) heard();
  for (const heard of staleHeard) heard("Another copy of Files was started.");
  expect(shown).toEqual([
    { kind: "quit", busy },
    { kind: "recording" },
    { kind: "staleCopy", message: "Another copy of Files was started." },
  ]);
  stop();
  // Each listen stops once it is in place.
  await Promise.resolve();
  expect(stopped.sort()).toEqual(["quit", "recording", "staleCopy"]);
});
