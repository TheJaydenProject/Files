// What the capture commands do (DESIGN FR-16): ask the resident helper, which takes the
// capture and says how it ended (the CaptureEnded event, shown as a note); make MP4s of
// GIFs, trims and GIFs of recordings here, each with a note while it runs.
import { commands, type RecordingInfo } from "../../bindings";
import type { CaptureControls } from "../../commands/capture-commands";
import { setOverlay } from "../../overlay";
import { endNote, notify } from "../notifications/notes";
import { activePane } from "../panes/active-pane";
import type { TrimRange } from "./trim-model";

/** The last GIF recorded since this window opened, for "As MP4 instead". */
let lastGif: string | null = null;

/** What the trim or GIF dialog is about: the recording and its facts. */
export interface RecordingAsk {
  path: string;
  info: RecordingInfo;
}

let trimAsk: RecordingAsk | null = null;
let gifAsk: RecordingAsk | null = null;

export function trimAskNow(): RecordingAsk | null {
  return trimAsk;
}

export function gifAskNow(): RecordingAsk | null {
  return gifAsk;
}

export function isGifName(name: string): boolean {
  return name.toLowerCase().endsWith(".gif");
}

export function isMp4Name(name: string): boolean {
  return name.toLowerCase().endsWith(".mp4");
}

/** A capture ended (CaptureEnded): a GIF is kept for "As MP4 instead". */
export function rememberCapture(path: string | null): void {
  if (path !== null && isGifName(path)) lastGif = path;
}

function nameOf(path: string): string {
  return path.slice(
    Math.max(path.lastIndexOf("\\"), path.lastIndexOf("/")) + 1,
  );
}

/** The file under the active pane's cursor when its name passes `isKind`. */
function fileHere(isKind: (name: string) => boolean): string | null {
  const pane = activePane();
  const name = pane?.cursorName() ?? null;
  const path = pane?.cursorPath() ?? null;
  if (pane === null || name === null || path === null || pane.cursorIsFolder())
    return null;
  return isKind(name) ? path : null;
}

async function makeMp4(): Promise<void> {
  const pane = activePane();
  if (pane === null) return;
  await pane.whenSelected();
  const items = pane.chosenItems();
  if (items === null) return;
  const note = notify("Making an MP4 of the GIF…", true);
  const result = await commands.captureGifToMp4(items);
  if (result.status === "error") {
    endNote(note, result.error.message);
    return;
  }
  const made = result.data.map(nameOf);
  endNote(
    note,
    made.length === 1 ? `Made ${made[0]}.` : `Made ${made.length} MP4s.`,
  );
}

async function asMp4Instead(): Promise<void> {
  const gif = lastGif;
  if (gif === null) return;
  const note = notify(`Making an MP4 of ${nameOf(gif)}…`, true);
  const result = await commands.captureAsMp4Instead(gif);
  if (result.status === "error") {
    endNote(note, result.error.message);
    return;
  }
  lastGif = null;
  endNote(
    note,
    `Made ${nameOf(result.data)}, and put the GIF in the Recycle Bin.`,
  );
}

/** Reads the MP4 under the cursor, then opens the trim or GIF dialog on it. */
async function openOn(dialog: "captureTrim" | "captureGif"): Promise<void> {
  const path = fileHere(isMp4Name);
  if (path === null) return;
  const result = await commands.captureRecordingInfo(
    path,
    dialog === "captureTrim",
  );
  if (result.status === "error") {
    notify(result.error.message);
    return;
  }
  const ask = { path, info: result.data };
  if (dialog === "captureTrim") trimAsk = ask;
  else gifAsk = ask;
  setOverlay(dialog);
}

/** Trims `ask`'s recording to `range` beside it, with a note while it runs. */
export async function trimRecording(
  ask: RecordingAsk,
  range: TrimRange,
): Promise<void> {
  const note = notify(`Trimming ${ask.info.name}…`, true);
  const result = await commands.captureTrim(
    ask.path,
    range.startMs,
    range.endMs,
  );
  if (result.status === "error") {
    endNote(note, result.error.message);
    return;
  }
  const how = result.data.lossless
    ? "copied as stored, nothing lost"
    : "encoded again";
  endNote(note, `Made ${nameOf(result.data.path)}, ${how}.`);
}

/** Makes a GIF of `ask`'s recording beside it, with a note while it runs. */
export async function makeGifOf(
  ask: RecordingAsk,
  width: number,
  height: number,
  fps: number,
): Promise<void> {
  const note = notify(`Making a GIF of ${ask.info.name}…`, true);
  const result = await commands.captureMakeGif(ask.path, width, height, fps);
  if (result.status === "error") {
    endNote(note, result.error.message);
    return;
  }
  endNote(note, `Made ${nameOf(result.data)}.`);
}

export const captureControls: CaptureControls = {
  start: (kind) =>
    void commands.captureStart({ kind }).then((result) => {
      if (result.status === "error") notify(result.error.message);
    }),
  isGifHere: () => fileHere(isGifName) !== null,
  makeMp4: () => void makeMp4(),
  hasRecordedGif: () => lastGif !== null,
  asMp4Instead: () => void asMp4Instead(),
  isMp4Here: () => fileHere(isMp4Name) !== null,
  trim: () => void openOn("captureTrim"),
  makeGif: () => void openOn("captureGif"),
};
