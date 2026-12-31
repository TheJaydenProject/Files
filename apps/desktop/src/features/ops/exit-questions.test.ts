import { expect, test } from "bun:test";
import type { QuitAsked } from "../../bindings";
import type { Confirmation } from "./confirm";
import {
  answerQuitAsk,
  type ExitAsk,
  exitQuestionStayed,
  listenToExitAsks,
  onExitQuestionStay,
} from "./exit-questions";

const busy: QuitAsked = { jobs: 1, unsaved: false, programs: 0, ink: 0 };

/** The quit question's answers, recorded; `yes` is what the person answers. */
function answers(yes: boolean) {
  const done = { asked: [] as Confirmation[], quit: 0, stayed: 0 };
  return {
    done,
    answers: {
      confirm: async (question: Confirmation) => {
        done.asked.push(question);
        return yes;
      },
      quitAnyway: () => {
        done.quit++;
      },
      stay: () => {
        done.stayed++;
      },
    },
  };
}

test("Quit anyway quits; Cancel keeps Files open and tells the window, once", async () => {
  // Review H5: deleting the Cancel branch's call failed no test before.
  const cancelled = answers(false);
  await answerQuitAsk(busy, cancelled.answers);
  expect(cancelled.done.asked.map((q) => q.message)).toEqual([
    "A job is still running. Quit anyway?",
  ]);
  expect(cancelled.done).toMatchObject({ quit: 0, stayed: 1 });
  const quit = answers(true);
  await answerQuitAsk(busy, quit.answers);
  expect(quit.done).toMatchObject({ quit: 1, stayed: 0 });
});

test("what a window does when Files stays runs each time, until it stops", async () => {
  // The editor marks its tabs unsaved again, a PDF reader can close again (review H2).
  let heard = 0;
  const stop = onExitQuestionStay(() => {
    heard++;
  });
  const cancelled = answers(false);
  await answerQuitAsk(busy, {
    ...cancelled.answers,
    stay: exitQuestionStayed,
  });
  expect(heard).toBe(1);
  exitQuestionStayed();
  expect(heard).toBe(2);
  stop();
  exitQuestionStayed();
  expect(heard).toBe(2);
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
      listening: () => {},
      stopped: () => {},
    },
    (ask) => shown.push(ask),
  );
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

test("a window says it listens once every exit question's listener is in place", async () => {
  // Follow-up 4: a close held before then waits for this, and is asked as it comes.
  const placed: (() => void)[] = [];
  const later = () =>
    new Promise<() => void>((resolve) => {
      placed.push(() => resolve(() => {}));
    });
  let said = 0;
  listenToExitAsks(
    {
      listenQuit: later,
      listenRecording: later,
      listenStaleCopy: later,
      listening: () => {
        said++;
      },
      stopped: () => {},
    },
    () => {},
  );
  placed[0]?.();
  placed[1]?.();
  await Promise.resolve();
  expect(said).toBe(0);
  placed[2]?.();
  await new Promise((resolve) => setTimeout(resolve, 0));
  expect(said).toBe(1);
});

test("a window that stops listening says so, so Rust holds no close for it", () => {
  // Review B-15: a page that unmounted or crashed after saying it listens left Rust
  // holding each close for a page that couldn't ask.
  let saidStopped = 0;
  const now = async () => () => {};
  const stop = listenToExitAsks(
    {
      listenQuit: now,
      listenRecording: now,
      listenStaleCopy: now,
      listening: () => {},
      stopped: () => {
        saidStopped++;
      },
    },
    () => {},
  );
  expect(saidStopped).toBe(0);
  stop();
  expect(saidStopped).toBe(1);
});
