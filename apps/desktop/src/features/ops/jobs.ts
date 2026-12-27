// The jobs this window started and the latest progress of each (DESIGN Part II
// `ops.details`). It lives outside React so the commands can start jobs.

import { Channel } from "@tauri-apps/api/core";
import { useSyncExternalStore } from "react";
import {
  type Answer,
  commands,
  type JobId,
  type JobProgress_Serialize as JobProgress,
  type OpSpec,
} from "../../bindings";

let jobs: ReadonlyMap<JobId, JobProgress> = new Map();
const listeners = new Set<() => void>();

function subscribe(listener: () => void): () => void {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

function snapshot(): ReadonlyMap<JobId, JobProgress> {
  return jobs;
}

/** Keeps a progress unless the window already shows a newer one of that job. */
function receive(progress: JobProgress): void {
  const shown = jobs.get(progress.job);
  if (shown !== undefined && shown.seq >= progress.seq) return;
  jobs = new Map(jobs).set(progress.job, progress);
  for (const listener of listeners) listener();
}

/** Starts a job; null when it was refused, whose words go to `onRefused`. */
export async function startJob(
  spec: OpSpec,
  // SIMPLIFICATION: by default a refusal only reaches the log until notifications
  // arrive (Task 3.13). Upgrade path: show it as a notification.
  onRefused: (message: string) => void = console.error,
): Promise<JobId | null> {
  const channel = new Channel<JobProgress>();
  channel.onmessage = receive;
  const result = await commands.opsStart({ spec }, channel);
  if (result.status === "error") {
    onRefused(result.error.message);
    return null;
  }
  return result.data;
}

export function answerJob(job: JobId, answer: Answer, forAll: boolean): void {
  void commands.opsAnswer({ job, answer: { answer, forAll } });
}

export function cancelJob(job: JobId): void {
  void commands.opsCancel({ job });
}

export function useJobs(): ReadonlyMap<JobId, JobProgress> {
  return useSyncExternalStore(subscribe, snapshot);
}

/**
 * Undoes the newest operation, or the newest rename; a job the undo needs streams into
 * the store. Undo's words, or why it couldn't.
 */
export async function undoLast(onlyRename: boolean): Promise<string> {
  const channel = new Channel<JobProgress>();
  channel.onmessage = receive;
  const result = await commands.opsUndo({ onlyRename }, channel);
  return result.status === "ok" ? result.data.message : result.error.message;
}

/** Pastes into `folder`; a job the paste starts streams into the store. */
export async function pasteInto(folder: string) {
  const channel = new Channel<JobProgress>();
  channel.onmessage = receive;
  return commands.clipboardPaste({ folder }, channel);
}
