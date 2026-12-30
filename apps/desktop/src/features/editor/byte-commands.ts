import type { CopyAs } from "../../bindings";
import { registerCommand } from "../../commands/registry";

/** What the byte view's commands ask of it. */
export interface ByteControls {
  isInserting(): boolean;
  toggleInsert(): void;
  bookmark(): void;
  stepBookmark(step: 1 | -1): void;
  stepDifference(step: 1 | -1): void;
  fillZeros(): void;
  saveRange(): void;
  compare(): void;
  copyAs(form: CopyAs): void;
}

/**
 * The byte view's keys and commands (Part II "Text editor window"): Insert, Ctrl+F2, F2,
 * Shift+F2, F7, Shift+F7, and Fill with zeros, Save range as…, Compare with… and the Copy
 * as forms, which have no keys of their own.
 */
export function registerByteCommands(controls: ByteControls): void {
  const add = (
    id: string,
    title: string,
    keys: string[] | undefined,
    run: () => void,
  ) =>
    registerCommand({
      id: `bytes.${id}`,
      on: "window",
      areas: ["bytes"],
      title,
      keys,
      run,
    });
  registerCommand({
    id: "bytes.insert-mode",
    on: "window",
    areas: ["bytes"],
    title: "Insert mode",
    keys: ["Insert"],
    lit: () => controls.isInserting(),
    run: () => controls.toggleInsert(),
  });
  add("bookmark", "Bookmark here", ["Ctrl+F2"], () => controls.bookmark());
  add("next-bookmark", "Next bookmark", ["F2"], () => controls.stepBookmark(1));
  add("previous-bookmark", "Previous bookmark", ["Shift+F2"], () =>
    controls.stepBookmark(-1),
  );
  add("next-difference", "Next difference", ["F7"], () =>
    controls.stepDifference(1),
  );
  add("previous-difference", "Previous difference", ["Shift+F7"], () =>
    controls.stepDifference(-1),
  );
  add("fill-zeros", "Fill with zeros", undefined, () => controls.fillZeros());
  add("save-range", "Save range as…", undefined, () => controls.saveRange());
  add("compare", "Compare with…", undefined, () => controls.compare());
  const forms: [string, string, CopyAs][] = [
    ["copy-hex", "Copy as hex", "hex"],
    ["copy-c-array", "Copy as C array", "cArray"],
    ["copy-rust-array", "Copy as Rust array", "rustArray"],
    ["copy-python", "Copy as Python bytes", "pythonBytes"],
    ["copy-base64", "Copy as base64", "base64"],
    ["copy-text", "Copy as text column", "textColumn"],
  ];
  for (const [id, title, form] of forms) {
    add(id, title, undefined, () => controls.copyAs(form));
  }
}
