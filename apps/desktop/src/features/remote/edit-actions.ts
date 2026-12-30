// What the remote edit commands do (DESIGN 9.4): Edit fetches a copy and opens it; each
// save goes back through the edit watch in Rust, whose questions and words arrive here as
// events; the Cache dialog lists the copies with Upload again and Delete here.
import { commands, events, type RemoteEditDto } from "../../bindings";
import { frameControls } from "../frame/active-frame";
import { notify } from "../notifications/notes";
import { isLocalFolder } from "../ops/ops-actions";
import { activePane } from "../panes/active-pane";
import { remoteChild } from "./edit-model";
import { isRemoteAddress } from "./net-model";
import { startRemoteJob } from "./remote-ops";

/** Edit (Shift+F4) on a remote file; the words to show when it can't, else null. */
export async function editRemote(address: string): Promise<string | null> {
  const result = await commands.netEdit({ address });
  return result.status === "ok" ? null : result.error.message;
}

/** Whether the active pane's cursor is on a file in a remote folder. */
export function canEditHere(): boolean {
  const pane = activePane();
  if (pane === null || !isRemoteAddress(pane.address())) return false;
  return pane.cursorName() !== null && !pane.cursorIsFolder();
}

/** Edit on the active pane's cursor. */
export async function editAtCursor(): Promise<void> {
  const pane = activePane();
  const name = pane?.cursorName() ?? null;
  if (pane === null || name === null) return;
  const problem = await editRemote(remoteChild(pane.address(), name));
  if (problem !== null) notify(problem);
}

export function isRemotePane(): boolean {
  return isRemoteAddress(activePane()?.address() ?? "");
}

export function canCopyToOther(): boolean {
  const other = frameControls.otherPlace();
  return canEditHere() && other !== null && isLocalFolder(other);
}

/** Copy to other pane: what is chosen on the server fetched into the other pane's folder
 * on this PC, as a job with progress, cancel and a free-space check (review F6, F8). */
export async function copyToOther(): Promise<void> {
  const pane = activePane();
  const folder = frameControls.otherPlace();
  if (pane === null || folder === null) return;
  await pane.whenSelected();
  const items = pane.chosenItems();
  if (items === null) return;
  await startRemoteJob(
    { kind: "download", items, target: folder, mode: "copy" },
    pane.notice,
    () => {},
  );
}

export async function listEdits(): Promise<RemoteEditDto[]> {
  const result = await commands.netEdits();
  return result.status === "ok" ? result.data : [];
}

/** Upload again (a clash it meets is asked in this window); the words to show. */
export async function uploadAgain(edit: RemoteEditDto): Promise<string> {
  const result = await commands.netEditUpload({
    server: edit.server,
    path: edit.path,
  });
  if (result.status === "error") return result.error.message;
  const name = edit.path.split("/").at(-1) ?? edit.path;
  return result.data.state === "clean"
    ? `Uploaded ${name}`
    : `${name} wasn't uploaded; its change is kept on this PC.`;
}

/** Delete here: the copy and its record go; the words to show when it can't. */
export async function deleteHere(edit: RemoteEditDto): Promise<string | null> {
  const result = await commands.netEditDiscard({
    server: edit.server,
    path: edit.path,
  });
  return result.status === "ok" ? null : result.error.message;
}

let isListening = false;

/** The edit watch's words show as notes (its questions arrive through
 * listenToQuestions). Once per window. */
export function listenToEditWatch(): void {
  if (isListening) return;
  isListening = true;
  void events.netNote.listen((e) => notify(e.payload.text));
}
