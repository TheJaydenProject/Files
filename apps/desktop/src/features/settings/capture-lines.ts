import type { CapturesStatus_Serialize } from "../../bindings";

/** A drop-down's numbers: `values`, with `current` added when it was set by hand. */
export function numberChoices(
  values: readonly number[],
  current: number,
): number[] {
  return values.includes(current)
    ? [...values]
    : [...values, current].sort((a, b) => a - b);
}

/** Explorer reads DisabledHotkeys only as it starts: the snip key changes hands then. */
const TAKE_SNIP = "Restart File Explorer to let Files take Win+Shift+S.";
const GIVE_BACK_SNIP =
  "Restart File Explorer to give back Win+S and Win+Shift+S.";

/**
 * When Settings reads the capture keys again after "Restart File Explorer": the new
 * Explorer takes a moment to start, and capture mode takes the keys again once its
 * taskbar is up (TaskbarCreated).
 */
export const AFTER_EXPLORER_RESTART_MS = [1_500, 4_000] as const;

/** Reads the capture keys' status now, and again as the new File Explorer comes up. */
export function readAgainAfterRestart(
  read: () => void,
  later: (read: () => void, ms: number) => void,
): void {
  read();
  for (const ms of AFTER_EXPLORER_RESTART_MS) later(read, ms);
}

/** The snip key: `captures.snip` now, and what File Explorer took as it last started. */
export interface SnipKnown {
  on: boolean;
  explorerHas: boolean;
}

/**
 * The Captures section's lines: describeCaptureKeys, then the restart line when the
 * snip key changed since File Explorer started (never for a data folder of its own,
 * which leaves Explorer's keys alone).
 */
export function captureStatusLines(
  status: CapturesStatus_Serialize,
  snip: SnipKnown,
): string[] {
  const lines = describeCaptureKeys(status);
  if (status.ownFolder || snip.on === snip.explorerHas) return lines;
  const restart = snip.on ? TAKE_SNIP : GIVE_BACK_SNIP;
  return lines.includes(restart) ? lines : [...lines, restart];
}

/**
 * The Captures section's status lines (DESIGN Part II, Capture hotkeys; Gotcha 2): which
 * keys the helper holds, who holds the rest, and how to fix it.
 */
export function describeCaptureKeys(
  status: CapturesStatus_Serialize,
): string[] {
  if (status.ownFolder) {
    return [
      "This Files keeps a data folder of its own (FILES_HOME), so it leaves the capture keys to your everyday Files.",
    ];
  }
  if (!status.keysOn) {
    return [
      "The capture keys are off. The capture commands still work from the palette.",
    ];
  }
  if (!status.running) {
    return [
      "Capture mode is not running. Turn on the keys in Settings, Captures (Files starts it with them), or start files.exe --capture",
    ];
  }
  const lines: string[] = [];
  if (status.held.length > 0) lines.push(`Held: ${status.held.join(", ")}.`);
  for (const key of status.failed) {
    lines.push(`${key.chord} is held by ${key.holder ?? "another program"}.`);
    if (key.chord === "Win+Shift+S" && key.holder === "File Explorer") {
      lines.push(TAKE_SNIP);
    }
  }
  lines.push(...status.fixes);
  return lines;
}
