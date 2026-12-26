// What the file-operation commands do in the window: new items, rename and duplicate in
// the source pane.

import { commands, type IpcError_Serialize } from "../../bindings";
import type { OpsControls } from "../../commands/ops-commands";
import { setOverlay } from "../../overlay";
import { activePane } from "../panes/active-pane";
import { startJob, undoLast } from "./jobs";

type Made =
  | { status: "ok"; data: string }
  | { status: "error"; error: IpcError_Serialize };

/** A folder on a drive or a share; This PC and the like take no new items. */
export function canMakeIn(address: string): boolean {
  return /^[A-Za-z]:\\/.test(address) || address.startsWith("\\\\");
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
  duplicate: () => {
    const pane = activePane();
    const name = pane?.cursorName() ?? null;
    if (pane === null || name === null) return;
    const folder = pane.address();
    void startJob({
      kind: "copy",
      sources: [joinPath(folder, name)],
      target: folder,
      mode: "copy",
    });
  },
  // SIMPLIFICATION: undo's words go to the pane's notice line until notifications arrive
  // (Task 3.13).
  undo: (onlyRename) =>
    void undoLast(onlyRename).then((message) => activePane()?.notice(message)),
};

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
