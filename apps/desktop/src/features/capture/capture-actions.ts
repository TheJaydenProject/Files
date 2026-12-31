// What the capture commands do (DESIGN FR-16): ask the resident helper, which takes the
// capture and says how it ended (the CaptureEnded event, shown as a note); make MP4s of
// GIFs, trims and GIFs of recordings here, each with a note while it runs.
import {
  commands,
  type Items_Deserialize as Items,
  type RecordingInfo,
} from "../../bindings";
import type { CaptureControls } from "../../commands/capture-commands";
import { setOverlay } from "../../overlay";
import { frameControls } from "../frame/active-frame";
import { tabTitle } from "../frame/tabs-model";
import { endNote, notify } from "../notifications/notes";
import { askToConfirm } from "../ops/confirm";
import { canMakeIn } from "../ops/ops-actions";
import { activePane } from "../panes/active-pane";
import { CAPTURES_ADDRESS } from "../panes/crumbs";
import { startCapture } from "./start-capture";
import { fileAwayItems, mp4sMadeNote, type TrimRange } from "./trim-model";

/** What the file-away dialog files: the chosen captures, how many, and where to start. */
export interface FileAwayAsk {
  /** The captures chosen as the dialog opened, by path (fileAwayItems). */
  items: Items;
  count: number;
  /** The other pane's folder, when it is one: a likely place to file them. */
  folder: string;
}

/** The Captures folder dialog's facts: `captures.folder` now, and Files' own default. */
export interface FolderAsk {
  current: string;
  own: string;
}

let fileAwayAsk: FileAwayAsk | null = null;
let folderAsk: FolderAsk | null = null;

export function fileAwayAskNow(): FileAwayAsk | null {
  return fileAwayAsk;
}

export function folderAskNow(): FolderAsk | null {
  return folderAsk;
}

/** Windows' folder picker over this window, starting at `start`: the folder, or null. */
export async function chooseFolder(
  title: string,
  start: string,
): Promise<string | null> {
  const result = await commands.captureChooseFolder(title, start);
  return result.status === "ok" ? result.data : null;
}

async function openFileAway(): Promise<void> {
  const pane = activePane();
  if (pane === null) return;
  await pane.whenSelected();
  const items = pane.chosenItems();
  if (items === null) return;
  const chosen = await commands.renameSources({ items });
  if (chosen.status === "error") {
    pane.notice(chosen.error.message);
    return;
  }
  const other = frameControls.otherPlace();
  fileAwayAsk = {
    items: fileAwayItems(chosen.data),
    count: chosen.data.length,
    folder: other !== null && canMakeIn(other) ? other : "",
  };
  setOverlay("captureFileAway");
}

/** Files `ask`'s captures away as `name` in `folder` (one undo step); the refusal's words. */
export async function fileAwayNow(
  ask: FileAwayAsk,
  name: string,
  folder: string,
): Promise<string | null> {
  const result = await commands.captureFileAway(ask.items, name, folder);
  if (result.status === "error") return result.error.message;
  const count = result.data.length;
  notify(
    `Filed away ${count === 1 ? "1 capture" : `${count} captures`} in ${tabTitle(folder.trim())}.`,
  );
  return null;
}

async function openCapturesFolder(): Promise<void> {
  const [own, settings] = await Promise.all([
    commands.captureOwnFolder(),
    commands.settingsGet(),
  ]);
  if (settings.status === "error") {
    notify(settings.error.message);
    return;
  }
  folderAsk = { current: settings.data.config.captures.folder, own };
  setOverlay("captureFolder");
}

/** Keeps `folder` as `captures.folder` ("" for Files' own); the refusal's words. */
export async function saveCapturesFolder(
  folder: string,
): Promise<string | null> {
  const result = await commands.settingsSet({
    key: "captures.folder",
    value: { kind: "str", value: folder.trim() },
  });
  return result.status === "error" ? result.error.message : null;
}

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
  endNote(note, mp4sMadeNote(result.data));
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
  // What became of the GIF, as Windows did it: binned, kept or deleted (B-I6).
  endNote(note, result.data.message);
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
    void startCapture(kind, {
      start: (k) => commands.captureStart({ kind: k }),
      ask: (message) =>
        askToConfirm({
          message,
          detail:
            "The monitors changed since that region was captured, and it isn't wholly on one now.",
          confirm: "Pick a new region",
        }),
      notify,
    }),
  isGifHere: () => fileHere(isGifName) !== null,
  makeMp4: () => void makeMp4(),
  hasRecordedGif: () => lastGif !== null,
  asMp4Instead: () => void asMp4Instead(),
  isMp4Here: () => fileHere(isMp4Name) !== null,
  trim: () => void openOn("captureTrim"),
  makeGif: () => void openOn("captureGif"),
  goToCaptures: () => activePane()?.openPlace(CAPTURES_ADDRESS),
  isInCaptures: () =>
    activePane()?.address() === CAPTURES_ADDRESS &&
    fileHere(() => true) !== null,
  fileAway: () => void openFileAway(),
  chooseFolder: () => void openCapturesFolder(),
};
