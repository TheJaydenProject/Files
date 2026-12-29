// What the Compare dialog says (DESIGN B-15): how each name stands, what a sync copies,
// and what it leaves alone.
import type {
  CompareRow,
  CompareState,
  SyncAction,
  SyncDirection,
  SyncEntry,
} from "../../bindings";
import { formatDate } from "../../lib/format-date";
import { formatSize } from "../../lib/format-size";

const STATE_WORDS: Readonly<Record<CompareState, string>> = {
  leftOnly: "Only on the left",
  rightOnly: "Only on the right",
  same: "Same",
  leftNewer: "Newer on the left",
  rightNewer: "Newer on the right",
  different: "Different, same date",
  conflict: "Changed on both sides",
};

/** How the counts name each state, in the order they're said. */
const COUNT_WORDS: readonly [CompareState, string][] = [
  ["leftOnly", "only on the left"],
  ["rightOnly", "only on the right"],
  ["leftNewer", "newer on the left"],
  ["rightNewer", "newer on the right"],
  ["different", "different with the same date"],
  ["conflict", "changed on both sides"],
  ["same", "the same"],
];

const grouped = new Intl.NumberFormat("en-US");

function items(n: number): string {
  return n === 1 ? "1 item" : `${grouped.format(n)} items`;
}

export function stateWord(state: CompareState): string {
  return STATE_WORDS[state];
}

/** The rows the list shows: identical ones only when asked. */
export function shownRows<Row extends CompareRow>(
  rows: readonly Row[],
  showSame: boolean,
): Row[] {
  return showSame ? [...rows] : rows.filter((r) => r.state !== "same");
}

function countOf(rows: readonly CompareRow[], state: CompareState): number {
  return rows.filter((r) => r.state === state).length;
}

/** How the two folders stand, in one line: "2 only on the left · 1 the same". */
export function countsText(rows: readonly CompareRow[]): string {
  if (rows.length === 0) return "Both folders are empty.";
  const said = COUNT_WORDS.flatMap(([state, words]) => {
    const n = countOf(rows, state);
    return n === 0 ? [] : [`${grouped.format(n)} ${words}`];
  });
  const agree = rows.every((r) => r.state === "same");
  return agree ? `${said.join(" · ")}: the folders agree` : said.join(" · ");
}

/** One side of a row: "Folder", or a file's size and date; "" where it's missing. */
export function sideText(
  entry: SyncEntry | null,
  nowMs: number,
  timeZone?: string,
): string {
  if (entry === null) return "";
  if (entry.isDir) return "Folder";
  const date = formatDate(entry.modifiedMs, nowMs, "relative", timeZone);
  return `${formatSize(entry.size, 1024)} · ${date}`;
}

/**
 * What a sync in `direction` copies, in one line: how many items each way, their size,
 * and how many older files it replaces.
 */
export function planText(
  actions: readonly SyncAction[],
  direction: SyncDirection,
): string {
  if (actions.length === 0) {
    return "Nothing to copy that way: the folders already agree.";
  }
  const toRight = actions.filter((a) => a.toRight);
  const toLeft = actions.filter((a) => !a.toRight);
  const sum = (list: readonly SyncAction[], of: (a: SyncAction) => number) =>
    list.reduce((total, a) => total + of(a), 0);
  const bytes = formatSize(
    sum(actions, (a) => a.bytes),
    1024,
  );
  const replaced = actions.filter((a) => a.replaces).length;
  const replacing =
    replaced === 0
      ? ""
      : `, replacing ${replaced === 1 ? "1 older file" : `${grouped.format(replaced)} older files`} there`;
  const ways =
    direction === "both" && toRight.length > 0 && toLeft.length > 0
      ? `${items(sum(toRight, (a) => a.items))} to the right and ${items(sum(toLeft, (a) => a.items))} to the left (${bytes})`
      : `${items(sum(actions, (a) => a.items))} (${bytes}) to the ${toRight.length > 0 ? "right" : "left"}`;
  return `Copies ${ways}${replacing}. Undo puts it all back.`;
}

/** One line of the preview: "→ docs\new.txt", "← old.txt, replacing the older one". */
export function actionText(action: SyncAction): string {
  const arrow = action.toRight ? "→" : "←";
  if (action.isDir) {
    const inside = action.items - 1;
    return `${arrow} ${action.path}, a folder with ${items(inside)}`;
  }
  const how = action.replaces ? ", replacing the older one" : "";
  return `${arrow} ${action.path}${how}`;
}

/**
 * What a sync in `direction` leaves as it is, said rather than done quietly: conflicts,
 * differences without a newer side, and what only the other way would copy. Null when
 * it leaves nothing.
 */
export function leftAloneText(
  rows: readonly CompareRow[],
  direction: SyncDirection,
): string | null {
  const parts: string[] = [];
  const conflicts = countOf(rows, "conflict");
  if (conflicts > 0) {
    parts.push(`${grouped.format(conflicts)} changed on both sides`);
  }
  const different = countOf(rows, "different");
  if (different > 0) {
    parts.push(`${grouped.format(different)} different with the same date`);
  }
  if (direction !== "both") {
    const side = direction === "leftToRight" ? "right" : "left";
    const other =
      direction === "leftToRight"
        ? countOf(rows, "rightOnly") + countOf(rows, "rightNewer")
        : countOf(rows, "leftOnly") + countOf(rows, "leftNewer");
    if (other > 0) {
      parts.push(
        `${grouped.format(other)} only or newer on the ${side} (sync both ways to copy those)`,
      );
    }
  }
  return parts.length === 0 ? null : `Left as they are: ${parts.join(", ")}.`;
}

/** A folder on a drive or a share: what Compare can read. */
function isFolderOnThisPc(address: string): boolean {
  return /^[A-Za-z]:\\/.test(address) || address.startsWith("\\\\");
}

/**
 * Why the two panes can't be compared, or null when they can: each must show a folder
 * on this PC, and not the same one.
 */
export function pairProblem(
  left: string | null,
  right: string | null,
): string | null {
  if (
    left === null ||
    right === null ||
    !isFolderOnThisPc(left) ||
    !isFolderOnThisPc(right)
  ) {
    return "Compare needs a folder on this PC in each pane.";
  }
  if (left.toLowerCase() === right.toLowerCase()) {
    return "Both panes show the same folder.";
  }
  return null;
}
