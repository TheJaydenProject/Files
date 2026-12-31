import { expect, test } from "bun:test";
import type {
  IpcError_Serialize as IpcError,
  ItemInfo_Serialize as ItemInfo,
  JobProgress_Serialize as JobProgress,
  Question_Serialize as Question,
  QuitAsked,
} from "../../bindings";
import {
  answerStaleCopy,
  answersFor,
  bigUnpackWords,
  clashKey,
  closeWindowQuestion,
  defaultAnswer,
  deleteQuestion,
  describeSide,
  finishedRow,
  heardStarts,
  heldAnswer,
  heldTitle,
  jobCard,
  jobCardButtons,
  jobEndText,
  mayAnswer,
  nameMapWords,
  partialsQuestion,
  propertiesRows,
  propertiesTitle,
  quitQuestion,
  rowPath,
  type SwitchSteps,
  switchToCopy,
} from "./ops-model";

const now = Date.UTC(2026, 11, 23, 12, 0); // Wed 23 Dec 2026
const at = (d: number, h: number, m: number) => Date.UTC(2026, 11, d, h, m);
const file: ItemInfo = {
  name: "a",
  isDir: false,
  size: 1_258_291,
  modifiedMs: at(14, 9, 31),
};
const folder: ItemInfo = { ...file, isDir: true, size: null };

const failure = (error: Partial<IpcError>): Question => ({
  kind: "failed",
  item: "a.txt",
  error: {
    code: "in_use",
    message: "It's in use by another program.",
    retryable: false,
    adminWouldHelp: false,
    ...error,
  },
});

test("accelerators", () => {
  expect(["r", "s", "k", "m", "t", "d", "w"].map(clashKey)).toEqual([
    "replace",
    "skip",
    "keepBoth",
    "merge",
    "retry",
    "retryAsAdmin",
    "wait",
  ]);
  expect(clashKey("R")).toBe("replace");
  expect(clashKey("x")).toBeNull();
});

test("side text", () => {
  expect(describeSide(file, now, "UTC")).toBe("1.2 MB · 14 Dec 09:31");
  expect(describeSide(folder, now, "UTC")).toBe("folder · 14 Dec 09:31");
  expect(describeSide({ ...file, size: 4055 }, now, "UTC")).toBe(
    "3.96 KB · 14 Dec 09:31",
  );
});

test("a clash offers the answers that fit its two sides", () => {
  const clash = (source: ItemInfo, target: ItemInfo): Question => ({
    kind: "clash",
    source,
    target,
  });
  expect(answersFor(clash(file, file))).toEqual([
    "replace",
    "skip",
    "keepBoth",
  ]);
  expect(answersFor(clash(folder, folder))).toEqual([
    "skip",
    "keepBoth",
    "merge",
  ]);
  expect(answersFor(clash(file, folder))).toEqual(["skip", "keepBoth"]);
});

test("a failure offers Retry, Wait when it may pass, and admin when that helps", () => {
  expect(answersFor(failure({}))).toEqual(["skip", "retry"]);
  expect(answersFor(failure({ retryable: true }))).toEqual([
    "skip",
    "retry",
    "wait",
  ]);
  expect(answersFor(failure({ adminWouldHelp: true }))).toEqual([
    "skip",
    "retry",
    "retryAsAdmin",
  ]);
});

test("the question about names counts them and says what each button does", () => {
  const names = (count: number, more: number, moving: boolean) =>
    ({
      kind: "names",
      renames: Array.from({ length: count }, (_, i) => ({
        item: `x${i}.`,
        why: "ends with a dot or a space",
        lookAlike: `x${i}`,
        underscores: `x${i}`,
      })),
      more,
      moving,
    }) as const;
  // Both styles name a device name or a trailing dot alike: no choice to offer.
  expect(nameMapWords(names(1, 0, false))).toEqual({
    title: "“x0.” is a name Windows can't take",
    intro:
      "Files can copy it under a name Windows takes. Nothing is copied until you choose.",
    go: "Copy with this name",
    skip: "Skip it",
    more: null,
    hasStyles: false,
  });
  // The names past the list may differ by style.
  expect(nameMapWords(names(3, 1200, true))).toEqual({
    title: "1,203 names Windows can't take",
    intro:
      "Files can move them under names Windows takes. Nothing is moved until you choose.",
    go: "Move with these names",
    skip: "Skip them",
    more: "And 1,200 more, renamed the same way.",
    hasStyles: true,
  });
  const colon = {
    ...names(1, 0, false),
    renames: [
      {
        item: "a:b.txt",
        why: "holds “:”",
        lookAlike: "a꞉b.txt",
        underscores: "a_b.txt",
      },
    ],
  };
  expect(nameMapWords(colon).hasStyles).toBe(true);
  // The answers are the questions' own, not a clash's or a failure's.
  expect(answersFor(names(2, 0, false))).toEqual(["skip"]);
});

test("the default answer is Retry for a failure that may pass, else Skip", () => {
  expect(defaultAnswer(failure({ retryable: true }))).toBe("retry");
  expect(defaultAnswer(failure({}))).toBe("skip");
  expect(defaultAnswer({ kind: "clash", source: file, target: file })).toBe(
    "skip",
  );
});

test("Del asks about the bin in the item's own name", () => {
  expect(deleteQuestion(1, "a.txt", false, null)).toEqual({
    message: "Delete “a.txt”?",
    detail: "It goes to the recycle bin.",
    confirm: "Delete",
  });
  expect(deleteQuestion(1200, null, false, null)).toEqual({
    message: "Delete these 1,200 items?",
    detail: "They go to the recycle bin.",
    confirm: "Delete",
  });
});

test("a permanent delete says it can't be undone", () => {
  expect(deleteQuestion(1, "a.txt", true, null)).toEqual({
    message: "Delete “a.txt” permanently?",
    detail: "This can't be undone.",
    confirm: "Delete permanently",
  });
  expect(deleteQuestion(1, null, true, null).message).toBe(
    "Delete this item permanently?",
  );
});

test("where the place has no bin, Del offers a permanent delete and says why", () => {
  const why = "only fixed drives have a recycle bin";
  expect(deleteQuestion(2, null, false, why)).toEqual({
    message: `These 2 items can't go to the recycle bin: ${why}. Delete them permanently?`,
    detail: "This can't be undone.",
    confirm: "Delete permanently",
  });
  expect(deleteQuestion(1, "a.txt", false, why).message).toBe(
    `“a.txt” can't go to the recycle bin: ${why}. Delete it permanently?`,
  );
});

test("Properties says where an item is, its size in bytes, what it holds and its dates", () => {
  const folder = {
    count: 1,
    name: "docs",
    isDir: true,
    inFolder: String.raw`C:\work`,
    address: String.raw`C:\work\docs`,
    bytes: 209920,
    folders: 3,
    files: 23,
    createdMs: Date.UTC(2026, 11, 14, 9, 31),
    modifiedMs: Date.UTC(2026, 11, 20, 18, 5),
    accessedMs: null,
    stopped: null,
  };
  expect(propertiesTitle(folder)).toBe("docs");
  expect(propertiesRows(folder, "UTC")).toEqual([
    ["In", String.raw`C:\work`],
    ["Address", String.raw`C:\work\docs`],
    ["Size", "205 KB (209,920 bytes)"],
    ["Contains", "3 folders, 23 files"],
    ["Created", "2026-12-14 09:31"],
    ["Modified", "2026-12-20 18:05"],
  ]);
});

test("several items are counted together, and a small size is said once", () => {
  const several = {
    count: 2,
    name: null,
    isDir: false,
    inFolder: String.raw`C:\work`,
    address: null,
    bytes: 7,
    folders: 1,
    files: 2,
    createdMs: null,
    modifiedMs: null,
    accessedMs: null,
    stopped: "Stopped at 16 levels deep",
  };
  expect(propertiesTitle(several)).toBe("2 items");
  expect(propertiesRows(several, "UTC")).toEqual([
    ["In", String.raw`C:\work`],
    ["Size", "7 bytes"],
    ["Contains", "1 folder, 2 files"],
  ]);
});

test("What is holding this? names each program, or says how far the check went", () => {
  expect(heldTitle(1, "a.txt")).toBe("What is holding “a.txt”?");
  expect(heldTitle(1200, null)).toBe("What is holding 1,200 items?");
  const held = (
    checked: "files" | "folders" | "remote",
    holders: { pid: number; name: string }[] = [],
  ) => ({ checked, holders });
  expect(
    heldAnswer(held("files", [{ pid: 4120, name: "Excel" }]), 1, "a.txt"),
  ).toEqual({
    holders: ["Excel (PID 4120)"],
    message: null,
  });
  const said = (
    h: ReturnType<typeof held>,
    count: number,
    name: string | null,
  ) => heldAnswer(h, count, name).message;
  expect(said(held("files"), 1, "a.txt")).toBe("Nothing holds “a.txt”.");
  expect(said(held("files"), 3, null)).toBe("Nothing holds these 3 items.");
  expect(said(held("folders"), 1, "x")).toBe("No program found holding “x”.");
  expect(said(held("folders"), 2, null)).toBe(
    "No program found holding these 2 items.",
  );
  expect(said(held("remote"), 1, "x")).toBe(
    "“x” is remote. Windows can't tell who holds it.",
  );
  expect(said(held("remote"), 2, null)).toBe(
    "Some of these 2 items are remote. Windows can't tell who holds them.",
  );
});

const progress = (over: Partial<JobProgress>): JobProgress => ({
  job: 1,
  seq: 2,
  state: "running",
  itemsDone: 0,
  itemsTotal: 0,
  bytesDone: 0,
  bytesTotal: 0,
  current: null,
  question: null,
  error: null,
  summary: null,
  listed: [],
  listedMore: 0,
  ...over,
});

test("a job card says where the job is, how far, and how many more it lists", () => {
  expect(jobCard(progress({ state: "starting" })).state).toBe("Starting…");
  expect(jobCard(progress({ state: "counting" })).state).toBe("Counting…");
  expect(jobCard(progress({ state: "waitingForAnswer" })).state).toBe(
    "Waiting for an answer",
  );
  const running = jobCard(
    progress({
      itemsDone: 3,
      itemsTotal: 1200,
      bytesDone: 425,
      bytesTotal: 1000,
      listedMore: 1150,
    }),
  );
  expect(running).toEqual({
    state: "42%",
    counts: "3 of 1,200 items",
    more: "and 1,150 more",
  });
  const full = progress({
    state: "paused",
    error: {
      code: "too_big",
      message: "Not enough space on E: (needs 4.2 GB, 1.1 GB free).",
      retryable: false,
      adminWouldHelp: false,
    },
  });
  expect(jobCard(full).state).toBe(
    "Paused: Not enough space on E: (needs 4.2 GB, 1.1 GB free).",
  );
});

test("a finished job's note says how it went", () => {
  const done = progress({
    state: "done",
    summary: { itemsDone: 3, itemsSkipped: 1, bytesDone: 0 },
  });
  expect(jobEndText(done, "Copy")).toBe(
    "Copy finished: 3 items done, 1 skipped",
  );
  expect(
    jobEndText(
      progress({
        state: "done",
        summary: { itemsDone: 1, itemsSkipped: 0, bytesDone: 0 },
      }),
      "Move",
    ),
  ).toBe("Move finished: 1 item done");
  const failed = progress({
    state: "failed",
    error: {
      code: "access_denied",
      message: "Windows refused access.",
      retryable: false,
      adminWouldHelp: true,
    },
  });
  expect(jobEndText(failed, "Delete")).toBe(
    "Delete failed: Windows refused access.",
  );
  expect(jobEndText(progress({ state: "cancelled" }), "Copy")).toBe(
    "Copy cancelled",
  );
  expect(jobEndText(progress({ state: "running" }), "Copy")).toBeNull();
});

test("a screen reader hears each job start (Narrator checklist 4)", () => {
  const words = new Map([
    [1, "Copy"],
    [2, "Delete"],
  ]);
  const word = (job: number) => words.get(job);
  const never = () => false;
  const quiet = { heard: new Set<number>(), text: "", count: 0 };
  const one = heardStarts(quiet, [1], word, never);
  expect([one.text, one.count]).toEqual(["Copy started", 1]);
  const both = heardStarts(quiet, [1, 2], word, never);
  expect(both.text).toBe("Copy and Delete started");
  // Only the ones it hasn't heard of yet; nothing new says nothing new.
  expect(heardStarts(one, [1, 2], word, never).text).toBe("Delete started");
  expect(heardStarts(both, [1, 2], word, never).count).toBe(both.count);
});

test("a second job of the same kind is news too", () => {
  // Review B-5: the second copy set the same "Copy started", React kept the text as it
  // was, and Narrator heard nothing.
  const words = new Map([
    [1, "Copy"],
    [2, "Copy"],
  ]);
  const word = (job: number) => words.get(job);
  const never = () => false;
  const first = heardStarts(
    { heard: new Set(), text: "", count: 0 },
    [1],
    word,
    never,
  );
  const ended = heardStarts(first, [], word, never);
  const second = heardStarts(ended, [2], word, never);
  expect(second.text).toBe("Copy started");
  expect(second.count).toBe(first.count + 1);
});

test("jobs running when the window opened aren't news, and a job is named once its word is known", () => {
  const words = new Map<number, string>();
  const word = (job: number) => words.get(job);
  const quiet = { heard: new Set<number>(), text: "", count: 0 };
  // A job another window started before this one opened.
  const opened = heardStarts(quiet, [7], word, (job) => job === 7);
  expect([opened.text, opened.count]).toEqual(["", 0]);
  // This window's copy: its first progress came before its start answered with the
  // word. It waits, rather than being called "Job".
  const early = heardStarts(opened, [7, 8], word, (job) => job === 7);
  expect(early.count).toBe(0);
  words.set(8, "Copy");
  const named = heardStarts(early, [7, 8], word, (job) => job === 7);
  expect([named.text, named.count]).toEqual(["Copy started", 1]);
});

test("a finished job also names what it passed over, when it says", () => {
  const noted = progress({
    state: "done",
    summary: { itemsDone: 2, itemsSkipped: 1, bytesDone: 0 },
    error: {
      code: "in_use",
      message: "“a.txt” kept its name. “a.txt” is open in Excel (PID 4120).",
      retryable: false,
      adminWouldHelp: false,
    },
  });
  expect(jobEndText(noted, "Rename")).toBe(
    "Rename finished: 2 items done, 1 skipped. “a.txt” kept its name. “a.txt” is open in Excel (PID 4120).",
  );
});

test("every kind Finished jobs lists reads with a verb of its own", () => {
  const job = {
    id: 1,
    kind: "rename",
    state: "done",
    finishedMs: 0,
    items: 3,
    done: 3,
    skipped: 0,
    failed: null,
    summary: "“a.txt” and 2 more",
  };
  const what = (kind: string, summary: string) =>
    finishedRow({ ...job, kind, summary }).what;
  expect(what("rename", "“a.txt” and 2 more")).toBe(
    "Renamed “a.txt” and 2 more",
  );
  expect(what("new folder", "“Photos”")).toBe("Made the folder “Photos”");
  expect(what("new file", "“notes.txt”")).toBe("Made the file “notes.txt”");
  expect(what("paste picture", "“Picture 1.png”")).toBe(
    "Pasted the picture as “Picture 1.png”",
  );
  expect(what("make shortcuts", "“a.txt - Shortcut.lnk”")).toBe(
    "Made the shortcut “a.txt - Shortcut.lnk”",
  );
  // A kind this version doesn't know still starts the row with a capital.
  expect(what("trim", "“clip.mp4”")).toBe("Trim “clip.mp4”");
});

test("Finished jobs rows name what was done and how it went", () => {
  const job = {
    id: 1,
    kind: "copy",
    state: "done",
    finishedMs: 0,
    items: 3,
    done: 2,
    skipped: 1,
    failed: null,
    summary: "“a.txt” and 2 more",
  };
  expect(finishedRow(job)).toEqual({
    what: "Copied “a.txt” and 2 more",
    how: "3 items · 2 done · 1 skipped",
  });
  expect(
    finishedRow({
      ...job,
      kind: "move",
      state: "failed",
      failed: "Windows refused access.",
    }),
  ).toEqual({
    what: "Moved “a.txt” and 2 more",
    how: "3 items · failed: Windows refused access.",
  });
  expect(
    finishedRow({ ...job, kind: "delete permanently", state: "cancelled" }),
  ).toEqual({
    what: "Deleted permanently “a.txt” and 2 more",
    how: "cancelled job",
  });
  // A sync names its two folders.
  expect(
    finishedRow({ ...job, kind: "sync", summary: "“Work” and “Backup”" }).what,
  ).toBe("Synced “Work” and “Backup”");
  // An extraction names its archives; a compression, the archive it made.
  expect(
    finishedRow({ ...job, kind: "extract", summary: "“pack.zip”" }).what,
  ).toBe("Extracted “pack.zip”");
  expect(
    finishedRow({ ...job, kind: "compress", summary: "“photos.7z”" }).what,
  ).toBe("Compressed into “photos.7z”");
});

test("a big unpack asks first: Skip by default, Extract anyway on E, in plain numbers", () => {
  const big: Question = {
    kind: "bigUnpack",
    archive: "bomb.zip",
    total: 5_905_580_032,
    ratio: 130_000,
  };
  expect(answersFor(big)).toEqual(["skip", "extractAnyway"]);
  expect(defaultAnswer(big)).toBe("skip");
  expect(clashKey("e")).toBe("extractAnyway");
  expect(bigUnpackWords(big.archive, big.total, big.ratio)).toEqual({
    title: "“bomb.zip” unpacks to 5.5 GB",
    message:
      "That's 130,000 times its size, as an archive made to fill a disk would be.",
  });
  // Asked for its size alone: nothing said of a bomb.
  expect(bigUnpackWords("films.7z", 26_843_545_600, 1).message).toBe(
    "Make sure there's room for it first.",
  );
});

test("a question takes one deliberate answer: no held key, no click from before it showed", () => {
  const press = { isRepeat: false, shownMs: 400, isAnswered: false };
  expect(mayAnswer(press)).toBe(true);
  expect(mayAnswer({ ...press, isRepeat: true })).toBe(false);
  expect(mayAnswer({ ...press, shownMs: 120 })).toBe(false);
  expect(mayAnswer({ ...press, isAnswered: true })).toBe(false);
});

test("a running job can be paused, a paused one goes on, and any can be cancelled", () => {
  expect(jobCardButtons(progress({ state: "running" }), "Copy")).toEqual([
    "pause",
    "cancel",
  ]);
  expect(jobCardButtons(progress({ state: "counting" }), "Copy")).toEqual([
    "pause",
    "cancel",
  ]);
  expect(jobCardButtons(progress({ state: "paused" }), "Copy")).toEqual([
    "goOn",
    "cancel",
  ]);
  expect(jobCardButtons(progress({ state: "starting" }), "Copy")).toEqual([
    "cancel",
  ]);
  expect(
    jobCardButtons(progress({ state: "waitingForAnswer" }), "Copy"),
  ).toEqual(["cancel"]);
});

test("a batch rename offers no Pause: its items would wait under temporary names", () => {
  expect(jobCardButtons(progress({ state: "running" }), "Rename")).toEqual([
    "cancel",
  ]);
});

test("a row's path is its folder's and its name, the root and shares included", () => {
  expect(rowPath(String.raw`C:\Tools`, "setup.exe")).toBe(
    String.raw`C:\Tools\setup.exe`,
  );
  expect(rowPath("C:\\", "setup.exe")).toBe(String.raw`C:\setup.exe`);
  expect(rowPath(String.raw`\\server\share`, "a.bat")).toBe(
    String.raw`\\server\share\a.bat`,
  );
});

test("quitting with jobs running says how many stop", () => {
  const jobs = (count: number) => ({
    jobs: count,
    unsaved: false,
    programs: 0,
    ink: 0,
  });
  expect(quitQuestion(jobs(1))).toEqual({
    message: "A job is still running. Quit anyway?",
    detail:
      "It stops where it is; an unfinished copy's partial file is listed when Files starts again.",
    confirm: "Quit anyway",
    // Review H9: Cancel has the focus, and Quit anyway takes a deliberate press.
    losesWork: true,
  });
  expect(quitQuestion(jobs(3)).message).toBe(
    "3 jobs are still running. Quit anyway?",
  );
});

test("quitting says what else would be lost: unsaved text, terminal programs", () => {
  expect(quitQuestion({ jobs: 0, unsaved: true, programs: 0, ink: 0 })).toEqual(
    {
      message: "The text editor has unsaved changes. Quit anyway?",
      detail: "Its changes are lost.",
      confirm: "Quit anyway",
      losesWork: true,
    },
  );
  expect(
    quitQuestion({ jobs: 0, unsaved: false, programs: 2, ink: 0 }).message,
  ).toBe("2 programs are running in terminals. Quit anyway?");
  const all = quitQuestion({ jobs: 1, unsaved: true, programs: 1, ink: 0 });
  expect(all.message).toBe(
    "A job is still running; the text editor has unsaved changes; a program is running in the terminal. Quit anyway?",
  );
  expect(all.detail).toContain("Its changes are lost.");
  expect(all.detail).toContain("The program ends with Files.");
});

test("quitting says when a PDF holds ink not saved yet, and that Quit anyway saves it", () => {
  // Review H1: Exit, the tray's Exit, --exit and Switch dropped it without a word.
  expect(
    quitQuestion({ jobs: 0, unsaved: false, programs: 0, ink: 1 }),
  ).toEqual({
    message: "A PDF has ink that isn't saved yet. Quit anyway?",
    detail: "Files saves it first; ink that can't be saved is lost.",
    confirm: "Quit anyway",
    losesWork: true,
  });
  expect(
    quitQuestion({ jobs: 0, unsaved: false, programs: 0, ink: 3 }).message,
  ).toBe("3 PDFs have ink that isn't saved yet. Quit anyway?");
});

test("closing a window with programs in its terminals says they end with it", () => {
  // Review H10: Cancel keeps the window, and has the focus.
  expect(closeWindowQuestion(1)).toEqual({
    message:
      "A program is running in this window's terminal. Close the window anyway?",
    detail: "The program ends with the window.",
    confirm: "Close anyway",
    losesWork: true,
  });
  const two = closeWindowQuestion(2);
  expect(two.message).toBe(
    "2 programs are running in this window's terminals. Close the window anyway?",
  );
  expect(two.detail).toBe("The programs end with the window.");
});

/** Steps that record what Switch did; `answers` answer its questions in turn. */
function switchSteps(answers: boolean[], switched: QuitAsked | null) {
  const done = {
    calls: [] as boolean[],
    asked: [] as string[],
    said: [] as string[],
    kept: 0,
  };
  const steps: SwitchSteps = {
    switchNow: async (quitAnyway) => {
      done.calls.push(quitAnyway);
      return { status: "ok", data: quitAnyway ? null : switched };
    },
    confirm: async (question) => {
      done.asked.push(question.message);
      return answers.shift() ?? false;
    },
    notify: (message) => {
      done.said.push(message);
    },
    keep: async () => {
      done.kept++;
    },
  };
  return { steps, done };
}

test("Switch asks Exit's question first; Cancel arms nothing and keeps the launch here", async () => {
  const unsaved = { jobs: 0, unsaved: true, programs: 0, ink: 0 };
  const cancelled = switchSteps([false], unsaved);
  await switchToCopy(cancelled.steps);
  expect(cancelled.done.asked).toEqual([
    "The text editor has unsaved changes. Quit anyway?",
  ]);
  // Rust arms a switch only when called with Quit anyway: Cancel keeps everything, and
  // the copy launched isn't lost: this Files does what it was launched for (review H6).
  expect(cancelled.done.calls).toEqual([false]);
  expect(cancelled.done.kept).toBe(1);
  const quit = switchSteps([true], unsaved);
  await switchToCopy(quit.steps);
  expect(quit.done.calls).toEqual([false, true]);
  expect(quit.done.said).toEqual([]);
  expect(quit.done.kept).toBe(0);
});

test("a Switch refused says why, and asks nothing", async () => {
  const refused = switchSteps([true], null);
  refused.steps.switchNow = async () => ({
    status: "error" as const,
    error: { message: "A recording is running. Stop it, then switch." },
  });
  await switchToCopy(refused.steps);
  expect(refused.done.asked).toEqual([]);
  expect(refused.done.said).toEqual([
    "A recording is running. Stop it, then switch.",
  ]);
});

test("the stale-copy question: Keep does the launch here, Switch goes to Switch", async () => {
  const message = "Another copy of Files was started.";
  const kept = switchSteps([false], null);
  await answerStaleCopy(message, kept.steps);
  expect(kept.done.asked).toEqual([message]);
  expect(kept.done.kept).toBe(1);
  expect(kept.done.calls).toEqual([]);
  const switched = switchSteps([true], null);
  await answerStaleCopy(message, switched.steps);
  expect(switched.done.calls).toEqual([false]);
  expect(switched.done.kept).toBe(0);
});

test("partial files left from last time are counted, with their size", () => {
  expect(
    partialsQuestion([{ path: "C:\\t\\a.txt.files-partial", size: 1536 }])
      .message,
  ).toBe(
    "A copy didn't finish last time: its partial file (1.50 KB) is still there.",
  );
  expect(
    partialsQuestion([
      { path: "a", size: 1024 },
      { path: "b", size: 1024 },
    ]).message,
  ).toBe(
    "2 copies didn't finish last time: their partial files (2.00 KB) are still there.",
  );
});
