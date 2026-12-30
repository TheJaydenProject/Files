import { commands } from "../../bindings";
import { notify } from "../notifications/notes";
import { activePane } from "../panes/active-pane";
import type { EditorControls } from "./editor-commands";
import { getStore } from "./editor-store";

/** The editor window's label (Rust's `EDITOR`): one window holds every file. */
export const EDITOR_LABEL = "editor";

/** The editor window's own controls while it's mounted (every control but openChosen). */
export type EditorWindowControls = Omit<EditorControls, "openChosen">;

let active: EditorWindowControls | null = null;

export function setActiveEditor(controls: EditorWindowControls | null): void {
  active = controls;
}

/**
 * An exit question in the editor window ended with Files open: Rust hears again whether a
 * tab holds unsaved changes. "Close without saving" let go of them before the close, and
 * the question held it, so the tabs keep changes Rust would otherwise close without asking.
 */
export function markUnsavedAgain(): void {
  void commands.editorMarkUnsaved({
    unsaved: getStore().tabs.some((t) => t.isChanged),
  });
}

/** F3 in the main window: what is chosen in the pane opens in the editor window. */
async function openChosen(): Promise<void> {
  const pane = activePane();
  if (pane === null) return;
  await pane.whenSelected();
  const items = pane.chosenItems();
  if (items === null) return;
  const result = await commands.editorShow({ items });
  if (result.status === "error") notify(result.error.message);
}

/** Forwards to the editor mounted in this window, so the commands register at start-up. */
export const editorControls: EditorControls = {
  openChosen: () => void openChosen(),
  save: (asNew) => active?.save(asNew),
  saveWithEncoding: () => active?.saveWithEncoding(),
  reopenWithEncoding: () => active?.reopenWithEncoding(),
  reload: () => active?.reload(),
  insertTime: () => active?.insertTime(),
  close: (which) => active?.close(which),
  stepTab: (step) => active?.stepTab(step),
  newText: () => active?.newText(),
  open: () => active?.open(),
  goTo: () => active?.goTo(),
  isFollowing: () => active?.isFollowing() ?? false,
  toggleFollow: () => active?.toggleFollow(),
  find: () => active?.find(),
  findNext: () => active?.findNext(),
  findPrevious: () => active?.findPrevious(),
  isWrapped: () => active?.isWrapped() ?? false,
  toggleWrap: () => active?.toggleWrap(),
  hasMinimap: () => active?.hasMinimap() ?? false,
  toggleMinimap: () => active?.toggleMinimap(),
  openSettings: () => active?.openSettings(),
  textSize: (how) => active?.textSize(how),
  paneShown: () => active?.paneShown() ?? false,
  togglePane: () => active?.togglePane(),
  openFolder: () => active?.openFolder(),
  findFile: () => active?.findFile(),
  searchFolder: () => active?.searchFolder(),
  showsHidden: () => active?.showsHidden() ?? false,
  toggleHidden: () => active?.toggleHidden(),
  switchFocus: () => active?.switchFocus(),
  isFormatOn: () => active?.isFormatOn() ?? false,
  toggleFormat: () => active?.toggleFormat(),
  markdownPreview: (toSide) => active?.markdownPreview(toSide),
  copyJsonPath: () => active?.copyJsonPath(),
  inspectorShown: () => active?.inspectorShown() ?? false,
  toggleInspector: () => active?.toggleInspector(),
  bytesShown: () => active?.bytesShown() ?? false,
  toggleBytes: () => active?.toggleBytes(),
  convertIndent: (to) => active?.convertIndent(to),
  indentWith: () => active?.indentWith(),
  indentsWithSpaces: () => active?.indentsWithSpaces() ?? false,
  toggleExpandtab: () => active?.toggleExpandtab(),
  openPalette: () => active?.openPalette(),
};
