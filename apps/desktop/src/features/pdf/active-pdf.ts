import type { PdfControls } from "./pdf-commands";

let active: PdfControls | null = null;

/** The PDF reader's own controls while it's mounted; other windows have none. */
export function setActivePdf(controls: PdfControls | null): void {
  active = controls;
}

/** Forwards to the reader mounted in this window, so the commands can be registered at start-up. */
export const pdfControls: PdfControls = {
  go: (key) => active?.go(key),
  zoom: (way) => active?.zoom(way),
  isCover: () => active?.isCover() ?? false,
  toggleCover: () => active?.toggleCover(),
  isFullScreen: () => active?.isFullScreen() ?? false,
  toggleFullScreen: () => active?.toggleFullScreen(),
  leave: () => active?.leave(),
  stripShown: () => active?.stripShown() ?? false,
  toggleStrip: () => active?.toggleStrip(),
  keepsZoom: () => active?.keepsZoom() ?? false,
  toggleKeepZoom: () => active?.toggleKeepZoom(),
  isMarked: () => active?.isMarked() ?? false,
  toggleMark: () => active?.toggleMark(),
  rename: () => active?.rename(),
  delete: (permanently) => active?.delete(permanently),
  copyPath: () => active?.copyPath(),
  copy: () => active?.copy(),
  isLinked: () => active?.isLinked() ?? false,
  toggleLink: () => active?.toggleLink(),
  tool: () => active?.tool() ?? "select",
  setTool: (tool) => active?.setTool(tool),
  find: () => active?.find(),
  findAgain: (previous) => active?.findAgain(previous),
  selectAll: () => active?.selectAll(),
  copyAllText: () => active?.copyAllText(),
  contentsShown: () => active?.contentsShown() ?? false,
  toggleContents: () => active?.toggleContents(),
  isReadOnly: () => active?.isReadOnly() ?? false,
  isInking: () => active?.isInking() ?? false,
  toggleInk: () => active?.toggleInk(),
  deleteInk: () => active?.deleteInk(),
  undo: () => active?.undo(),
  redo: () => active?.redo(),
};
