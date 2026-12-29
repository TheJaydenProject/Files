// What the size commands do (DESIGN FR-8): walks run as jobs in Rust; this keeps the
// ones this window started, asks before a big one (`sizes.ask`), and says afterwards
// what a walk's caps left out.
import {
  commands,
  type JobId,
  type SizesConfig_Serialize as SizesConfig,
} from "../../bindings";
import type { SizesControls } from "../../commands/sizes-commands";
import { askToConfirm } from "../ops/confirm";
import { activeJobs, startJobWith, whenJobEnds } from "../ops/jobs";
import { isLocalFolder, joinPath } from "../ops/ops-actions";
import { type ActivePane, activePane } from "../panes/active-pane";

/** Over this many folders, "Calculate sizes of all folders" asks first. */
const ASK_OVER = 20;

let sizes: SizesConfig = {
  always_on: false,
  max_depth: 16,
  max_entries: 100_000,
};
const counting = new Set<JobId>();

/** `[sizes]` as the settings say now. */
export function setSizesConfig(next: SizesConfig): void {
  sizes = next;
}

export function alwaysOnNow(): boolean {
  return sizes.always_on;
}

function stillCounting(): JobId[] {
  const running = new Set(activeJobs().map((p) => p.job));
  for (const job of counting) if (!running.has(job)) counting.delete(job);
  return [...counting];
}

export function isCounting(): boolean {
  return stillCounting().length > 0;
}

export function stopCounting(): void {
  void commands.sizesStop();
}

/** "C:\" or "D:\": a whole drive's folders. */
function isDriveRoot(address: string): boolean {
  return /^[A-Za-z]:\\$/.test(address);
}

/** The `sizes.ask` question: Part II's "Count the size of N folders? … Stops at …". */
export function askText(folders: number): { message: string; detail: string } {
  return {
    message:
      folders === 1
        ? "Count the size of 1 folder?"
        : `Count the size of ${folders.toLocaleString()} folders?`,
    detail: `Files reads every file in them. Each count stops at ${sizes.max_depth} levels deep or ${sizes.max_entries.toLocaleString()} entries.`,
  };
}

/**
 * Counts in `pane`: its chosen folders, or every folder it shows (asking first when
 * there are many, or the whole drive, unless `quietly`, as "always on" counts).
 */
export async function countIn(
  pane: ActivePane,
  all: boolean,
  quietly = false,
): Promise<void> {
  await pane.whenSelected();
  const items = all ? null : pane.chosenItems();
  if (!all && items === null) return;
  const folders = pane.folderCount();
  if (all && !quietly && (folders > ASK_OVER || isDriveRoot(pane.address()))) {
    const yes = await askToConfirm({ ...askText(folders), confirm: "Count" });
    if (!yes) return;
  }
  const folder = pane.address();
  const job = await startJobWith(
    "Folder sizes",
    (channel) => commands.sizesCalculate({ tab: pane.tab(), items }, channel),
    quietly ? () => {} : (message) => pane.notice(message),
  );
  if (job === null) return;
  counting.add(job);
  await whenJobEnds(job);
  const note = await commands.sizesNote({ folder });
  if (note !== null) pane.notice(note);
}

export const sizesControls: SizesControls = {
  showsLocalFolder: () => isLocalFolder(activePane()?.address() ?? ""),
  cursorIsFolder: () => activePane()?.cursorIsFolder() ?? false,
  isCounting,
  isAlwaysOn: alwaysOnNow,
  calculate: (all) => {
    const pane = activePane();
    if (pane !== null) void countIn(pane, all);
  },
  toggleAlwaysOn: () =>
    void commands.settingsSet({
      key: "sizes.always_on",
      value: { kind: "bool", value: !sizes.always_on },
    }),
  stop: stopCounting,
  showUsage: (of) => {
    const pane = activePane();
    if (pane === null) return;
    const name = pane.cursorName();
    if (of === "row" && name === null) return;
    pane.showUsage(
      of === "row" && name !== null
        ? joinPath(pane.address(), name)
        : pane.address(),
    );
  },
};
