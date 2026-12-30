// The capture dialogs' words and rules (DESIGN Part II `captures.trim`, `captures.gif`,
// `captures.fileAway`, `captures.folder`).
import type { Items_Deserialize as Items, RenameSource } from "../../bindings";

export interface TrimRange {
  startMs: number;
  endMs: number;
}

/** The shortest trim, as the rule says. */
const SHORTEST_MS = 100;

/** `ms` as the dialogs write times, as Rust's clock_text: "0:04.0", "1:02:03.4". */
export function clockText(ms: number): string {
  const tenths = Math.floor((Math.max(0, ms) + 50) / 100);
  const hours = Math.floor(tenths / 36_000);
  const minutes = Math.floor(tenths / 600) % 60;
  const seconds = String(Math.floor(tenths / 10) % 60).padStart(2, "0");
  const tenth = tenths % 10;
  return hours > 0
    ? `${hours}:${String(minutes).padStart(2, "0")}:${seconds}.${tenth}`
    : `${minutes}:${seconds}.${tenth}`;
}

/** A time typed in seconds, to the millisecond; null when it isn't a number. */
export function parseSeconds(text: string): number | null {
  const trimmed = text.trim();
  if (trimmed === "") return null;
  const value = Number(trimmed);
  return Number.isFinite(value) ? Math.round(value * 1000) : null;
}

/** `ms` as the time fields show it, in seconds and as exact as it is: "1.55", "4". */
export function secondsText(ms: number): string {
  return String(Math.round(ms) / 1000);
}

/**
 * What the trim dialog's live region says: the rule as it reads (it changes only with
 * the recording), and the key-frame warning in words that don't name the start, so a
 * screen reader says each once rather than at every keystroke.
 */
export function trimAnnouncement(
  problem: string | null,
  warning: string | null,
): string {
  if (problem !== null) return problem;
  if (warning !== null) {
    return "The start is not a key frame, so the trim is re-encoded.";
  }
  return "";
}

/**
 * Why a trim can't be made, in the dialog's words; null when it can. A null time is a
 * field that isn't a number.
 */
export function validateTrim(
  startMs: number | null,
  endMs: number | null,
  durationMs: number,
): string | null {
  const fits =
    startMs !== null &&
    endMs !== null &&
    startMs >= 0 &&
    startMs < endMs &&
    endMs - startMs >= SHORTEST_MS &&
    endMs <= durationMs;
  return fits
    ? null
    : `Start must be before the end, at least 0.1 s apart, within ${clockText(durationMs)}`;
}

/** "Trimming clip.mp4, 0:01.0 to 0:03.5 · 0:02.5 · 1280 × 720". */
export function trimHeader(
  name: string,
  startMs: number,
  endMs: number,
  width: number,
  height: number,
): string {
  const length = clockText(Math.max(0, endMs - startMs));
  return `Trimming ${name}, ${clockText(startMs)} to ${clockText(endMs)} · ${length} · ${width} × ${height}`;
}

/** The warning for a start that isn't a key frame (within a millisecond); null on one. */
export function keyframeWarning(
  startMs: number,
  keyframesMs: readonly number[],
): string | null {
  return keyframesMs.some((k) => Math.abs(k - startMs) <= 1)
    ? null
    : `Start at ${clockText(startMs)} is not a key frame, so it is re-encoded.`;
}

/**
 * Click to start, Shift+click to end: a click on the filmstrip's key frame `index`
 * starts there; Shift+click ends where that key frame's stretch ends (the next key
 * frame, or the recording's end).
 */
export function clickRange(
  range: TrimRange,
  keyframesMs: readonly number[],
  durationMs: number,
  index: number,
  isShift: boolean,
): TrimRange {
  if (!isShift) return { startMs: keyframesMs[index] ?? 0, endMs: range.endMs };
  return {
    startMs: range.startMs,
    endMs: keyframesMs[index + 1] ?? durationMs,
  };
}

/** captures.fileAway's title: "File away 3 captures". */
export function fileAwayTitle(count: number): string {
  return `File away ${count} capture${count === 1 ? "" : "s"}`;
}

/**
 * What file away acts on: the captures chosen as the dialog opened, by their paths. A
 * capture landing while it is open starts a new listing, and "Try again" must still
 * find them.
 */
export function fileAwayItems(sources: readonly RenameSource[]): Items {
  return { kind: "paths", paths: sources.map((source) => source.path) };
}

/** An MP4 made of a GIF, and what its note adds. */
export interface MadeMp4Line {
  path: string;
  note: string | null;
}

/**
 * "Make an MP4 of the GIF"'s note: what was made, then each GIF that was damaged part
 * way, whose MP4 has only the frames before the damage.
 */
export function mp4sMadeNote(made: readonly MadeMp4Line[]): string {
  const names = made.map(({ path }) =>
    path.slice(Math.max(path.lastIndexOf("\\"), path.lastIndexOf("/")) + 1),
  );
  const first =
    names.length === 1 ? `Made ${names[0]}.` : `Made ${names.length} MP4s.`;
  const damaged = made.flatMap(({ note }) => (note === null ? [] : [note]));
  return [first, ...damaged].join(" ");
}

/**
 * The captures folder as typed (`captures.folder`): one pair of surrounding quotes, as
 * Copy as path adds, taken off; empty, or Files' own path typed out, is Files' own ("",
 * which follows a moved Pictures); anything else must be a full path.
 */
export function capturesFolderChoice(
  text: string,
  own: string,
): { folder: string } | { problem: string } {
  let folder = text.trim();
  if (folder.length >= 2 && folder.startsWith('"') && folder.endsWith('"')) {
    folder = folder.slice(1, -1).trim();
  }
  if (folder === "" || folder.toLowerCase() === own.toLowerCase()) {
    return { folder: "" };
  }
  const isFull =
    /^[A-Za-z]:[\\/]/.test(folder) ||
    /^[\\/]{2}[^\\/]+[\\/]+[^\\/]+/.test(folder);
  return isFull
    ? { folder }
    : { problem: "Type a full path, such as D:\\Shots." };
}

/** The GIF's height for `width`, keeping the recording's shape. */
export function gifHeightFor(
  sourceWidth: number,
  sourceHeight: number,
  width: number,
): number {
  return Math.max(
    1,
    Math.round((sourceHeight * width) / Math.max(1, sourceWidth)),
  );
}

/** The largest GIF side the dialog makes, as Rust's gif_beside allows. */
const LARGEST_GIF_SIDE = 4096;

/** Why the typed GIF width can't be made, in the dialog's words; null when it can. */
export function gifWidthProblem(
  text: string,
  sourceWidth: number,
  sourceHeight: number,
): string | null {
  if (text.trim() === "") return "Type a width.";
  const width = Number(text);
  if (!Number.isInteger(width) || width < 1) {
    return "The width is a whole number of pixels, at least 1.";
  }
  const height = gifHeightFor(sourceWidth, sourceHeight, width);
  return width > LARGEST_GIF_SIDE || height > LARGEST_GIF_SIDE
    ? `A GIF is at most ${LARGEST_GIF_SIDE} pixels a side.`
    : null;
}

/** "Making a GIF of clip.mp4, 640 × 360, 15 fps". */
export function gifHeader(
  name: string,
  width: number,
  height: number,
  fps: number,
): string {
  return `Making a GIF of ${name}, ${width} × ${height}, ${fps} fps`;
}
