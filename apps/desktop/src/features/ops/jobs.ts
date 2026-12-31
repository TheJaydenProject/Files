// Every job and the latest progress of each (DESIGN Part II `ops.details`): the ones this
// window started, and every other window's too, so a job whose window closed or reloaded
// still has a card and an answer. It lives outside React so the commands can start jobs.

import { Channel } from "@tauri-apps/api/core";
import { useSyncExternalStore } from "react";
import {
  type Answer,
  commands,
  events,
  type JobId,
  type JobProgress_Serialize as JobProgress,
  type OpSpec,
  type RunningJob_Serialize as RunningJob,
} from "../../bindings";
import { notify } from "../notifications/notes";
import { jobEndText } from "./ops-model";

let jobs: ReadonlyMap<JobId, JobProgress> = new Map();
/** What each job does, for its card and its note: Copy, Move, Delete, Paste, Undo. */
const words = new Map<JobId, string>();
/** The jobs already running when this window opened or reloaded: not news here. */
const runningAtOpen = new Set<JobId>();
const listeners = new Set<() => void>();
let isListening = false;

function hear(job: RunningJob): void {
  words.set(job.progress.job, job.word);
  receive(job.progress);
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener);
  if (!isListening) {
    isListening = true;
    void events.jobChanged.listen((e) => hear(e.payload.job));
    void commands.jobsRunning().then((running) => {
      // All marked before any is heard: the status line reads them as they arrive.
      for (const job of running) runningAtOpen.add(job.progress.job);
      for (const job of running) hear(job);
    });
  }
  return () => {
    listeners.delete(listener);
  };
}

function snapshot(): ReadonlyMap<JobId, JobProgress> {
  return jobs;
}

/** Who waits for a job to end, by job. */
const enders = new Map<JobId, ((last: JobProgress) => void)[]>();

/** Resolves with a job's last progress once it's done, failed or cancelled. */
export function whenJobEnds(job: JobId): Promise<JobProgress> {
  const shown = jobs.get(job);
  if (shown !== undefined && jobEndText(shown, "") !== null) {
    return Promise.resolve(shown);
  }
  return new Promise((resolve) => {
    enders.set(job, [...(enders.get(job) ?? []), resolve]);
  });
}

/** Keeps a progress unless the window already shows a newer one of that job. */
function receive(progress: JobProgress): void {
  const shown = jobs.get(progress.job);
  if (shown !== undefined && shown.seq >= progress.seq) return;
  const ended = jobEndText(progress, wordOf(progress.job));
  if (ended !== null) {
    for (const end of enders.get(progress.job) ?? []) end(progress);
    enders.delete(progress.job);
  }
  if (
    ended !== null &&
    (shown === undefined || jobEndText(shown, "") === null)
  ) {
    notify(ended);
  }
  jobs = new Map(jobs).set(progress.job, progress);
  for (const listener of listeners) listener();
}

/** Starts a job; null when it was refused, whose words go to `onRefused`. */
export async function startJob(
  spec: OpSpec,
  onRefused: (message: string) => void = notify,
): Promise<JobId | null> {
  const channel = new Channel<JobProgress>();
  channel.onmessage = receive;
  const result = await commands.opsStart({ spec }, channel);
  if (result.status === "error") {
    onRefused(result.error.message);
    return null;
  }
  words.set(result.data, wordFor(spec));
  // Its first progress, and its card, may have come before the start answered: a new
  // snapshot draws the card again, with its word.
  jobs = new Map(jobs);
  for (const listener of listeners) listener();
  return result.data;
}

/**
 * Starts a job through `start`, which hands the job's progress to the channel it gets
 * (checksums, Find duplicates). The job's id; null when it was refused, whose words go
 * to `onRefused`, or when `start` finished without one.
 */
export async function startJobWith(
  word: string,
  start: (
    channel: Channel<JobProgress>,
  ) => Promise<
    | { status: "ok"; data: JobId | null }
    | { status: "error"; error: { message: string } }
  >,
  onRefused: (message: string) => void = notify,
): Promise<JobId | null> {
  const channel = new Channel<JobProgress>();
  channel.onmessage = receive;
  const result = await start(channel);
  if (result.status === "error") {
    onRefused(result.error.message);
    return null;
  }
  if (result.data === null) return null;
  words.set(result.data, word);
  jobs = new Map(jobs);
  for (const listener of listeners) listener();
  return result.data;
}

/** What `spec` does, in a word. */
function wordFor(spec: OpSpec): string {
  if (spec.kind === "delete") return "Delete";
  return spec.mode === "move" ? "Move" : "Copy";
}

/** What the job does, in a word: "Job" for one this window didn't start by name. */
export function wordOf(job: JobId): string {
  return words.get(job) ?? "Job";
}

/** What the job does, once that's known: its start may answer after its first progress. */
export function knownWordOf(job: JobId): string | undefined {
  return words.get(job);
}

/** Whether the job was already running when this window opened. */
export function wasRunningAtOpen(job: JobId): boolean {
  return runningAtOpen.has(job);
}

/** The jobs not yet ended: the ones with a card. */
export function activeJobs(): JobProgress[] {
  return [...jobs.values()].filter((p) => jobEndText(p, "") === null);
}

/** Answers the question the job's progress `seq` carried. */
export function answerJob(
  job: JobId,
  seq: number,
  answer: Answer,
  forAll: boolean,
): void {
  void commands.opsAnswer({ job, seq, answer: { answer, forAll } });
}

export function cancelJob(job: JobId): void {
  void commands.opsCancel({ job });
}

export function useJobs(): ReadonlyMap<JobId, JobProgress> {
  // The same snapshot when rendered to markup (the accessibility test), with no jobs.
  return useSyncExternalStore(subscribe, snapshot, snapshot);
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
