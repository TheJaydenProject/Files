// The questions a job asks (DESIGN Part II `ops.ask:<job>`): which answers fit, their
// single-key accelerators, the default one, and how each side of a clash reads.

import type {
  Answer,
  ItemInfo_Serialize as ItemInfo,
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
