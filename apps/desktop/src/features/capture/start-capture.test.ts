import { expect, test } from "bun:test";
import type { CaptureStartKind, IpcError_Serialize } from "../../bindings";
import { type StartDeps, startCapture } from "./start-capture";

/** An error as Rust sends it (13A fix X2: its codes are snake_case). */
function ipcError(code: IpcError_Serialize["code"], message: string) {
  const error: IpcError_Serialize = {
    code,
    message,
    retryable: false,
    adminWouldHelp: false,
  };
  return error;
}

function fake(answer: boolean, firstError?: IpcError_Serialize) {
  const seen: string[] = [];
  const deps: StartDeps = {
    start: async (kind: CaptureStartKind) => {
      seen.push(`start ${kind}`);
      if (firstError !== undefined && seen.length === 1) {
        return { status: "error", error: firstError };
      }
      return { status: "ok", data: null };
    },
    ask: async (message) => {
      seen.push(`ask ${message}`);
      return answer;
    },
    notify: (message) => seen.push(`say ${message}`),
  };
  return { seen, deps };
}

const OFF_SCREEN = ipcError(
  "needs_answer",
  "That region is off-screen now. Pick a new one?",
);

test("an off-screen last region asks, and Yes picks a new one (B-35)", async () => {
  const { seen, deps } = fake(true, OFF_SCREEN);
  await startCapture("lastRegion", deps);
  expect(seen).toEqual([
    "start lastRegion",
    `ask ${OFF_SCREEN.message}`,
    "start region",
  ]);
  for (const [last, pick] of [
    ["recordLastRegionMp4", "recordMp4"],
    ["recordLastRegionGif", "recordGif"],
  ] as const) {
    const run = fake(true, OFF_SCREEN);
    await startCapture(last, run.deps);
    expect(run.seen.at(-1)).toBe(`start ${pick}`);
  }
});

test("No picks nothing; another refusal is said", async () => {
  const no = fake(false, OFF_SCREEN);
  await startCapture("lastRegion", no.deps);
  expect(no.seen).toEqual(["start lastRegion", `ask ${OFF_SCREEN.message}`]);
  const refused = fake(true, ipcError("invalid", "No region yet."));
  await startCapture("lastRegion", refused.deps);
  expect(refused.seen).toEqual(["start lastRegion", "say No region yet."]);
});
