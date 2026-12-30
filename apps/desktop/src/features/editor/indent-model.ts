import type { Indent } from "../../bindings";

const clampWidth = (n: number) => Math.min(16, Math.max(1, Math.round(n)));

/** The unit an indent writes ("  ", "\t"); null for an unknown one (the settings'). */
export function unitOf(indent: Indent): string | null {
  if (indent.kind === "tabs") return "\t";
  if (indent.kind === "spaces") return " ".repeat(clampWidth(indent.width));
  return null;
}

/** The columns a level takes in a tab's text: its found spaces, a tab's stop
 * (`tabstop`), or the settings' indent when none was found. */
export function levelWidth(
  unit: string | null,
  settings: { expandtab: boolean; shiftwidth: number; tabstop: number },
): number {
  if (unit === "\t") return clampWidth(settings.tabstop);
  if (unit !== null) return clampWidth(unit.length);
  // shiftwidth=0 follows tabstop, as in vim.
  return clampWidth(
    settings.expandtab && settings.shiftwidth > 0
      ? settings.shiftwidth
      : settings.tabstop,
  );
}

/** Indent with…'s answer: "2", "4 spaces" or "tabs"; null when it is none of those. */
export function parseIndentWith(text: string): Indent | null {
  const answer = text.trim().toLowerCase();
  if (answer === "tab" || answer === "tabs") return { kind: "tabs" };
  const spaces = /^(\d+)(\s*spaces?)?$/.exec(answer);
  const width = Number(spaces?.[1]);
  return spaces !== null && width >= 1 && width <= 16
    ? { kind: "spaces", width }
    : null;
}

/** A line's indent as files-text's convert_indent reads it: spaces and tabs only. */
const leadOf = (line: string) => /^[ \t]*/.exec(line)?.[0].length ?? 0;

/** The edits that turn `before` into `after`, two texts that differ only in their lines'
 * leading whitespace: one edit a changed line, so the cursor and undo stay put. */
export function indentEdits(
  before: string,
  after: string,
): { from: number; to: number; insert: string }[] {
  const old = before.split("\n");
  const fresh = after.split("\n");
  if (old.length !== fresh.length) {
    return [{ from: 0, to: before.length, insert: after }];
  }
  const edits: { from: number; to: number; insert: string }[] = [];
  let offset = 0;
  old.forEach((line, at) => {
    const next = fresh[at] ?? "";
    const was = line.slice(0, leadOf(line));
    const now = next.slice(0, leadOf(next));
    if (was !== now) {
      edits.push({ from: offset, to: offset + was.length, insert: now });
    }
    offset += line.length + 1;
  });
  return edits;
}
