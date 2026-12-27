// What the file-operation commands do in the window: new items, rename, duplicate and
// delete in the source pane.

import { commands, type IpcError_Serialize } from "../../bindings";
import type { OpsControls } from "../../commands/ops-commands";
import { setOverlay } from "../../overlay";
import { activePane } from "../panes/active-pane";
import { askToConfirm } from "./confirm";
import { startJob, undoLast } from "./jobs";
import { deleteQuestion } from "./ops-model";

type Made =
  | { status: "ok"; data: string }
  | { status: "error"; error: IpcError_Serialize };

/** A folder on a drive or a share; This PC and the like take no new items. */
export function canMakeIn(address: string): boolean {
  return /^[A-Za-z]:\\/.test(address) || address.startsWith("\\\\");
}

/** `[deleting] confirm`: whether Del asks before the recycle bin; the app sets it. */
let confirmsDeletes = true;

export function setConfirmsDeletes(isOn: boolean): void {
  confirmsDeletes = isOn;
}

export function joinPath(folder: string, name: string): string {
  return folder.endsWith("\\") ? `${folder}${name}` : `${folder}\\${name}`;
}

/** Makes an item in the source pane, puts the cursor on it and opens its name, as Explorer does. */
async function make(create: (folder: string) => Promise<Made>): Promise<void> {
  const pane = activePane();
  if (pane === null) return;
  const result = await create(pane.address());
  if (result.status === "error") {
    pane.notice(result.error.message);
    return;
  }
  await pane.reveal(result.data, "rename");
}

export const opsControls: OpsControls = {
  canMake: () => canMakeIn(activePane()?.address() ?? ""),
  hasRow: () => (activePane()?.cursorName() ?? null) !== null,
  newFolder: () => void make((folder) => commands.opsNewFolder({ folder })),
  newTextFile: () =>
    void make((folder) =>
      commands.opsNewFile({ folder, name: null, extension: ".txt" }),
    ),
  newNamed: () => setOverlay("newFile"),
  rename: () => activePane()?.rename(),
  duplicate: () => void duplicateChosen(),
  delete: (permanently) => void deleteChosen(permanently),
  // SIMPLIFICATION: undo's words go to the pane's notice line until notifications arrive
  // (Task 3.13).
  undo: (onlyRename) =>
    void undoLast(onlyRename).then((message) => activePane()?.notice(message)),
};

/** Copies what is selected in the source pane into its own folder, beside itself. */
async function duplicateChosen(): Promise<void> {
  const pane = activePane();
  if (pane === null) return;
  await pane.whenSelected();
  const items = pane.chosenItems();
  if (items === null) return;
  await startJob(
    { kind: "copy", items, target: pane.address(), mode: "copy" },
    pane.notice,
  );
}

/**
 * Del and Shift+Del (DESIGN Part II): asks first, unless `[deleting] confirm` is off for
 * a delete to the recycle bin; a permanent delete always asks, and so does a place with
 * no bin, offering a permanent delete instead.
 */
async function deleteChosen(permanently: boolean): Promise<void> {
  const pane = activePane();
  if (pane === null) return;
  // The question names what Rust will delete: every selection change made so far first.
  await pane.whenSelected();
  const items = pane.chosenItems();
  if (items === null) return;
  const summary = await commands.opsDescribe({ items });
  if (summary.status === "error") {
    pane.notice(summary.error.message);
    return;
  }
  const { count, name } = summary.data;
  if (count === 0) {
    pane.notice("Nothing is selected.");
    return;
  }
  const noBin = permanently ? null : pane.noBin();
  const isForGood = permanently || noBin !== null;
  if (isForGood || confirmsDeletes) {
    const question = deleteQuestion(count, name, permanently, noBin);
    if (!(await askToConfirm(question))) return;
  }
  await startJob(
    { kind: "delete", items, permanently: isForGood },
    pane.notice,
  );
}

/** Makes the file New… named in the source pane; the error's words when it fails. */
export async function makeNamedFile(name: string): Promise<string | null> {
  const pane = activePane();
  if (pane === null) return null;
  const result = await commands.opsNewFile({
    folder: pane.address(),
    name,
    extension: null,
  });
  if (result.status === "error") return result.error.message;
  await pane.reveal(result.data);
  return null;
}
