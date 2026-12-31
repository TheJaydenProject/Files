// Performance budgets (DESIGN 3.3, 16) in the built app: cold start (NFR-1), a window
// opened by a launch while Files runs (NFR-2), folders of 1,000 and 1,000,000 entries
// (NFR-3; 100,000 is big-folder.e2e.ts), memory (NFR-5) and the data folder's size
// (NFR-16). The budgets apply only with FILES_PERF=1, on the reference PC; elsewhere the
// numbers are printed.
import { readdirSync, statSync } from "node:fs";
import { join } from "node:path";
import { KNOWN_MISSES, knownMiss } from "../known-misses";
import {
  CONTROL,
  check,
  ENTER,
  RELEASE,
  type Session,
  waitFor,
} from "../webdriver";

const PERF = process.env.FILES_PERF === "1";

/** Runs a PowerShell script, with $env:FILES_E2E_APP set, and parses its JSON output. */
function powershell<T>(app: string, script: string): T {
  const run = Bun.spawnSync(
    ["powershell", "-NoProfile", "-NonInteractive", "-Command", script],
    { env: { ...process.env, FILES_E2E_APP: app } },
  );
  if (run.exitCode !== 0) {
    throw new Error(`PowerShell failed: ${run.stderr.toString()}`);
  }
  return JSON.parse(run.stdout.toString()) as T;
}

/** Finds Files' main process among those running $env:FILES_E2E_APP. */
const FIND_MAIN = `
$all = @(Get-CimInstance Win32_Process)
$ours = @($all | Where-Object { $_.ExecutablePath -eq $env:FILES_E2E_APP })
$main = $ours | Where-Object { $_.CommandLine -notmatch '--capture|--files-admin' } |
  Sort-Object CreationDate | Select-Object -First 1
if (-not $main) { throw 'Files is not running' }
`;

/**
 * Types `folder` into the active pane's address box, as a person would, and waits until
 * its listing is sorted: marks from a listing opened after the key press, not before.
 */
export async function openFolder(
  s: Session,
  folder: string,
  timeoutMs: number,
): Promise<void> {
  const pressed = await s.execute<number>("return performance.now();");
  // Ctrl+L turns the breadcrumbs into the box (Task 1.9). Not WebDriver's clear: it
  // blurs the box afterwards, and leaving the box cancels the edit.
  await press(s, "l", "KeyL", true);
  await waitFor(s, "document.querySelector('.pane-address-input')", 5_000);
  const input = await s.find(".pane-address-input");
  await s.type(input, `${CONTROL}a${RELEASE}${folder}${ENTER}`);
  await waitFor(
    s,
    `window.__filesTest.marks()['listing:open'] > ${pressed} && window.__filesTest.marks()['listing:sorted'] !== undefined`,
    timeoutMs,
  );
}

async function marks(s: Session): Promise<Record<string, number>> {
  return s.execute<Record<string, number>>(
    "return window.__filesTest.marks();",
  );
}

/** NFR-1: from the process starting to the first folder's rows painted. Runs first. */
export async function coldStart(s: Session, app: string): Promise<void> {
  await waitFor(
    s,
    "window.__filesTest && window.__filesTest.marks()['listing:first-rows'] !== undefined",
    15_000,
  );
  const painted = await s.execute<number>(
    "return performance.timeOrigin + window.__filesTest.marks()['listing:first-rows'];",
  );
  const { started } = powershell<{ started: number }>(
    app,
    `${FIND_MAIN}
@{ started = ([DateTimeOffset]$main.CreationDate).ToUnixTimeMilliseconds() } | ConvertTo-Json -Compress`,
  );
  const ms = Math.round(painted - started);
  // A known miss in v1 (NFR-1): held to v1's number plus 10 %, DESIGN's 400 ms beside.
  const cold = knownMiss(ms, KNOWN_MISSES.coldStartMs);
  console.log(`      launch to the first folder painted: ${cold.text}`);
  if (PERF) check(cold.isWithin, `cold start took ${cold.text}`);
}

/** NFR-3 at 1,000 and 1,000,000 entries (make-big-folder output), as each is given. */
export async function folderOpens(s: Session): Promise<void> {
  const small = process.env.FILES_FOLDER_1K;
  if (small === undefined)
    console.log("      1,000: skipped (set FILES_FOLDER_1K)");
  else {
    await openFolder(s, small, 5_000);
    const m = await marks(s);
    const firstPaint =
      (m["listing:first-rows"] ?? Number.NaN) - (m["listing:open"] ?? 0);
    console.log(`      1,000 entries: first paint ${firstPaint.toFixed(0)} ms`);
    if (PERF)
      check(
        firstPaint <= 50,
        `1,000 entries painted after ${firstPaint.toFixed(0)} ms (≤ 50)`,
      );
  }

  const huge = process.env.FILES_FOLDER_1M;
  if (huge === undefined) {
    console.log("      1,000,000: skipped (set FILES_FOLDER_1M)");
    return;
  }
  await s.execute("window.__filesTest.startFrames();");
  await openFolder(s, huge, 60_000);
  const frames = await s.execute<number[]>(
    "return window.__filesTest.takeFrames();",
  );
  const m = await marks(s);
  const complete =
    (m["listing:sorted"] ?? Number.NaN) - (m["listing:open"] ?? 0);
  const worst = Math.max(0, ...frames);
  const status = await s.execute<string>(
    "return document.querySelector('.pane-status').textContent;",
  );
  console.log(
    `      1,000,000 entries: complete in ${complete.toFixed(0)} ms, longest frame ${worst.toFixed(0)} ms of ${frames.length}`,
  );
  check(
    status.includes("/ 1,000,000 files"),
    `the status line reads "${status}"`,
  );
  if (PERF) {
    check(
      complete <= 10_000,
      `1,000,000 entries took ${complete.toFixed(0)} ms (≤ 10,000)`,
    );
    check(worst <= 50, `the page stalled for ${worst.toFixed(0)} ms (≤ 50)`);
  }
}

interface OpenSummary {
  count: number;
  medianMs: number;
  p95Ms: number;
}

/** NFR-2: launches while Files runs open windows; the Diagnostics timer times each. */
export async function warmWindows(s: Session, app: string): Promise<void> {
  const folder = process.env.FILES_FOLDER_1K ?? process.env.TEMP ?? "C:\\";
  // Each new window cascades from the front one, on the screen Files is on.
  for (let i = 0; i < 5; i++) {
    const launch = Bun.spawnSync([app, folder]);
    check(
      launch.exitCode === 0,
      `a launch handing over exited with ${launch.exitCode}`,
    );
    await Bun.sleep(1_000);
  }
  await s.setScriptTimeout(10_000);
  const opens = await s.executeAsync<OpenSummary | null>(
    "const done = arguments[arguments.length - 1];" +
      "window.__TAURI_INTERNALS__.invoke('diagnostics_info').then((info) => done(info.windowOpens));",
  );
  // The windows close again, each from inside, or the data folder's state would bring
  // them back at the next start.
  const main = await s.windowHandle();
  for (const handle of await s.windowHandles()) {
    if (handle === main) continue;
    await s.switchToWindow(handle);
    await s.execute("window.__TAURI_INTERNALS__.invoke('window_close');");
  }
  await s.switchToWindow(main);
  check(
    opens !== null && opens.count >= 5,
    `${opens?.count ?? 0} windows timed, not 5`,
  );
  const { medianMs, p95Ms } = opens as OpenSummary;
  // A known miss in v1 (NFR-2): held to v1's number plus 10 %, DESIGN's 150 ms beside.
  const median = knownMiss(medianMs, KNOWN_MISSES.launchWindowMedianMs);
  console.log(
    `      a window from a launch: median ${median.text}, 95th percentile ${p95Ms} ms`,
  );
  if (PERF)
    check(median.isWithin, `a new window took ${median.text} in the median`);
}

interface Memory {
  main: number;
  helper: number | null;
  webview: number;
  webviewProcesses: number;
}

/** A key as the window hears it: Files' commands listen on the window. */
function press(s: Session, key: string, code: string, ctrlKey = false) {
  return s.execute(
    `window.dispatchEvent(new KeyboardEvent('keydown', { key: '${key}', code: '${code}', ctrlKey: ${ctrlKey}, bubbles: true }));`,
  );
}

/** NFR-5: private bytes, idle, with three tabs in each of the two panes. */
export async function memory(s: Session, app: string): Promise<void> {
  // An ordinary folder first: a big listing held in the pane isn't "idle".
  const ordinary = process.env.FILES_FOLDER_1K;
  if (ordinary !== undefined) await openFolder(s, ordinary, 10_000);
  for (const pane of [0, 1]) {
    // Tab moves to the other pane.
    if (pane === 1) await press(s, "Tab", "Tab");
    for (let i = 0; i < 2; i++) {
      await press(s, "t", "KeyT", true);
      await Bun.sleep(500);
    }
  }
  const tabs = await s.execute<number>(
    "return document.querySelectorAll('[role=tab]').length;",
  );
  check(tabs >= 6, `${tabs} tabs open, not 2 panes × 3`);
  await Bun.sleep(10_000);
  const mb = powershell<Memory>(
    app,
    `${FIND_MAIN}
$helper = $ours | Where-Object { $_.CommandLine -match '--capture' } | Select-Object -First 1
# WebView2: the browser process Files started and everything under it. A process older
# than Files only names it as parent because Windows reused a dead parent's id.
$tree = @{}; $tree[$main.ProcessId] = $true
do {
  $grew = $false
  foreach ($p in $all) {
    if (-not $tree.ContainsKey($p.ProcessId) -and $tree.ContainsKey($p.ParentProcessId) -and $p.CreationDate -ge $main.CreationDate) {
      $tree[$p.ProcessId] = $true; $grew = $true
    }
  }
} while ($grew)
$web = @($all | Where-Object { $tree.ContainsKey($_.ProcessId) -and $_.Name -eq 'msedgewebview2.exe' })
function Get-PrivateMb($id) {
  $p = Get-Process -Id $id -ErrorAction SilentlyContinue
  if ($p) { [math]::Round($p.PrivateMemorySize64 / 1MB, 1) } else { 0 }
}
$helperMb = $null
if ($helper) { $helperMb = Get-PrivateMb $helper.ProcessId }
$webMb = 0
foreach ($w in $web) { $webMb += Get-PrivateMb $w.ProcessId }
@{ main = Get-PrivateMb $main.ProcessId; helper = $helperMb; webview = $webMb; webviewProcesses = $web.Count } |
  ConvertTo-Json -Compress`,
  );
  console.log(
    `      private bytes, idle with ${tabs} tabs: main ${mb.main} MB, helper ${mb.helper ?? "not running"} MB, WebView2 ${mb.webview.toFixed(0)} MB in ${mb.webviewProcesses} processes`,
  );
  // Back to one tab in each pane and the left pane active, as the specs after this one
  // expect (the IPC round trip reads tab 1).
  for (const pane of [1, 0]) {
    for (let i = 0; i < 2; i++) {
      await press(s, "w", "KeyW", true);
      await Bun.sleep(300);
    }
    if (pane === 1) await press(s, "Tab", "Tab");
  }
  if (PERF) {
    check(mb.helper !== null, "the resident helper isn't running");
    const both = mb.main + (mb.helper ?? 0);
    check(both <= 40, `main and helper hold ${both.toFixed(1)} MB (≤ 40)`);
    check((mb.helper ?? 0) <= 10, `the helper holds ${mb.helper} MB (≤ 10)`);
    // A known miss in v1 (NFR-5's WebView2 share): v1's number plus 10 %, 200 MB beside.
    const web = knownMiss(Math.round(mb.webview), KNOWN_MISSES.webviewMb);
    check(web.isWithin, `WebView2 holds ${web.text}`);
  }
}

function bytesIn(folder: string, skipping: readonly string[]): number {
  let total = 0;
  for (const entry of readdirSync(folder, { withFileTypes: true })) {
    const path = join(folder, entry.name);
    if (entry.isDirectory()) {
      if (!skipping.includes(entry.name)) total += bytesIn(path, []);
    } else total += statSync(path).size;
  }
  return total;
}

/** NFR-16: the data folder, without the cache and the remote files being edited. */
export async function dataFolder(): Promise<void> {
  const home = process.env.FILES_HOME;
  check(home !== undefined, "FILES_HOME isn't set");
  const mb = bytesIn(home as string, ["cache", "remote-edits"]) / 1024 / 1024;
  console.log(`      the data folder holds ${mb.toFixed(2)} MB`);
  if (PERF) check(mb <= 5, `the data folder holds ${mb.toFixed(2)} MB (≤ 5)`);
}
