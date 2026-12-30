import type { ByteControls } from "./byte-commands";

/** The byte view's controls, with what the window asks of it beyond the commands. */
export interface ByteViewHandle extends ByteControls {
  /** F5, and after a save: drops the table's edits and reads the file again. */
  reopen(): void;
  /** `replace`: the person said Replace for a file already under the name. */
  submitPrompt(
    kind: "bytes-save-range" | "bytes-compare",
    text: string,
    replace?: boolean,
  ): void;
}

let active: ByteViewHandle | null = null;

/** The byte view shown in this window, or null; its own module, so the main window's
 * registry never loads the editor's code. */
export function setActiveByteView(handle: ByteViewHandle | null): void {
  active = handle;
}

export function activeByteView(): ByteViewHandle | null {
  return active;
}

/** Forwards to the byte view shown, so its commands register at start-up. */
export const byteControls: ByteControls = {
  isInserting: () => active?.isInserting() ?? false,
  toggleInsert: () => active?.toggleInsert(),
  bookmark: () => active?.bookmark(),
  stepBookmark: (step) => active?.stepBookmark(step),
  stepDifference: (step) => active?.stepDifference(step),
  fillZeros: () => active?.fillZeros(),
  saveRange: () => active?.saveRange(),
  compare: () => active?.compare(),
  copyAs: (form) => active?.copyAs(form),
};
