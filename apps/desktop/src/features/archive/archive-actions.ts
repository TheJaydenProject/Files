// What the archive commands and panes do with archive.password (DESIGN Part II
// "Dialogs"): ask, then hand the password to Rust for what it reads next.
import { commands } from "../../bindings";
import type { ArchiveControls } from "../../commands/archive-commands";
import { activePane } from "../panes/active-pane";
import { archiveParts, isArchiveAddress } from "./archive-model";
import { askPassword } from "./password-queue";

/**
 * Asks for the password of the archive at `file` (saying the last one was wrong when
 * `wasWrong`) and keeps it for what Files reads from it next; false when the person
 * gives up.
 */
export async function givePassword(
  file: string,
  wasWrong: boolean,
): Promise<boolean> {
  const password = await askPassword(file, wasWrong);
  if (password === null) return false;
  await commands.archivePasswordSet({ file, password });
  return true;
}

export const archiveControls: ArchiveControls = {
  isInside: () => isArchiveAddress(activePane()?.address() ?? ""),
  askPassword: () => {
    const pane = activePane();
    const archive = archiveParts(pane?.address() ?? "");
    if (pane === null || archive === null) return;
    void givePassword(archive.file, false).then((given) => {
      if (given) pane.refresh();
    });
  },
};
