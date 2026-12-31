import type { Command } from "./registry";

/** The ids `files.exe --run` may name (B-37): what the palette offers in the main window. */
export function runnableIds(commands: readonly Command[]): string[] {
  return commands
    .filter(
      (c) =>
        c.palette !== false &&
        (c.areas.includes("main") || c.everywhere === true),
    )
    .map((c) => c.id)
    .sort();
}
