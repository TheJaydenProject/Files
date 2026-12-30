import type { KeyEventLike } from "../../commands/keys";
import { type Command, registerCommand } from "../../commands/registry";
import type { KeyTarget } from "../pdf/pdf-commands";

/** What the books reader's commands ask of its window. */
export interface BookControls {
  previous(): void;
  next(): void;
  left(): void;
  right(): void;
  start(): void;
  end(): void;
  /** Reflowed text larger, smaller, or back to its own size. */
  textSize(way: "larger" | "smaller" | "reset"): void;
  /** A comic's or fixed-layout book's pages: fitted whole, or to the width. */
  zoom(): void;
  contentsShown(): boolean;
  toggleContents(): void;
  back(): void;
  forward(): void;
  columns(): 1 | 2;
  setColumns(columns: 1 | 2): void;
  isScrolled(): boolean;
  toggleScrolled(): void;
  /** The reading settings over the book (`A`). */
  settingsShown(): boolean;
  toggleSettings(): void;
  isReadingAloud(): boolean;
  /** Reads aloud from where the reader is; stops when it's already reading. */
  readAloud(): void;
  stopReading(): void;
  isFullScreen(): boolean;
  toggleFullScreen(): void;
  leave(): void;
  isMarked(): boolean;
  toggleMark(): void;
  rename(): void;
  delete(permanently: boolean): void;
  copyPath(): void;
  /** The selected text when there is some, else the file. */
  copy(): void;
  isLinked(): boolean;
  toggleLink(): void;
}

/** What Esc closes first, as the window is now. */
export function leaveStep(open: {
  prompt: boolean;
  settings: boolean;
  contents: boolean;
  reading: boolean;
  fullScreen: boolean;
}): "prompt" | "settings" | "contents" | "reading" | "full-screen" | "close" {
  if (open.prompt) return "prompt";
  if (open.settings) return "settings";
  if (open.contents) return "contents";
  if (open.reading) return "reading";
  if (open.fullScreen) return "full-screen";
  return "close";
}

/** Where a key press lands in the books reader, as far as the reader's keys go. */
export type BookField = "text" | "slider" | "list" | null;

/**
 * A text box, a list or the reading settings keep every key; the progress line its
 * slider's; the contents the keys that move through them and press an entry.
 */
export function bookFieldOf(target: KeyTarget | null): BookField {
  if (target === null) return null;
  const tag = (target.tagName ?? "").toUpperCase();
  if (tag === "INPUT" && target.type === "range") return "slider";
  if (tag === "INPUT" || tag === "SELECT" || tag === "TEXTAREA") return "text";
  if (target.isContentEditable === true) return "text";
  if ((target.closest?.(".book-settings") ?? null) !== null) return "text";
  if ((target.closest?.(".book-contents") ?? null) !== null) return "list";
  return null;
}

const SLIDER_KEYS = new Set([
  "ArrowLeft",
  "ArrowRight",
  "ArrowUp",
  "ArrowDown",
  "Home",
  "End",
  "PageUp",
  "PageDown",
]);
const LIST_KEYS = new Set([...SLIDER_KEYS, "Enter", " "]);

/** Whether `field` keeps the key from the reader's commands (`inFields` ones still run). */
export function bookKeepsKey(field: BookField, e: KeyEventLike): boolean {
  const plain = !e.ctrlKey && !e.altKey && !e.metaKey;
  if (field === "text") return true;
  if (field === "slider") return plain && SLIDER_KEYS.has(e.key);
  if (field === "list") return plain && LIST_KEYS.has(e.key);
  return false;
}

/**
 * The books reader's commands (DESIGN Part II "Books"), in the reader's own key area.
 * The toolbar slots are Part II's: Previous and Next at 10.5 and 20.5, larger and
 * smaller text, Fit, Contents at 66, One column, Two columns and Scrolled at 67.1 to
 * 67.3, Aa reading settings at 67.5, then the shared tail of Mark, Rename, Delete and
 * the copy and link commands,
 * numbered as the image viewer's. Space turns the page here, so Mark has no key.
 */
export function registerBookCommands(controls: BookControls): void {
  // Every window registers every command; only the reader's own window can run these,
  // so the main window's palette doesn't offer them (final review I3).
  const add = (command: Omit<Command, "on" | "areas">) =>
    registerCommand({
      on: "window",
      areas: ["book"],
      palette: false,
      ...command,
    });

  add({
    id: "book.previous",
    title: "Previous page",
    keys: ["PageUp", "Shift+Space"],
    bar: 10.5,
    run: () => controls.previous(),
  });
  add({
    id: "book.next",
    title: "Next page",
    keys: ["PageDown", "Space"],
    bar: 20.5,
    run: () => controls.next(),
  });
  add({
    id: "book.left",
    title: "Page to the left",
    keys: ["Left"],
    run: () => controls.left(),
  });
  add({
    id: "book.right",
    title: "Page to the right",
    keys: ["Right"],
    run: () => controls.right(),
  });
  add({
    id: "book.start",
    title: "Start of book",
    keys: ["Home"],
    run: () => controls.start(),
  });
  add({
    id: "book.end",
    title: "End of book",
    keys: ["End"],
    run: () => controls.end(),
  });
  add({
    id: "book.larger",
    title: "Larger text",
    keys: ["Ctrl+=", "=", "Ctrl++", "+"],
    bar: 30,
    run: () => controls.textSize("larger"),
  });
  add({
    id: "book.smaller",
    title: "Smaller text",
    keys: ["Ctrl+-", "-"],
    bar: 40,
    run: () => controls.textSize("smaller"),
  });
  add({
    id: "book.fit",
    title: "Fit",
    keys: ["Ctrl+0", "0"],
    bar: 50,
    run: () => controls.textSize("reset"),
  });
  // Part II gives it no key; its button follows Fit while a comic or fixed-layout book
  // is open (final review B-11).
  add({
    id: "book.zoom",
    title: "Zoom (comic and fixed-layout pages, not for a book)",
    short: "Zoom",
    bar: 50.5,
    run: () => controls.zoom(),
  });
  add({
    id: "book.contents",
    title: "Contents",
    keys: ["F4"],
    bar: 66,
    lit: () => controls.contentsShown(),
    run: () => controls.toggleContents(),
  });
  add({
    id: "book.back",
    title: "Back",
    keys: ["Alt+Left"],
    run: () => controls.back(),
  });
  add({
    id: "book.forward",
    title: "Forward",
    keys: ["Alt+Right"],
    run: () => controls.forward(),
  });
  add({
    id: "book.one-column",
    title: "One column",
    short: "1",
    bar: 67.1,
    lit: () => controls.columns() === 1,
    run: () => controls.setColumns(1),
  });
  add({
    id: "book.two-columns",
    title: "Two columns",
    short: "2",
    keys: ["2"],
    bar: 67.2,
    lit: () => controls.columns() === 2,
    run: () => controls.setColumns(2),
  });
  add({
    id: "book.scrolled",
    title: "Scrolled",
    keys: ["S"],
    bar: 67.3,
    lit: () => controls.isScrolled(),
    run: () => controls.toggleScrolled(),
  });
  add({
    id: "book.settings",
    title: "Reading settings",
    short: "Aa",
    keys: ["A"],
    bar: 67.5,
    lit: () => controls.settingsShown(),
    run: () => controls.toggleSettings(),
  });
  add({
    id: "book.read-aloud",
    title: "Read aloud",
    bar: 67.7,
    lit: () => controls.isReadingAloud(),
    run: () => controls.readAloud(),
  });
  add({
    id: "book.stop-reading",
    title: "Stop reading",
    run: () => controls.stopReading(),
  });
  add({
    id: "book.full-screen",
    title: "Full screen",
    keys: ["F11"],
    lit: () => controls.isFullScreen(),
    run: () => controls.toggleFullScreen(),
  });
  // Esc works from any box, list or slider too: it cancels Rename, closes the reading
  // settings or the contents first (leaveStep).
  add({
    id: "book.leave",
    title: "Leave the book",
    keys: ["Esc"],
    inFields: true,
    run: () => controls.leave(),
  });
  add({
    id: "book.mark",
    title: "Mark",
    bar: 73,
    lit: () => controls.isMarked(),
    run: () => controls.toggleMark(),
  });
  add({
    id: "book.rename",
    title: "Rename",
    keys: ["F2"],
    bar: 74,
    run: () => controls.rename(),
  });
  add({
    id: "book.delete",
    title: "Delete",
    keys: ["Del"],
    bar: 75,
    run: () => controls.delete(false),
  });
  add({
    id: "book.delete-permanently",
    title: "Delete permanently",
    keys: ["Shift+Del"],
    run: () => controls.delete(true),
  });
  add({
    id: "book.copy-path",
    title: "Copy path",
    keys: ["Ctrl+Shift+C"],
    bar: 76,
    run: () => controls.copyPath(),
  });
  add({
    id: "book.copy",
    title: "Copy",
    keys: ["Ctrl+C"],
    bar: 77,
    run: () => controls.copy(),
  });
  add({
    id: "book.link",
    title: "Link to pane",
    keys: ["L"],
    bar: 78,
    lit: () => controls.isLinked(),
    run: () => controls.toggleLink(),
  });
}

/** Zoom is a comic's or fixed-layout book's: on the toolbar only while one is open. */
const FIXED_LAYOUT_ONLY = new Set(["book.zoom"]);

/** The books reader's toolbar: its commands with a slot, in slot order. */
export function bookToolbar(
  commands: readonly Command[],
  isFixedLayout: boolean,
): Command[] {
  return commands
    .filter(
      (c) =>
        c.bar !== undefined &&
        c.areas.includes("book") &&
        (isFixedLayout || !FIXED_LAYOUT_ONLY.has(c.id)),
    )
    .sort((a, b) => (a.bar ?? 0) - (b.bar ?? 0));
}
