// The trim and GIF dialogs' words and rules (DESIGN Part II `captures.trim`,
// `captures.gif`).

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

/** Why a trim can't be made, in the dialog's words; null when it can. */
export function validateTrim(
  startMs: number,
  endMs: number,
  durationMs: number,
): string | null {
  const fits =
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

/** "Making a GIF of clip.mp4, 640 × 360, 15 fps". */
export function gifHeader(
  name: string,
  width: number,
  height: number,
  fps: number,
): string {
  return `Making a GIF of ${name}, ${width} × ${height}, ${fps} fps`;
}
