// What the batch rename commands do (DESIGN Part II "File operations"): the dialog gets
// the chosen items' facts from Rust, and the batch runs as a job Stop renaming cancels.
import {
  commands,
  type JobId,
  type RenameSource,
  type Rule_Serialize as Rule,
} from "../../bindings";
import type { RenameControls } from "../../commands/rename-commands";
import { setOverlay } from "../../overlay";
import { cancelJob, startJobWith, whenJobEnds } from "../ops/jobs";
import { activePane } from "../panes/active-pane";

/** What the open dialog renames, in the pane's order. */
let sources: RenameSource[] = [];
/** The batch that runs now, for Stop renaming. */
let running: JobId | null = null;

export function renameSourcesNow(): RenameSource[] {
  return sources;
}

/**
 * Renames what the rules make of the dialog's items as a job; resolves with why it was
 * refused (nothing would be renamed, a rule broke), or null once the job starts.
 */
export async function runRenames(rules: Rule[]): Promise<string | null> {
  let refusal: string | null = null;
  const job = await startJobWith(
    "Rename",
    (channel) => commands.renameRun({ sources, rules }, channel),
    (message) => {
      refusal = message;
    },
  );
  if (job !== null) {
    running = job;
    void whenJobEnds(job).then(() => {
      if (running === job) running = null;
    });
  }
  return refusal;
}

export const renameControls: RenameControls = {
  canRename: () => (activePane()?.cursorName() ?? null) !== null,
  open: () => {
    const pane = activePane();
    if (pane === null) return;
    void (async () => {
      // The dialog names what Rust renames: every selection change made so far first.
      await pane.whenSelected();
      const items = pane.chosenItems();
      if (items === null) return;
      const result = await commands.renameSources({ items });
      if (result.status === "error") {
        pane.notice(result.error.message);
        return;
      }
      sources = result.data;
      setOverlay("rename");
    })();
  },
  isRenaming: () => running !== null,
  stop: () => {
    if (running !== null) cancelJob(running);
  },
};
