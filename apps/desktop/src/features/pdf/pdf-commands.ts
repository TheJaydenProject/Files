import type { KeyEventLike } from "../../commands/keys";
import { type Command, registerCommand } from "../../commands/registry";
import type { MoveKey } from "./pdf-grid";

/** What the PDF reader's commands ask of its window. */
export interface PdfControls {
  go(key: MoveKey): void;
  zoom(way: "in" | "out" | "fit" | "actual"): void;
  isCover(): boolean;
  toggleCover(): void;
  isFullScreen(): boolean;
  toggleFullScreen(): void;
  leave(): void;
  stripShown(): boolean;
  toggleStrip(): void;
  keepsZoom(): boolean;
  toggleKeepZoom(): void;
  isMarked(): boolean;
  toggleMark(): void;
  rename(): void;
  delete(permanently: boolean): void;
  copyPath(): void;
  /** The selected text when there is some, else the file. */
  copy(): void;
  isLinked(): boolean;
  toggleLink(): void;
  /** Hand drags the pages; Select picks text. */
  tool(): "hand" | "select";
  setTool(tool: "hand" | "select"): void;
  /** Opens the find box. */
  find(): void;
  /** The next match, or the previous one. */
  findAgain(previous: boolean): void;
  /** Selects the text of the pages shown. */
  selectAll(): void;
  copyAllText(): void;
  contentsShown(): boolean;
  toggleContents(): void;
  /** Nothing can be saved into the file: Ink is off, and says why. */
  isReadOnly(): boolean;
  isInking(): boolean;
  toggleInk(): void;
  /** Takes out the selected stroke, or the one being drawn. */
  deleteInk(): void;
  undo(): void;
  redo(): void;
}

/** A key press as the reader's window sees it. */
export type KeyPress = KeyEventLike & { repeat: boolean };

/** What a key press was aimed at, as far as the reader asks. */
export interface KeyTarget {
  tagName?: string;
  /** An input's kind: a range is a slider. */
  type?: string;
  isContentEditable?: boolean;
  closest?(selector: string): unknown;
}

/**
 * Whether a key pressed in `target` stays there (final review I5): a text box, a list,
 * an editable part, or anything in the PDF's own layer of form fields and links, where
 * a checkbox takes Space and a multi-line field Enter and the arrows.
 */
export function keepsOwnKeys(target: KeyTarget | null): boolean {
  if (target === null) return false;
  const tag = (target.tagName ?? "").toUpperCase();
  if (tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT") return true;
  if (target.isContentEditable === true) return true;
  return (target.closest?.(".annotationLayer") ?? null) !== null;
}

/** pdf.js's ink editor's keys while inking, whatever else is held. */
const INK_KEYS = new Set(["Delete", "Backspace"]);
/** Its Ctrl keys: select all strokes, undo and redo. */
const INK_CTRL_KEYS = new Set(["a", "z", "y"]);
/** Its keys for a selected stroke: move it, or act on it. */
const INK_SELECTED_KEYS = new Set([
  "ArrowLeft",
  "ArrowRight",
  "ArrowUp",
  "ArrowDown",
  "Enter",
  " ",
]);

/**
 * Whether the reader leaves a key press alone. Esc held down repeats, and a repeat
 * would close the window while the first press saves the ink (final review C1). While
 * inking, pdf.js's ink editor answers its own keys on the window too: Del takes out the
 * selected stroke and never reaches the file's Delete (F38), and Ctrl+Z isn't undone
 * twice.
 */
export function readerSkipsKey(
  e: KeyPress,
  ink: { isInking: boolean; hasSelection: boolean },
): boolean {
  if (e.key === "Escape") return e.repeat;
  if (!ink.isInking) return false;
  if (INK_KEYS.has(e.key)) return true;
  if (e.ctrlKey || e.metaKey) {
    return !e.altKey && INK_CTRL_KEYS.has(e.key.toLowerCase());
  }
  return ink.hasSelection && INK_SELECTED_KEYS.has(e.key);
}

/** Part II Gotcha 4, in Files' words: shown on the Ink button where it can't save. */
export const INK_READ_ONLY =
  "Ink can't be saved here: this place is read-only.";

/**
 * The PDF reader's commands (DESIGN Part II "PDF"), in the reader's own key area. The
 * toolbar slots are Part II's: Previous and Next page at 10.5 and 20.5, zoom, Fit, Cover
 * alone at 68, then the shared tail of Full screen, Strip, Keep zoom, Mark, Rename,
 * Delete, Copy path, Copy and Link to pane, numbered as the image viewer's.
 */
export function registerPdfCommands(controls: PdfControls): void {
  // Every window registers every command; only the reader's own window can run these,
  // so the main window's palette doesn't offer them (final review I3).
  const add = (command: Omit<Command, "on" | "areas">) =>
    registerCommand({
      on: "window",
      areas: ["pdf"],
      palette: false,
      ...command,
    });

  add({
    id: "pdf.previous",
    title: "Previous page",
    keys: ["Left"],
    bar: 10.5,
    run: () => controls.go("Left"),
  });
  add({
    id: "pdf.next",
    title: "Next page",
    keys: ["Right"],
    bar: 20.5,
    run: () => controls.go("Right"),
  });
  add({
    id: "pdf.page-up",
    title: "Up a row or a screen",
    keys: ["PageUp"],
    run: () => controls.go("PageUp"),
  });
  add({
    id: "pdf.page-down",
    title: "Down a row or a screen",
    keys: ["PageDown"],
    run: () => controls.go("PageDown"),
  });
  add({
    id: "pdf.first",
    title: "First page",
    keys: ["Home"],
    run: () => controls.go("Home"),
  });
  add({
    id: "pdf.last",
    title: "Last page",
    keys: ["End"],
    run: () => controls.go("End"),
  });
  add({
    id: "pdf.zoom-in",
    title: "Zoom in",
    keys: ["=", "+", "Ctrl+=", "Ctrl++"],
    bar: 30,
    run: () => controls.zoom("in"),
  });
  add({
    id: "pdf.zoom-out",
    title: "Zoom out",
    keys: ["-", "Ctrl+-"],
    bar: 40,
    run: () => controls.zoom("out"),
  });
  add({
    id: "pdf.fit",
    title: "Fit",
    keys: ["0", "F", "Ctrl+0"],
    bar: 50,
    run: () => controls.zoom("fit"),
  });
  add({
    id: "pdf.actual",
    title: "Actual size",
    keys: ["1"],
    run: () => controls.zoom("actual"),
  });
  add({
    id: "pdf.hand",
    title: "Hand",
    keys: ["H"],
    bar: 62,
    lit: () => controls.tool() === "hand",
    run: () => controls.setTool("hand"),
  });
  add({
    id: "pdf.select",
    title: "Select",
    keys: ["V"],
    bar: 64,
    lit: () => controls.tool() === "select",
    run: () => controls.setTool("select"),
  });
  add({
    id: "pdf.find",
    title: "Find",
    keys: ["Ctrl+F"],
    bar: 65,
    run: () => controls.find(),
  });
  // They work in the find box too, where F3 is what a person presses next.
  add({
    id: "pdf.find-next",
    title: "Next match",
    keys: ["F3"],
    inFields: true,
    run: () => controls.findAgain(false),
  });
  add({
    id: "pdf.find-previous",
    title: "Previous match",
    keys: ["Shift+F3"],
    inFields: true,
    run: () => controls.findAgain(true),
  });
  add({
    id: "pdf.select-all",
    title: "Select all shown text",
    keys: ["Ctrl+A"],
    run: () => controls.selectAll(),
  });
  add({
    id: "pdf.copy-all",
    title: "Copy all text",
    keys: ["Ctrl+Shift+A"],
    bar: 65.5,
    run: () => controls.copyAllText(),
  });
  add({
    id: "pdf.contents",
    title: "Contents",
    keys: ["F4"],
    bar: 66,
    lit: () => controls.contentsShown(),
    run: () => controls.toggleContents(),
  });
  add({
    id: "pdf.cover",
    title: "Cover alone",
    keys: ["B"],
    bar: 68,
    lit: () => controls.isCover(),
    run: () => controls.toggleCover(),
  });
  add({
    id: "pdf.ink",
    title: () => (controls.isReadOnly() ? INK_READ_ONLY : "Ink"),
    keys: ["I"],
    bar: 69,
    enabled: () => !controls.isReadOnly(),
    lit: () => controls.isInking(),
    run: () => {
      if (!controls.isReadOnly()) controls.toggleInk();
    },
  });
  add({
    id: "pdf.undo",
    title: "Undo",
    keys: ["Ctrl+Z"],
    bar: 69.01,
    run: () => controls.undo(),
  });
  add({
    id: "pdf.redo",
    title: "Redo",
    keys: ["Ctrl+Y", "Ctrl+Shift+Z"],
    bar: 69.02,
    run: () => controls.redo(),
  });
  add({
    id: "pdf.full-screen",
    title: "Full screen",
    keys: ["F11", "Enter"],
    bar: 70,
    lit: () => controls.isFullScreen(),
    run: () => controls.toggleFullScreen(),
  });
  add({
    id: "pdf.leave",
    title: "Leave the PDF",
    keys: ["Esc"],
    run: () => controls.leave(),
  });
  add({
    id: "pdf.strip",
    title: "Thumbnail strip",
    short: "Strip",
    keys: ["T"],
    bar: 71,
    lit: () => controls.stripShown(),
    run: () => controls.toggleStrip(),
  });
  add({
    id: "pdf.keep-zoom",
    title: "Keep zoom and position",
    short: "Keep zoom",
    keys: ["K"],
    bar: 72,
    lit: () => controls.keepsZoom(),
    run: () => controls.toggleKeepZoom(),
  });
  add({
    id: "pdf.mark",
    title: "Mark",
    keys: ["Space"],
    bar: 73,
    lit: () => controls.isMarked(),
    run: () => controls.toggleMark(),
  });
  add({
    id: "pdf.rename",
    title: "Rename",
    keys: ["F2"],
    bar: 74,
    run: () => controls.rename(),
  });
  // While inking, Delete takes out the selected stroke: never the file (final review F38).
  add({
    id: "pdf.delete",
    title: () => (controls.isInking() ? "Delete the selected ink" : "Delete"),
    keys: ["Del"],
    bar: 75,
    run: () =>
      controls.isInking() ? controls.deleteInk() : controls.delete(false),
  });
  add({
    id: "pdf.delete-permanently",
    title: () =>
      controls.isInking() ? "Delete the selected ink" : "Delete permanently",
    keys: ["Shift+Del"],
    run: () =>
      controls.isInking() ? controls.deleteInk() : controls.delete(true),
  });
  add({
    id: "pdf.copy-path",
    title: "Copy path",
    keys: ["Ctrl+Shift+C"],
    bar: 76,
    run: () => controls.copyPath(),
  });
  add({
    id: "pdf.copy",
    title: "Copy",
    keys: ["Ctrl+C"],
    bar: 77,
    run: () => controls.copy(),
  });
  add({
    id: "pdf.link",
    title: "Link to pane",
    keys: ["L"],
    bar: 78,
    lit: () => controls.isLinked(),
    run: () => controls.toggleLink(),
  });
}

/** Undo and Redo are ink's: they show on the toolbar only while inking. */
const INK_ONLY = new Set(["pdf.undo", "pdf.redo"]);

/**
 * The PDF reader's toolbar: its commands with a slot, in slot order. The window says
 * whether it's inking: the controls the commands read are set after each render.
 */
export function pdfToolbar(
  commands: readonly Command[],
  inking: boolean,
): Command[] {
  return commands
    .filter(
      (c) =>
        c.bar !== undefined &&
        c.areas.includes("pdf") &&
        (inking || !INK_ONLY.has(c.id)),
    )
    .sort((a, b) => (a.bar ?? 0) - (b.bar ?? 0));
}
