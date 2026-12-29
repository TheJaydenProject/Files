// What the checksum commands do (DESIGN FR-9, B-16): the jobs run in Rust; this keeps
// the ones this window started, so "Stop reading the checksums" can stop them.
import {
  type Algo,
  commands,
  type JobId,
  type ReadWhich,
} from "../../bindings";
import type { ChecksumControls } from "../../commands/checksum-commands";
import { setOverlay } from "../../overlay";
import { activeJobs, cancelJob, startJobWith } from "../ops/jobs";
import { isLocalFolder } from "../ops/ops-actions";
import { activePane } from "../panes/active-pane";

/** The checksum jobs this window started; an ended one leaves when next looked at. */
const reading = new Set<JobId>();
/** The folder Find duplicates looks in, while its dialog is open. */
let duplicatesFolder = "";

function stillReading(): JobId[] {
  const running = new Set(activeJobs().map((p) => p.job));
  for (const job of reading) if (!running.has(job)) reading.delete(job);
  return [...reading];
}

async function read(which: ReadWhich, algos: readonly Algo[]): Promise<void> {
  const pane = activePane();
  if (pane === null) return;
  await pane.whenSelected();
  const tab = pane.tab();
  const job = await startJobWith(
    which === "kept" ? "Checksum check" : "Checksums",
    (channel) =>
      commands.checksumsRead({ tab, which, algos: [...algos] }, channel),
    (message) => pane.notice(message),
  );
  if (job !== null) reading.add(job);
}

async function copy(algo: Algo | null): Promise<void> {
  const pane = activePane();
  if (pane === null) return;
  await pane.whenSelected();
  const items = pane.chosenItems();
  if (items === null) return;
  const job = await startJobWith(
    "Checksums",
    (channel) => commands.checksumsCopy({ items, algo }, channel),
    (message) => pane.notice(message),
  );
  if (job !== null) reading.add(job);
}

export function duplicatesFolderNow(): string {
  return duplicatesFolder;
}

export const checksumControls: ChecksumControls = {
  columns: () => activePane()?.columns() ?? null,
  showsLocalFolder: () => isLocalFolder(activePane()?.address() ?? ""),
  hasRow: () => (activePane()?.cursorName() ?? null) !== null,
  isReading: () => stillReading().length > 0,
  read: (which, algos) => void read(which, algos),
  stop: () => {
    for (const job of stillReading()) cancelJob(job);
  },
  copy: (algo) => void copy(algo),
  findDuplicates: () => {
    const pane = activePane();
    if (pane === null) return;
    duplicatesFolder = pane.address();
    setOverlay("duplicates");
  },
};
