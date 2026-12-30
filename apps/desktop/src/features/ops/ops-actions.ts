// What the file-operation commands do in the window: new items, rename, duplicate,
// delete and the clipboard in the source pane.

import {
  type ClipboardHolds,
  commands,
  type IpcError_Serialize,
  type Items_Deserialize,
} from "../../bindings";
import type { TabTarget } from "../../commands/frame-commands";
import type { OpsControls } from "../../commands/ops-commands";
import { setOverlay } from "../../overlay";
import { frameControls } from "../frame/active-frame";
import { activePane, mountedPanes } from "../panes/active-pane";
import { isRemoteAddress } from "../remote/net-model";
import { startRemoteJob } from "../remote/remote-ops";
import {
  LOCAL_ONLY_WORDS,
  otherPaneRoute,
  REMOTE_NO_BIN,
  refreshShowing,
} from "../remote/remote-ops-model";
import { isAdminOn, toggleAdmin } from "./admin-mode";
import { askToConfirm } from "./confirm";
import { activeJobs, pasteInto, startJob, undoLast } from "./jobs";
import { deleteQuestion } from "./ops-model";

type Made =
  | { status: "ok"; data: string }
  | { status: "error"; error: IpcError_Serialize };

type Done =
  { status: "ok"; data: null } | { status: "error"; error: IpcError_Serialize };

/**
 * What the clipboard holds, as Rust last said: asked when the window gets the focus and
 * after Files copies or pastes, so the Paste item reads right. Ctrl+V always asks anew.
 */
let holds: ClipboardHolds = "nothing";

export async function refreshClipboard(): Promise<void> {
  holds = await commands.clipboardHolds();
}

/** A folder on a drive or a share; This PC and the like take no new items. */
export function canMakeIn(address: string): boolean {
  return /^[A-Za-z]:\\/.test(address) || address.startsWith("\\\\");
}

/** What the open "What is holding this?" dialog asks about. */
let heldItems: Items_Deserialize | null = null;

export function heldItemsNow(): Items_Deserialize | null {
  return heldItems;
}

/** A folder on this PC's own drives: Windows can tell who holds it. */
export function isLocalFolder(address: string): boolean {
  return /^[A-Za-z]:\\/.test(address);
}

/** Copy to folder… or Move to folder…: which one the open target dialog does. */
let targetMode: "copy" | "move" = "copy";

export function targetModeNow(): "copy" | "move" {
  return targetMode;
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

/** Whether the source pane shows a server's folder, where only some commands work. */
function isServerPane(): boolean {
  return isRemoteAddress(activePane()?.address() ?? "");
}

/** In a server's folder, says what works there instead of `run`. */
function onThisPc(run: () => void): () => void {
  return () => {
    if (isServerPane()) activePane()?.notice(LOCAL_ONLY_WORDS);
    else run();
  };
}

export const opsControls: OpsControls = {
  // New folder works in a server's folder too (review F8); new files are made here.
  canMake: () => canMakeIn(activePane()?.address() ?? "") || isServerPane(),
  hasRow: () => (activePane()?.cursorName() ?? null) !== null,
  newFolder: () =>
    void make((folder) =>
      isRemoteAddress(folder)
        ? commands.netNewFolder({ folder })
        : commands.opsNewFolder({ folder }),
    ),
  newTextFile: onThisPc(
    () =>
      void make((folder) =>
        commands.opsNewFile({ folder, name: null, extension: ".txt" }),
      ),
  ),
  newNamed: onThisPc(() => setOverlay("newFile")),
  rename: () => activePane()?.rename(),
  duplicate: () => void duplicateChosen(),
  delete: (permanently) => void deleteChosen(permanently),
  copy: (isCut) =>
    void withChosen((items) => commands.clipboardCopy({ items, cut: isCut })),
  paste: () => void pasteHere(),
  copyPicture: () =>
    void withChosen((items) => commands.clipboardCopyPicture({ items })),
  copyPaths: () =>
    void withChosen((items) => commands.clipboardCopyPaths({ items })),
  copyFolderPath: (target) => void copyFolderPath(target),
  clipboardHolds: () => holds,
  properties: onThisPc(() => setOverlay("properties")),
  openWith: () => void withChosen((items) => commands.opsOpenWith({ items })),
  filesMenu: () => activePane()?.openFilesMenu(),
  windowsMenu: (at) => void showWindowsMenu(at),
  runPinned: (verb) => void runPinned(verb),
  toOtherPane: (mode) => void toOtherPane(mode),
  toFolder: (mode) => {
    if (isServerPane()) {
      activePane()?.notice(LOCAL_ONLY_WORDS);
      return;
    }
    targetMode = mode;
    setOverlay("target");
  },
  showHolders: onThisPc(() => void showHolders()),
  showFolderHolders: () => {
    const address = activePane()?.address() ?? "";
    if (!isLocalFolder(address)) return;
    heldItems = { kind: "paths", paths: [address] };
    setOverlay("held");
  },
  showsLocalFolder: () => isLocalFolder(activePane()?.address() ?? ""),
  adminIsOn: () => isAdminOn(),
  toggleAdmin: () => void toggleAdmin(),
  canRunAsAdmin: () => isProgram(activePane()?.cursorName() ?? ""),
  runAsAdmin: () => void runAsAdmin(),
  showFinished: () => setOverlay("finished"),
  showJobDetails: () =>
    document.querySelector<HTMLButtonElement>(".job-card button")?.focus(),
  hasJobs: () => activeJobs().length > 0,
  // SIMPLIFICATION: undo's words go to the pane's notice line until notifications arrive
  // (Task 3.13).
  undo: (onlyRename) =>
    void undoLast(onlyRename).then((message) => activePane()?.notice(message)),
};

/**
 * Hands what is selected in the source pane to a clipboard command, `run`, once every
 * selection change has reached Rust; a refusal shows on the pane.
 */
async function withChosen(
  run: (items: Items_Deserialize) => Promise<Done>,
): Promise<void> {
  const pane = activePane();
  if (pane === null) return;
  await pane.whenSelected();
  const items = pane.chosenItems();
  if (items === null) return;
  const result = await run(items);
  if (result.status === "error") pane.notice(result.error.message);
  await refreshClipboard();
}

/**
 * The Windows menu for what is selected (Shift+F10), at `at` or the cursor's row; its
 * Rename comes back here, as Files renames in place.
 */
async function showWindowsMenu(at?: { x: number; y: number }): Promise<void> {
  const pane = activePane();
  if (pane === null) return;
  await pane.whenSelected();
  const items = pane.chosenItems();
  if (items === null) return;
  const point = at ?? pane.cursorPoint();
  const ratio = window.devicePixelRatio;
  const result = await commands.shellMenuShow({
    items,
    x: point.x * ratio,
    y: point.y * ratio,
  });
  if (result.status === "error") pane.notice(result.error.message);
  else if (result.data === "rename") pane.rename();
}

/** A pinned Windows menu entry on what is selected; a slow one is said (B-9). */
async function runPinned(verb: string): Promise<void> {
  const pane = activePane();
  if (pane === null) return;
  await pane.whenSelected();
  const items = pane.chosenItems();
  if (items === null) return;
  const result = await commands.shellPinnedRun({ items, verb });
  // SIMPLIFICATION: on the pane's notice line until notifications arrive (Task 3.13).
  if (result.status === "error") pane.notice(result.error.message);
  else if (result.data !== null) pane.notice(result.data);
}

/** What Run as administrator… starts: programs and scripts Windows runs. */
export function isProgram(name: string): boolean {
  return /\.(exe|msi|bat|cmd|com)$/i.test(name);
}

/**
 * Run as administrator… (DESIGN Part II `admin.choose`): asks first, then starts the
 * program through its own UAC prompt; Files itself stays as it is.
 */
async function runAsAdmin(): Promise<void> {
  const pane = activePane();
  const name = pane?.cursorName() ?? null;
  // Where the program really is: a search result's own folder, not the results place.
  const path = pane?.cursorPath() ?? null;
  if (pane === null || name === null || path === null || !isProgram(name)) {
    return;
  }
  const isWanted = await askToConfirm({
    message: `Run “${name}” as administrator?`,
    detail:
      "Windows asks you first. Files itself doesn't run as administrator.",
    confirm: "Run as administrator",
  });
  if (!isWanted) return;
  // The row the question named, never a selection elsewhere.
  const items = { kind: "paths" as const, paths: [path] };
  const result = await commands.adminRunAs({ items });
  if (result.status === "error") pane.notice(result.error.message);
}

/** What is holding this?: asks about the selection as it stands after every change. */
async function showHolders(): Promise<void> {
  const pane = activePane();
  if (pane === null) return;
  await pane.whenSelected();
  heldItems = pane.chosenItems();
  if (heldItems !== null) setOverlay("held");
}

/**
 * F7 and F8: what is selected copied or moved into the other pane's folder; between a
 * server and this PC, as a remote job (review F8).
 */
async function toOtherPane(mode: "copy" | "move"): Promise<void> {
  const pane = activePane();
  if (pane === null) return;
  const target = frameControls.otherPlace();
  const route = otherPaneRoute(pane.address(), target, mode);
  if (route.kind === "refused" || target === null) {
    pane.notice(route.kind === "refused" ? route.words : "");
    return;
  }
  await pane.whenSelected();
  const items = pane.chosenItems();
  if (items === null) return;
  if (route.kind === "local") {
    await startJob({ kind: "copy", items, target, mode }, pane.notice);
    return;
  }
  // What the server lost (a move) or gained shows once the job ends.
  const name = pane.cursorName();
  const from = pane.address();
  await startRemoteJob(
    { kind: route.kind, items, target, mode },
    pane.notice,
    () => {
      // Each pane showing one of the job's folders reads again, wherever the focus is
      // by now (review G23); after an upload the other pane shows the file sent.
      const showsSent = route.kind === "upload" && name !== null;
      refreshShowing(showsSent ? [from] : [from, target], mountedPanes());
      if (showsSent) frameControls.showFileInOtherPane(target, name);
    },
  );
}

/** Rows dragged out of the source pane: Windows' drag of what is selected. */
export function dragOut(): Promise<void> {
  return withChosen((items) => commands.dragStart({ items }));
}

/** Copy folder path (the tab menu): the tab's folder as text; This PC has no path. */
async function copyFolderPath(target?: TabTarget): Promise<void> {
  const place = frameControls.tabPlace(target);
  if (place === null || !canMakeIn(place)) return;
  const result = await commands.clipboardCopyPaths({
    items: { kind: "paths", paths: [place] },
  });
  if (result.status === "error") activePane()?.notice(result.error.message);
  await refreshClipboard();
}

/** Ctrl+V: files are copied in (moved, after a cut); a picture becomes a file there. */
async function pasteHere(): Promise<void> {
  const pane = activePane();
  if (pane === null) return;
  const folder = pane.address();
  if (isRemoteAddress(folder)) {
    pane.notice(
      "Paste works in folders on this PC. To send files to this server, select them in the other pane and press F7.",
    );
    return;
  }
  if (!canMakeIn(folder)) {
    pane.notice("Nothing can be pasted here.");
    return;
  }
  const result = await pasteInto(folder);
  await refreshClipboard();
  if (result.status === "error") {
    pane.notice(result.error.message);
    return;
  }
  if (result.data.kind === "nothing") {
    pane.notice("There's nothing on the clipboard to paste.");
  } else if (result.data.kind === "picture") {
    await pane.reveal(result.data.name);
  }
}

/** Copies what is selected in the source pane into its own folder, beside itself. */
async function duplicateChosen(): Promise<void> {
  const pane = activePane();
  if (pane === null) return;
  if (isRemoteAddress(pane.address())) {
    pane.notice(LOCAL_ONLY_WORDS);
    return;
  }
  // A copy goes beside its file: one folder's items, not search results from many.
  if (!canMakeIn(pane.address())) {
    pane.notice(
      "Duplicate works in a folder. Ctrl+Shift+Enter goes to a result's folder.",
    );
    return;
  }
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
  // A server has no recycle bin: Del there always asks, and deletes for good.
  const isServer = isRemoteAddress(pane.address());
  const noBin = permanently ? null : isServer ? REMOTE_NO_BIN : pane.noBin();
  const isForGood = permanently || noBin !== null;
  if (isForGood || confirmsDeletes) {
    const question = deleteQuestion(count, name, permanently, noBin);
    if (!(await askToConfirm(question))) return;
  }
  if (isServer) {
    const from = pane.address();
    await startRemoteJob({ kind: "delete", items }, pane.notice, () =>
      refreshShowing([from], mountedPanes()),
    );
    return;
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
