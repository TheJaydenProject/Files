// The words of file operations: the questions a job asks (DESIGN Part II
// `ops.ask:<job>`), Del's question, and Properties' rows.

import type {
  Answer,
  FinishedJob_Serialize as FinishedJob,
  Held,
  ItemInfo_Serialize as ItemInfo,
  JobId,
  JobProgress_Serialize as JobProgress,
  PropertiesDto_Serialize as PropertiesDto,
  Question_Serialize as Question,
  QuitAsked,
} from "../../bindings";
import { formatDate } from "../../lib/format-date";
import { formatSize } from "../../lib/format-size";
import type { Confirmation } from "./confirm";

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
  { answer: "extractAnyway", label: "Extract anyway", key: "E" },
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
 * admin where admin rights would help; Extract anyway for a big unpack. A question about
 * names has a dialog of its own.
 */
export function answersFor(question: Question): Answer[] {
  const fits = new Set<Answer>(["skip"]);
  if (question.kind === "clash") {
    const { source, target } = question;
    fits.add("keepBoth");
    if (!source.isDir && !target.isDir) fits.add("replace");
    if (source.isDir && target.isDir) fits.add("merge");
  } else if (question.kind === "failed") {
    fits.add("retry");
    if (question.error.adminWouldHelp) fits.add("retryAsAdmin");
    if (question.error.retryable) fits.add("wait");
  } else if (question.kind === "bigUnpack") {
    fits.add("extractAnyway");
  }
  return ANSWERS.map((a) => a.answer).filter((a) => fits.has(a));
}

/** How many times its size an archive unpacks to before Rust asks (files-jobs `Limits`). */
const BOMB_RATIO = 100;

/**
 * A big unpack's question (Rust asks past 20 GB, or past 100 times the archive's size):
 * what it unpacks to and, when its ratio tripped it, that zip bombs look like this.
 */
export function bigUnpackWords(
  archive: string,
  total: number,
  ratio: number,
): { title: string; message: string } {
  return {
    title: `“${archive}” unpacks to ${withoutTrailingZeros(formatSize(total, 1024))}`,
    message:
      ratio > BOMB_RATIO
        ? `That's ${grouped.format(ratio)} times its size, as an archive made to fill a disk would be.`
        : "Make sure there's room for it first.",
  };
}

/** The question about names Windows can't take (B-20). */
export type NamesQuestion = Extract<Question, { kind: "names" }>;

/**
 * What the question about names says: its title, what happens, its two answers, the
 * names past its list, and whether the two styles name anything differently (a device
 * name or a trailing dot comes out the same in both).
 */
export function nameMapWords(question: NamesQuestion): {
  title: string;
  intro: string;
  go: string;
  skip: string;
  more: string | null;
  hasStyles: boolean;
} {
  const count = question.renames.length + question.more;
  const isOne = count === 1;
  const [verb, done] = question.moving ? ["move", "moved"] : ["copy", "copied"];
  const counted = new Intl.NumberFormat("en-US");
  return {
    title: isOne
      ? `“${question.renames[0]?.item ?? ""}” is a name Windows can't take`
      : `${counted.format(count)} names Windows can't take`,
    intro: `Files can ${verb} ${isOne ? "it under a name" : "them under names"} Windows takes. Nothing is ${done} until you choose.`,
    go: `${question.moving ? "Move" : "Copy"} with ${isOne ? "this name" : "these names"}`,
    skip: isOne ? "Skip it" : "Skip them",
    more:
      question.more > 0
        ? `And ${counted.format(question.more)} more, renamed the same way.`
        : null,
    hasStyles:
      question.more > 0 ||
      question.renames.some((r) => r.lookAlike !== r.underscores),
  };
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

const items = (count: number) =>
  count === 1 ? "1 item" : `${grouped.format(count)} items`;

/** How far a running job is: by bytes when it counts them, else by items. */
function percent(p: JobProgress): number {
  if (p.bytesTotal > 0) return Math.floor((p.bytesDone * 100) / p.bytesTotal);
  if (p.itemsTotal > 0) return Math.floor((p.itemsDone * 100) / p.itemsTotal);
  return 0;
}

/**
 * A job card's lines (Part II `ops.details`): where the job is ("Starting…",
 * "Counting…", "Waiting for an answer", a paused job's reason, or how far), "N of M
 * items", and "and N more" past the items it lists.
 */
export function jobCard(p: JobProgress): {
  state: string;
  counts: string | null;
  more: string | null;
} {
  const state =
    p.state === "starting"
      ? "Starting…"
      : p.state === "counting"
        ? "Counting…"
        : p.state === "waitingForAnswer"
          ? "Waiting for an answer"
          : p.state === "paused"
            ? p.error === null
              ? "Paused"
              : `Paused: ${p.error.message}`
            : `${percent(p)}%`;
  return {
    state,
    counts:
      p.itemsTotal > 0
        ? `${grouped.format(p.itemsDone)} of ${items(p.itemsTotal)}`
        : null,
    more: p.listedMore > 0 ? `and ${grouped.format(p.listedMore)} more` : null,
  };
}

/** What the status line has said of job starts, and which jobs it has heard of. */
export interface StartNews {
  heard: ReadonlySet<JobId>;
  text: string;
  /** Counts what was said: a second "Copy started" is news too (review B-5). */
  count: number;
}

/**
 * What a screen reader hears as jobs start (Narrator checklist item 4): the `active` jobs
 * not heard of yet, by what each does. A job running when the window opened is heard of
 * without a word, and one whose word isn't known yet (its first progress came before its
 * start answered) waits until it is. Their ends speak through the notes, which are a live
 * region of their own.
 */
export function heardStarts(
  news: StartNews,
  active: readonly JobId[],
  wordOf: (job: JobId) => string | undefined,
  wasRunning: (job: JobId) => boolean,
): StartNews {
  const heard = new Set<JobId>();
  const started: string[] = [];
  for (const job of active) {
    const word = wordOf(job);
    if (news.heard.has(job) || wasRunning(job)) heard.add(job);
    else if (word !== undefined) {
      heard.add(job);
      started.push(word);
    }
  }
  if (started.length === 0) return { ...news, heard };
  const last = started.pop();
  const words =
    started.length === 0 ? `${last}` : `${started.join(", ")} and ${last}`;
  return { heard, text: `${words} started`, count: news.count + 1 };
}

/** What a job's note says once it ends; null while it runs. */
export function jobEndText(p: JobProgress, word: string): string | null {
  if (p.state === "done") {
    const summary = p.summary ?? {
      itemsDone: 0,
      itemsSkipped: 0,
      bytesDone: 0,
    };
    const skipped =
      summary.itemsSkipped > 0
        ? `, ${grouped.format(summary.itemsSkipped)} skipped`
        : "";
    // What it passed over unasked, when it says (a batch rename's items that kept their
    // names), after the counts.
    const note = p.error === null ? "" : `. ${p.error.message}`;
    return `${word} finished: ${items(summary.itemsDone)} done${skipped}${note}`;
  }
  if (p.state === "failed") return `${word} failed: ${p.error?.message ?? ""}`;
  if (p.state === "cancelled") return `${word} cancelled`;
  return null;
}

const DONE_VERBS: Record<string, string> = {
  copy: "Copied",
  move: "Moved",
  delete: "Deleted",
  "delete permanently": "Deleted permanently",
  sync: "Synced",
  extract: "Extracted",
  compress: "Compressed into",
  rename: "Renamed",
  "new folder": "Made the folder",
  "new file": "Made the file",
  "paste picture": "Pasted the picture as",
  "make shortcuts": "Made the shortcut",
};

/**
 * A Finished jobs row (Part II `ops.finished`): what was done to the first item, quoted,
 * then "N items" with the done and skipped counts, "failed: …" or "cancelled job".
 */
export function finishedRow(job: FinishedJob): { what: string; how: string } {
  const verb =
    DONE_VERBS[job.kind] ??
    `${job.kind.charAt(0).toUpperCase()}${job.kind.slice(1)}`;
  const what = `${verb} ${job.summary}`;
  if (job.state === "cancelled") return { what, how: "cancelled job" };
  if (job.state === "failed") {
    return { what, how: `${items(job.items)} · failed: ${job.failed ?? ""}` };
  }
  const skipped =
    job.skipped > 0 ? ` · ${grouped.format(job.skipped)} skipped` : "";
  return {
    what,
    how: `${items(job.items)} · ${grouped.format(job.done)} done${skipped}`,
  };
}

/** How long a question shows before a click or key may answer it. */
export const ANSWER_ARM_MS = 300;

/**
 * Whether a press may answer a question: not a held key's repeat, not a click that began
 * before the question had been up a moment (the second click of a double click), and
 * only once, so no question, Replace least of all, is answered unseen.
 */
export function mayAnswer(press: {
  isRepeat: boolean;
  shownMs: number;
  isAnswered: boolean;
}): boolean {
  return !press.isRepeat && !press.isAnswered && press.shownMs >= ANSWER_ARM_MS;
}

/** Jobs a pause would leave half done unseen: a paused batch rename's items wait under
 * temporary names (final review B, I3). */
const UNPAUSABLE: ReadonlySet<string> = new Set(["Rename"]);

/** The buttons a job card offers (Part II `ops.details`; FR-4's pause and resume) for a
 * job of the kind `word` names. */
export function jobCardButtons(
  p: JobProgress,
  word: string,
): ("pause" | "goOn" | "cancel")[] {
  if (p.state === "running" || p.state === "counting")
    return UNPAUSABLE.has(word) ? ["cancel"] : ["pause", "cancel"];
  if (p.state === "paused") return ["goOn", "cancel"];
  return ["cancel"];
}

/** A row's full path: its folder's, then its name. */
export function rowPath(folder: string, name: string): string {
  return folder.endsWith("\\") ? `${folder}${name}` : `${folder}\\${name}`;
}

/**
 * Quitting while something would stop or be lost (final review I8, A-I14): running jobs,
 * the text editor's unsaved changes, programs running in terminals, a PDF's ink not saved
 * yet (review H1).
 */
export function quitQuestion(busy: QuitAsked): {
  message: string;
  detail: string;
  confirm: string;
  losesWork: true;
} {
  const said: string[] = [];
  const details: string[] = [];
  if (busy.jobs > 0) {
    said.push(
      busy.jobs === 1
        ? "a job is still running"
        : `${grouped.format(busy.jobs)} jobs are still running`,
    );
    details.push(
      "It stops where it is; an unfinished copy's partial file is listed when Files starts again.",
    );
  }
  if (busy.unsaved) {
    said.push("the text editor has unsaved changes");
    details.push("Its changes are lost.");
  }
  if (busy.programs > 0) {
    said.push(
      busy.programs === 1
        ? "a program is running in the terminal"
        : `${grouped.format(busy.programs)} programs are running in terminals`,
    );
    details.push(
      busy.programs === 1
        ? "The program ends with Files."
        : "The programs end with Files.",
    );
  }
  if (busy.ink > 0) {
    said.push(
      busy.ink === 1
        ? "a PDF has ink that isn't saved yet"
        : `${grouped.format(busy.ink)} PDFs have ink that isn't saved yet`,
    );
    // Quit anyway asks each reader to save first (Rust's save_ink_before_quitting).
    details.push("Files saves it first; ink that can't be saved is lost.");
  }
  const message = `${said.join("; ")}. Quit anyway?`;
  return {
    message: message.charAt(0).toUpperCase() + message.slice(1),
    detail: details.join(" "),
    confirm: "Quit anyway",
    losesWork: true,
  };
}

/** Closing a window of panes, not the last, while programs run in its terminals (review
 * H10): they end with it. Cancel keeps the window. */
export function closeWindowQuestion(programs: number): Confirmation {
  const isOne = programs === 1;
  return {
    message: isOne
      ? "A program is running in this window's terminal. Close the window anyway?"
      : `${grouped.format(programs)} programs are running in this window's terminals. Close the window anyway?`,
    detail: isOne
      ? "The program ends with the window."
      : "The programs end with the window.",
    confirm: "Close anyway",
    losesWork: true,
  };
}

/** What Switch works through: Rust's instance_switch and instance_keep, the window's
 * question, its notes. */
export interface SwitchSteps {
  /** Switches now, or says why not, or hands back the quit question to ask first. */
  switchNow(
    quitAnyway: boolean,
  ): Promise<
    | { status: "ok"; data: QuitAsked | null }
    | { status: "error"; error: { message: string } }
  >;
  /** Keep: this Files does what the copy launched asked. */
  keep(): Promise<void>;
  confirm(question: Confirmation): Promise<boolean>;
  notify(message: string): void;
}

/**
 * A different copy of Files was launched (B-3): Switch closes this Files and starts that
 * one, Keep goes on with this one and does here what it was launched for.
 */
export async function answerStaleCopy(
  message: string,
  steps: SwitchSteps,
): Promise<void> {
  const isWanted = await steps.confirm({
    message,
    detail:
      "Switch closes this Files and starts the one you started. Keep goes on with this one.",
    confirm: "Switch",
    cancel: "Keep",
  });
  if (!isWanted) {
    await steps.keep();
    return;
  }
  await switchToCopy(steps);
}

/**
 * Switch to the copy just launched (B-3): this Files quits and that one starts. When
 * quitting would lose the editor's unsaved text or end programs in terminals, Exit's quit
 * question asks first; Rust switches only when called with Quit anyway, so Cancel keeps
 * everything, and this Files does what the copy was launched for, as Keep does (review
 * H6). A refused switch (jobs, a recording) says why.
 */
export async function switchToCopy(steps: SwitchSteps): Promise<void> {
  const first = await steps.switchNow(false);
  if (first.status === "error") {
    steps.notify(first.error.message);
    return;
  }
  if (first.data === null) return;
  if (!(await steps.confirm(quitQuestion(first.data)))) {
    await steps.keep();
    return;
  }
  const again = await steps.switchNow(true);
  if (again.status === "error") steps.notify(again.error.message);
}

/** The partial files copies left when Files last stopped first (DESIGN 9.2). */
export function partialsQuestion(
  found: readonly { path: string; size: number }[],
): {
  message: string;
} {
  const bytes = formatSize(
    found.reduce((sum, p) => sum + p.size, 0),
    1024,
  );
  return {
    message:
      found.length === 1
        ? `A copy didn't finish last time: its partial file (${bytes}) is still there.`
        : `${grouped.format(found.length)} copies didn't finish last time: their partial files (${bytes}) are still there.`,
  };
}
