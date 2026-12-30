import { beforeEach, expect, test } from "bun:test";
import { createDispatcher } from "../../commands/dispatcher";
import { buildKeymap } from "../../commands/keymap";
import { formatSequence, parseSequence } from "../../commands/keys";
import {
  getCommand,
  listCommands,
  resetRegistryForTests,
  titleOf,
} from "../../commands/registry";
import { paletteItems } from "../palette/palette-model";
import {
  type KeyPress,
  type KeyTarget,
  keepsOwnKeys,
  type PdfControls,
  pdfToolbar,
  readerSkipsKey,
  registerPdfCommands,
} from "./pdf-commands";

const CTX = { area: "pdf" as const };
const calls: string[] = [];
const record =
  (name: string) =>
  (...args: unknown[]) => {
    calls.push([name, ...args].join(" "));
  };
const controls: PdfControls = {
  go: record("go"),
  zoom: record("zoom"),
  isCover: () => false,
  toggleCover: record("cover"),
  isFullScreen: () => false,
  toggleFullScreen: record("full-screen"),
  leave: record("leave"),
  stripShown: () => false,
  toggleStrip: record("strip"),
  keepsZoom: () => false,
  toggleKeepZoom: record("keep-zoom"),
  isMarked: () => false,
  toggleMark: record("mark"),
  rename: record("rename"),
  delete: record("delete"),
  copyPath: record("copy-path"),
  copy: record("copy"),
  isLinked: () => false,
  toggleLink: record("link"),
  tool: () => "select",
  setTool: record("tool"),
  find: record("find"),
  findAgain: record("find-again"),
  selectAll: record("select-all"),
  copyAllText: record("copy-all"),
  contentsShown: () => false,
  toggleContents: record("contents"),
  isReadOnly: () => readOnly,
  isInking: () => inking,
  toggleInk: record("ink"),
  deleteInk: record("delete-ink"),
  undo: record("undo"),
  redo: record("redo"),
};
let readOnly = false;
let inking = false;

beforeEach(() => {
  resetRegistryForTests();
  calls.length = 0;
  readOnly = false;
  inking = false;
  registerPdfCommands(controls);
});

/** A key press as the window sees it. */
function press(key: string, more: Partial<KeyPress> = {}): KeyPress {
  return {
    key,
    code: "",
    repeat: false,
    ctrlKey: false,
    altKey: false,
    shiftKey: false,
    metaKey: false,
    isComposing: false,
    ...more,
  };
}

test("ink mode's Delete takes out the selected stroke, never the file", async () => {
  inking = true;
  await getCommand("pdf.delete")?.run(CTX);
  await getCommand("pdf.delete-permanently")?.run(CTX);
  expect(calls).toEqual(["delete-ink", "delete-ink"]);
  // While inking, pdf.js's ink editor has these keys: Del never reaches the file's Delete.
  const inkMode = { isInking: true, hasSelection: false };
  for (const keys of [
    press("Delete"),
    press("Delete", { shiftKey: true }),
    press("Backspace"),
    press("z", { ctrlKey: true }),
    press("y", { ctrlKey: true }),
    press("Z", { ctrlKey: true, shiftKey: true }),
    press("a", { ctrlKey: true }),
  ]) {
    expect(readerSkipsKey(keys, inkMode), keys.key).toBe(true);
  }
  // Arrows, Enter and Space move or act on a selected stroke; with none, they're the
  // reader's still, as are its other keys.
  expect(readerSkipsKey(press("ArrowRight"), inkMode)).toBe(false);
  expect(
    readerSkipsKey(press("ArrowRight"), { isInking: true, hasSelection: true }),
  ).toBe(true);
  expect(readerSkipsKey(press("i"), inkMode)).toBe(false);
  expect(readerSkipsKey(press("Escape"), inkMode)).toBe(false);
  // Not inking, Del is the file's Delete.
  const reading = { isInking: false, hasSelection: false };
  expect(readerSkipsKey(press("Delete"), reading)).toBe(false);
  inking = false;
  calls.length = 0;
  await getCommand("pdf.delete")?.run(CTX);
  expect(calls).toEqual(["delete false"]);
});

test("Esc held down leaves once: its repeats don't close the window mid-save", () => {
  const reading = { isInking: false, hasSelection: false };
  expect(readerSkipsKey(press("Escape", { repeat: true }), reading)).toBe(true);
  expect(readerSkipsKey(press("Escape"), reading)).toBe(false);
});

test("a form field keeps its keys, Del included", () => {
  const target = (tagName: string, more: Partial<KeyTarget> = {}) => ({
    tagName,
    isContentEditable: false,
    closest: () => null,
    ...more,
  });
  for (const tag of ["INPUT", "TEXTAREA", "SELECT"]) {
    expect(keepsOwnKeys(target(tag)), tag).toBe(true);
  }
  expect(keepsOwnKeys(target("DIV", { isContentEditable: true }))).toBe(true);
  // Anything in the PDF's own layer of fields and links: a checkbox takes Space.
  const inLayer = target("SECTION", {
    closest: (selector: string) =>
      selector === ".annotationLayer" ? {} : null,
  });
  expect(keepsOwnKeys(inLayer)).toBe(true);
  expect(keepsOwnKeys(target("DIV"))).toBe(false);
  expect(keepsOwnKeys(null)).toBe(false);
  // In a field, Del never reaches the reader's Delete.
  const dispatcher = createDispatcher(buildKeymap(listCommands(), {}), (id) =>
    calls.push(id),
  );
  expect(dispatcher.handle(press("Delete"), "pdf", true)).toBe(false);
  expect(calls).toEqual([]);
});

test("the reader's commands stay out of the main window's palette", () => {
  expect(paletteItems(listCommands(), () => [])).toEqual([]);
});

test("Part II's PDF keys run the reader's commands", async () => {
  const keymap = buildKeymap(listCommands(), {});
  const run = async (keys: string) => {
    const id = keymap.lookup("pdf", formatSequence(parseSequence(keys)));
    expect(id, keys).toBeDefined();
    await getCommand(id ?? "")?.run(CTX);
  };
  for (const keys of [
    "Left",
    "Right",
    "PageUp",
    "PageDown",
    "Home",
    "End",
    "=",
    "+",
    "-",
    "0",
    "F",
    "1",
    "Ctrl+=",
    "Ctrl+-",
    "Ctrl+0",
    "B",
    "F11",
    "Enter",
    "Esc",
    "T",
    "K",
    "Space",
    "F2",
    "Del",
    "Shift+Del",
    "Ctrl+Shift+C",
    "Ctrl+C",
    "L",
    "H",
    "V",
    "Ctrl+F",
    "F3",
    "Shift+F3",
    "Ctrl+A",
    "Ctrl+Shift+A",
    "F4",
    "I",
    "Ctrl+Z",
    "Ctrl+Y",
    "Ctrl+Shift+Z",
  ]) {
    await run(keys);
  }
  expect(calls).toEqual([
    "go Left",
    "go Right",
    "go PageUp",
    "go PageDown",
    "go Home",
    "go End",
    "zoom in",
    "zoom in",
    "zoom out",
    "zoom fit",
    "zoom fit",
    "zoom actual",
    "zoom in",
    "zoom out",
    "zoom fit",
    "cover",
    "full-screen",
    "full-screen",
    "leave",
    "strip",
    "keep-zoom",
    "mark",
    "rename",
    "delete false",
    "delete true",
    "copy-path",
    "copy",
    "link",
    "tool hand",
    "tool select",
    "find",
    "find-again false",
    "find-again true",
    "select-all",
    "copy-all",
    "contents",
    "ink",
    "undo",
    "redo",
    "redo",
  ]);
  expect(keymap.conflicts).toEqual([]);
});

test("F3 and Shift+F3 still find while the find box has the typing", () => {
  const keymap = buildKeymap(listCommands(), {});
  expect(keymap.inFields("pdf.find-next")).toBe(true);
  expect(keymap.inFields("pdf.find-previous")).toBe(true);
  // Everything else the box keeps for its text, Enter and the letters included.
  expect(keymap.inFields("pdf.full-screen")).toBe(false);
  expect(keymap.inFields("pdf.hand")).toBe(false);
});

test("ink_is_disabled_on_read_only_places", async () => {
  readOnly = true;
  const ink = getCommand("pdf.ink");
  expect(ink?.enabled?.(CTX)).toBe(false);
  // The button says why before anything is drawn (Part II Gotcha 4).
  expect(ink === undefined ? "" : titleOf(ink, CTX)).toBe(
    "Ink can't be saved here: this place is read-only.",
  );
  await ink?.run(CTX);
  expect(calls).toEqual([]);
  readOnly = false;
  expect(ink?.enabled?.(CTX)).toBe(true);
  expect(ink === undefined ? "" : titleOf(ink, CTX)).toBe("Ink");
});

test("the toolbar is in Part II's order", () => {
  const titles = (inking: boolean) =>
    pdfToolbar(listCommands(), inking).map((c) => c.short ?? titleOf(c, CTX));
  // While inking, Undo and Redo follow Ink (69.01, 69.02).
  const inked = titles(true);
  expect(inked.slice(inked.indexOf("Ink"), inked.indexOf("Ink") + 3)).toEqual([
    "Ink",
    "Undo",
    "Redo",
  ]);
  expect(titles(false)).toEqual([
    "Previous page",
    "Next page",
    "Zoom in",
    "Zoom out",
    "Fit",
    "Hand",
    "Select",
    "Find",
    "Copy all text",
    "Contents",
    "Cover alone",
    "Ink",
    "Full screen",
    "Strip",
    "Keep zoom",
    "Mark",
    "Rename",
    "Delete",
    "Copy path",
    "Copy",
    "Link to pane",
  ]);
  // Its slots are Part II's own where it gives them.
  expect(getCommand("pdf.previous")?.bar).toBe(10.5);
  expect(getCommand("pdf.next")?.bar).toBe(20.5);
  expect(getCommand("pdf.cover")?.bar).toBe(68);
  expect(
    ["pdf.hand", "pdf.select", "pdf.find", "pdf.copy-all", "pdf.contents"].map(
      (id) => getCommand(id)?.bar,
    ),
  ).toEqual([62, 64, 65, 65.5, 66]);
  expect(
    ["pdf.ink", "pdf.undo", "pdf.redo"].map((id) => getCommand(id)?.bar),
  ).toEqual([69, 69.01, 69.02]);
});
