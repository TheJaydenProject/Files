import type { RecentFolderDto } from "../../bindings";

const DAY_MS = 86_400_000;
/** A visit counts half as much after this many days. */
const HALF_LIFE_DAYS = 14;

/**
 * Recent folders, best first: each scores `visits x 0.5^(days since the last / 14)`
 * (Global Constraints), so a folder visited often long ago sinks below one visited a
 * few times today.
 */
export function rankRecents(
  recents: readonly RecentFolderDto[],
  nowMs: number,
): RecentFolderDto[] {
  const score = (r: RecentFolderDto) =>
    r.visits * 0.5 ** (Math.max(0, nowMs - r.lastMs) / DAY_MS / HALF_LIFE_DAYS);
  return [...recents].sort((a, b) => score(b) - score(a));
}

/** The ones whose folder contains `query`, ignoring case; all of them for "". */
export function filterRecents(
  recents: readonly RecentFolderDto[],
  query: string,
): RecentFolderDto[] {
  const wanted = query.toLowerCase();
  return recents.filter((r) => r.folder.toLowerCase().includes(wanted));
}

/**
 * Go to folder with a bare name: the pane's folder that starts with it, else one that
 * contains it, ignoring case (DESIGN `goto.dialog`).
 */
export function matchFolderName(
  query: string,
  names: readonly string[],
): string | undefined {
  const wanted = query.toLowerCase();
  if (wanted === "") return undefined;
  return (
    names.find((n) => n.toLowerCase().startsWith(wanted)) ??
    names.find((n) => n.toLowerCase().includes(wanted))
  );
}

/**
 * Whether the palette's text is a path (a drive letter, `\\`, `~`, or any `\`) or a
 * command to look for.
 */
export function paletteMode(input: string): "path" | "command" {
  const text = input.trim();
  const isPath =
    /^[A-Za-z]:/.test(text) ||
    text.startsWith("\\\\") ||
    text.startsWith("~") ||
    text.includes("\\");
  return isPath ? "path" : "command";
}
