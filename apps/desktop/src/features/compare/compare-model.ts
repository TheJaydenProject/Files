// What the Compare dialog says (DESIGN B-15): how each name stands, what a sync copies,
// and what it leaves alone.
import type {
  CompareRow,
  CompareState,
  NoBinSides_Serialize as NoBinSides,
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

const NO_SIDE_LACKS_A_BIN: NoBinSides = { left: null, right: null };

/** For each side without a recycle bin, how many older files the sync replaces there. */
function replacedForGood(
  actions: readonly SyncAction[],
  noBin: NoBinSides,
): { side: "left" | "right"; reason: string; count: number }[] {
  const sides = [
    { side: "left", reason: noBin.left, toRight: false },
    { side: "right", reason: noBin.right, toRight: true },
  ] as const;
  return sides.flatMap(({ side, reason, toRight }) => {
    if (reason === null) return [];
    const count = actions.filter(
      (a) => a.replaces && a.toRight === toRight,
    ).length;
    return count === 0 ? [] : [{ side, reason, count }];
  });
}

/**
 * What a sync in `direction` copies, in one line: how many items each way, their size,
 * and how many older files it replaces; where a side has no recycle bin (`noBin`), that
 * the files it replaces there go for good.
 */
export function planText(
  actions: readonly SyncAction[],
  direction: SyncDirection,
  noBin: NoBinSides = NO_SIDE_LACKS_A_BIN,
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
  const forGood = replacedForGood(actions, noBin);
  if (forGood.length === 0) {
    return `Copies ${ways}${replacing}. Undo puts it all back.`;
  }
  const said = forGood.map(
    ({ side, reason, count }) =>
      `The ${side} folder has no recycle bin (${reason}), so ${count === 1 ? "the file it replaces there goes" : `the ${grouped.format(count)} files it replaces there go`} for good.`,
  );
  const lost = forGood.reduce((total, s) => total + s.count, 0);
  const rest = lost < actions.length ? " Undo puts back the rest." : "";
  return `Copies ${ways}${replacing}. ${said.join(" ")}${rest}`;
}

/**
 * The yes-or-no question before older files go for good where a side has no recycle bin,
 * worded as Del's question for a place without one; null when nothing would.
 */
export function replaceForGoodQuestion(
  actions: readonly SyncAction[],
  noBin: NoBinSides,
): { message: string; detail: string; confirm: string } | null {
  const forGood = replacedForGood(actions, noBin);
  const [first] = forGood;
  if (first === undefined) return null;
  const count = forGood.reduce((total, s) => total + s.count, 0);
  const files =
    count === 1 ? "The older file" : `The ${grouped.format(count)} older files`;
  const isOneSide = forGood.length === 1;
  const where = isOneSide ? ` on the ${first.side}` : "";
  const why = isOneSide ? first.reason : "neither folder has one";
  return {
    message: `${files} the sync replaces${where} can't go to the recycle bin: ${why}. Replace ${count === 1 ? "it" : "them"} for good?`,
    detail: "This can't be undone.",
    confirm: "Replace for good",
  };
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
