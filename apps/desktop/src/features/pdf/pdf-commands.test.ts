import { beforeEach, expect, test } from "bun:test";
import { buildKeymap } from "../../commands/keymap";
import { formatSequence, parseSequence } from "../../commands/keys";
import {
  getCommand,
  listCommands,
  resetRegistryForTests,
  titleOf,
} from "../../commands/registry";
import {
  type PdfControls,
  pdfToolbar,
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
  isInking: () => false,
  toggleInk: record("ink"),
  undo: record("undo"),
  redo: record("redo"),
};
let readOnly = false;

beforeEach(() => {
  resetRegistryForTests();
  calls.length = 0;
  readOnly = false;
  registerPdfCommands(controls);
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
