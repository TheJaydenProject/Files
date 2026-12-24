// The design-proving test (DESIGN §16, NFR-3, NFR-4): 100,000 entries list fast and
// scroll smoothly. Timing thresholds apply only with FILES_PERF=1 (the reference PC).
import {
  CONTROL,
  check,
  ENTER,
  RELEASE,
  type Session,
  waitFor,
} from "../webdriver";

const PERF = process.env.FILES_PERF === "1";

export async function bigFolder(s: Session): Promise<void> {
  const folder = process.env.FILES_BIG_FOLDER;
  if (folder === undefined) {
    throw new Error("set FILES_BIG_FOLDER to the make-big-folder output");
  }
  await waitFor(
    s,
    "window.__filesTest && document.querySelector('.pane-address')",
    15_000,
  );
  // Types the path into the address bar, as a person would. Not WebDriver's clear:
  // it blurs the box afterwards, and leaving the box cancels the edit.
  await s.click(await s.find(".pane-address"));
  const input = await s.find(".pane-address-input");
  await s.type(input, `${CONTROL}a${RELEASE}${folder}${ENTER}`);
  await waitFor(
    s,
    "window.__filesTest.marks()['listing:sorted'] !== undefined",
    10_000,
  );

  const marks = await s.execute<Record<string, number>>(
    "return window.__filesTest.marks();",
  );
  const status = await s.execute<string>(
    "return document.querySelector('.pane-status').textContent;",
  );
  check(
    status.includes("100 folders  100,000 files"),
    `the status line reads "${status}"`,
  );
  const open = marks["listing:open"] ?? 0;
  const firstRows = (marks["listing:first-rows"] ?? Number.NaN) - open;
  const sorted = (marks["listing:sorted"] ?? Number.NaN) - open;
  console.log(
    `      first rows ${firstRows.toFixed(0)} ms, fully sorted ${sorted.toFixed(0)} ms`,
  );
  if (PERF) {
    check(
      firstRows <= 150,
      `first rows took ${firstRows.toFixed(0)} ms (≤ 150)`,
    );
    check(sorted <= 1000, `sorting took ${sorted.toFixed(0)} ms (≤ 1,000)`);
  }

  await s.setScriptTimeout(15_000);
  const frames = await s.executeAsync<number[]>(
    "const done = arguments[arguments.length - 1];" +
      "window.__filesTest.holdKey('ArrowDown', 5000, 33).then(done);",
  );
  const cursor = await s.execute<number>(
    "const row = document.querySelector('.pane-row[aria-selected=true]');" +
      "return row ? Number(row.id.replace('pane-row-', '')) : -1;",
  );
  const worst = Math.max(...frames);
  console.log(
    `      held Down for 5 s: cursor at row ${cursor}, worst frame ${worst.toFixed(1)} ms of ${frames.length}`,
  );
  // Where the slow frames fell: one stall reads differently from steady stutter.
  let at = 0;
  const timeline = frames.map((ms) => {
    at += ms;
    return { ms, at };
  });
  const slow = timeline.filter((f) => f.ms > 16.7);
  const top = [...slow].sort((a, b) => b.ms - a.ms).slice(0, 5);
  console.log(
    `      ${slow.length} frames over 16.7 ms; worst: ${top.map((f) => `${f.ms.toFixed(1)} ms at ${(f.at / 1000).toFixed(2)} s`).join(", ") || "none"}`,
  );
  check(cursor > 100, `the cursor only reached row ${cursor}`);
  if (PERF)
    check(worst <= 16.7, `a frame took ${worst.toFixed(1)} ms (≤ 16.7)`);
}
