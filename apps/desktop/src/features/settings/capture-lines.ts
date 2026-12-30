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
    // Explorer reads DisabledHotkeys only as it starts.
    if (key.chord === "Win+Shift+S" && key.holder === "File Explorer") {
      lines.push("Restart File Explorer to let Files take Win+Shift+S.");
    }
  }
  lines.push(...status.fixes);
  return lines;
}
