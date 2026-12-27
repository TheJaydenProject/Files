// The words of file operations: the questions a job asks (DESIGN Part II
// `ops.ask:<job>`), Del's question, and Properties' rows.

import type {
  Answer,
  Held,
  ItemInfo_Serialize as ItemInfo,
  PropertiesDto_Serialize as PropertiesDto,
  Question_Serialize as Question,
} from "../../bindings";
import { formatDate } from "../../lib/format-date";
import { formatSize } from "../../lib/format-size";

/** Every answer, in the order Part II lists them, with its button word and key. */
export const ANSWERS: readonly {
  answer: Answer;
  label: string;
  key: string;
}[] = [
  { answer: "replace", label: "Replace", key: "R" },
  { answer: "skip", label: "Skip", key: "S" },
  { answer: "keepBoth", label: "Keep both", key: "K" },
  { answer: "merge", label: "Merge", key: "M" },
  { answer: "retry", label: "Retry", key: "T" },
  { answer: "retryAsAdmin", label: "Retry as admin", key: "D" },
  { answer: "wait", label: "Wait", key: "W" },
];

/** The answer a key stands for, whatever its case; null for any other key. */
export function clashKey(key: string): Answer | null {
  const upper = key.toUpperCase();
  return ANSWERS.find((a) => a.key === upper)?.answer ?? null;
}

/** Part II writes a clash's size with its trailing zeros dropped: "1.2 MB". */
function withoutTrailingZeros(size: string): string {
  return size.replace(/\.(\d*?)0+ /, (_, kept: string) =>
    kept === "" ? " " : `.${kept} `,
  );
}

/** One side of a clash: its size or "folder", then when it changed. */
export function describeSide(
  item: ItemInfo,
  nowMs: number,
  timeZone?: string,
): string {
  const size =
    item.isDir || item.size === null
      ? "folder"
      : withoutTrailingZeros(formatSize(item.size, 1024));
  return `${size} · ${formatDate(item.modifiedMs, nowMs, "relative", timeZone)}`;
}

/**
 * The answers that fit: Replace only between two files and Merge only between two
 * folders; Retry for any failure, Wait for one that may pass by itself, and Retry as
 * admin where admin rights would help.
 */
export function answersFor(question: Question): Answer[] {
  const fits = new Set<Answer>(["skip"]);
  if (question.kind === "clash") {
    const { source, target } = question;
    fits.add("keepBoth");
    if (!source.isDir && !target.isDir) fits.add("replace");
    if (source.isDir && target.isDir) fits.add("merge");
  } else {
    fits.add("retry");
    if (question.error.adminWouldHelp) fits.add("retryAsAdmin");
    if (question.error.retryable) fits.add("wait");
  }
  return ANSWERS.map((a) => a.answer).filter((a) => fits.has(a));
}

/** Enter's answer: Retry for a failure that may pass, Skip for everything else. */
export function defaultAnswer(question: Question): Answer {
  return question.kind === "failed" && question.error.retryable
    ? "retry"
    : "skip";
}

const grouped = new Intl.NumberFormat("en-US");

/**
 * What Del or Shift+Del asks before deleting `count` items (`name`, when it's one and
 * known): to the recycle bin, permanently, or permanently because the place has no bin
 * (`noBin`, the reason in words).
 */
export function deleteQuestion(
  count: number,
  name: string | null,
  permanently: boolean,
  noBin: string | null,
): { message: string; detail: string; confirm: string } {
  const isOne = count === 1;
  const what = isOne
    ? name === null
      ? "this item"
      : `“${name}”`
    : `these ${grouped.format(count)} items`;
  if (!permanently && noBin === null) {
    return {
      message: `Delete ${what}?`,
      detail: isOne
        ? "It goes to the recycle bin."
        : "They go to the recycle bin.",
      confirm: "Delete",
    };
  }
  const forGood = {
    detail: "This can't be undone.",
    confirm: "Delete permanently",
  };
  if (permanently)
    return { message: `Delete ${what} permanently?`, ...forGood };
  const subject = what.charAt(0).toUpperCase() + what.slice(1);
  return {
    message: `${subject} can't go to the recycle bin: ${noBin}. Delete ${isOne ? "it" : "them"} permanently?`,
    ...forGood,
  };
}

function counted(n: number, one: string, many: string): string {
  return `${grouped.format(n)} ${n === 1 ? one : many}`;
}

/** Properties' title: the item's name, or how many items. */
export function propertiesTitle(p: PropertiesDto): string {
  return p.name ?? `${grouped.format(p.count)} items`;
}

/**
 * Properties' rows (DESIGN Part II `shell.props`): In, Address, Size as "X (N bytes)",
 * Contains for folders and several items, and one item's dates.
 */
export function propertiesRows(
  p: PropertiesDto,
  timeZone?: string,
): [label: string, value: string][] {
  const rows: [string, string][] = [["In", p.inFolder]];
  if (p.address !== null) rows.push(["Address", p.address]);
  const size = formatSize(p.bytes, 1024);
  rows.push([
    "Size",
    p.bytes < 1024 ? size : `${size} (${grouped.format(p.bytes)} bytes)`,
  ]);
  if (p.isDir || p.count > 1) {
    rows.push([
      "Contains",
      `${counted(p.folders, "folder", "folders")}, ${counted(p.files, "file", "files")}`,
    ]);
  }
  const dates = [
    ["Created", p.createdMs],
    ["Modified", p.modifiedMs],
    ["Accessed", p.accessedMs],
  ] as const;
  for (const [label, ms] of dates) {
    if (ms !== null) rows.push([label, formatDate(ms, 0, "date", timeZone)]);
  }
  return rows;
}

/** "What is holding “a.txt”?" or "What is holding 3 items?" (Part II `held.what`). */
export function heldTitle(count: number, name: string | null): string {
  return count === 1 && name !== null
    ? `What is holding “${name}”?`
    : `What is holding ${grouped.format(count)} items?`;
}

/**
 * What "What is holding this?" found: each program by name and PID, or, when it found
 * none, how far the check went (Part II's answers).
 */
export function heldAnswer(
  held: Held,
  count: number,
  name: string | null,
): { holders: string[]; message: string | null } {
  if (held.holders.length > 0) {
    return {
      holders: held.holders.map((h) => `${h.name} (PID ${h.pid})`),
      message: null,
    };
  }
  const isOne = count === 1 && name !== null;
  const what = isOne ? `“${name}”` : `these ${grouped.format(count)} items`;
  const message =
    held.checked === "files"
      ? `Nothing holds ${what}.`
      : held.checked === "folders"
        ? `No program found holding ${what}.`
        : isOne
          ? `${what} is remote. Windows can't tell who holds it.`
          : `Some of ${what} are remote. Windows can't tell who holds them.`;
  return { holders: [], message };
}
