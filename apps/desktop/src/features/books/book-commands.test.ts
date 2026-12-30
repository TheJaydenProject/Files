import { beforeEach, expect, test } from "bun:test";
import { buildKeymap } from "../../commands/keymap";
import { formatSequence, parseSequence } from "../../commands/keys";
import {
  getCommand,
  listCommands,
  registerCommand,
  resetRegistryForTests,
  titleOf,
} from "../../commands/registry";
import { paletteItems } from "../palette/palette-model";
import type { KeyTarget } from "../pdf/pdf-commands";
import {
  type BookControls,
  bookFieldOf,
  bookKeepsKey,
  bookToolbar,
  leaveStep,
  registerBookCommands,
} from "./book-commands";

const CTX = { area: "book" as const };
const calls: string[] = [];
const record =
  (name: string) =>
  (...args: unknown[]) => {
    calls.push([name, ...args].join(" "));
  };
/** What the fake window reports: each toggle's state, for the commands' lit values. */
const state = {
  contents: false,
  columns: 1 as 1 | 2,
  scrolled: false,
  settings: false,
  reading: false,
  fullScreen: false,
  marked: false,
  linked: false,
};
const controls: BookControls = {
  previous: record("previous"),
  next: record("next"),
  left: record("left"),
  right: record("right"),
  start: record("start"),
  end: record("end"),
  textSize: record("text"),
  zoom: record("zoom"),
  contentsShown: () => state.contents,
  toggleContents: record("contents"),
  back: record("back"),
  forward: record("forward"),
  columns: () => state.columns,
  setColumns: record("columns"),
  isScrolled: () => state.scrolled,
  toggleScrolled: record("scrolled"),
  settingsShown: () => state.settings,
  toggleSettings: record("settings"),
  isReadingAloud: () => state.reading,
  readAloud: record("read-aloud"),
  stopReading: record("stop-reading"),
  isFullScreen: () => state.fullScreen,
  toggleFullScreen: record("full-screen"),
  leave: record("leave"),
  isMarked: () => state.marked,
  toggleMark: record("mark"),
  rename: record("rename"),
  delete: record("delete"),
  copyPath: record("copy-path"),
  copy: record("copy"),
  isLinked: () => state.linked,
  toggleLink: record("link"),
};

beforeEach(() => {
  resetRegistryForTests();
  calls.length = 0;
  Object.assign(state, {
    contents: false,
    columns: 1,
    scrolled: false,
    settings: false,
    reading: false,
    fullScreen: false,
    marked: false,
    linked: false,
  });
  registerBookCommands(controls);
});

test("the commands without keys run from the toolbar", async () => {
  for (const id of [
    "book.one-column",
    "book.mark",
    "book.zoom",
    "book.read-aloud",
    "book.stop-reading",
  ]) {
    expect(getCommand(id)?.keys ?? [], id).toEqual([]);
    await getCommand(id)?.run(CTX);
  }
  expect(calls).toEqual([
    "columns 1",
    "mark",
    "zoom",
    "read-aloud",
    "stop-reading",
  ]);
});

test("the toolbar's buttons light up as the window says", () => {
  const lit = () =>
    Object.fromEntries(
      [
        "book.contents",
        "book.one-column",
        "book.two-columns",
        "book.scrolled",
        "book.settings",
        "book.read-aloud",
        "book.full-screen",
        "book.mark",
        "book.link",
      ].map((id) => [id, getCommand(id)?.lit?.(CTX)]),
    );
  expect(Object.values(lit())).toEqual([
    false,
    true,
    false,
    false,
    false,
    false,
    false,
    false,
    false,
  ]);
  Object.assign(state, {
    contents: true,
    columns: 2,
    scrolled: true,
    settings: true,
    reading: true,
    fullScreen: true,
    marked: true,
    linked: true,
  });
  expect(Object.values(lit())).toEqual([
    true,
    false,
    true,
    true,
    true,
    true,
    true,
    true,
    true,
  ]);
});

test("the toolbar holds the books reader's commands only; Zoom only for a comic", () => {
  registerCommand({
    id: "pdf.slot",
    on: "window",
    areas: ["pdf"],
    title: "A PDF button",
    bar: 12,
    run: () => {},
  });
  const ids = (fixedLayout: boolean) =>
    bookToolbar(listCommands(), fixedLayout).map((c) => c.id);
  expect(ids(false)).not.toContain("pdf.slot");
  // A comic's or fixed-layout book's pages zoom: the button follows Fit.
  expect(ids(false)).not.toContain("book.zoom");
  const comic = ids(true);
  expect(
    comic.slice(comic.indexOf("book.fit"), comic.indexOf("book.fit") + 2),
  ).toEqual(["book.fit", "book.zoom"]);
});

test("the reader's commands stay out of the main window's palette", () => {
  expect(paletteItems(listCommands(), () => [])).toEqual([]);
});

test("Esc steps back one thing at a time, from wherever the keys are", () => {
  // It works in a text box, a list or the progress line too.
  expect(buildKeymap(listCommands(), {}).inFields("book.leave")).toBe(true);
  const nothing = {
    prompt: false,
    settings: false,
    contents: false,
    reading: false,
    fullScreen: false,
  };
  expect(leaveStep({ ...nothing, prompt: true, settings: true })).toBe(
    "prompt",
  );
  expect(leaveStep({ ...nothing, settings: true, contents: true })).toBe(
    "settings",
  );
  expect(leaveStep({ ...nothing, contents: true, reading: true })).toBe(
    "contents",
  );
  expect(leaveStep({ ...nothing, reading: true, fullScreen: true })).toBe(
    "reading",
  );
  expect(leaveStep({ ...nothing, fullScreen: true })).toBe("full-screen");
  expect(leaveStep(nothing)).toBe("close");
});

test("a key pressed in a box, a list, the contents or the progress line stays there", () => {
  const target = (tagName: string, more: Partial<KeyTarget> = {}) => ({
    tagName,
    closest: () => null,
    ...more,
  });
  const inside = (selector: string) => (s: string) =>
    s === selector ? {} : null;
  expect(bookFieldOf(target("INPUT", { type: "range" }))).toBe("slider");
  expect(bookFieldOf(target("INPUT", { type: "number" }))).toBe("text");
  expect(bookFieldOf(target("SELECT"))).toBe("text");
  expect(
    bookFieldOf(target("BUTTON", { closest: inside(".book-settings") })),
  ).toBe("text");
  expect(
    bookFieldOf(target("BUTTON", { closest: inside(".book-contents") })),
  ).toBe("list");
  expect(bookFieldOf(target("DIV"))).toBeNull();
  expect(bookFieldOf(null)).toBeNull();
  const key = (k: string) => ({
    key: k,
    code: "",
    ctrlKey: false,
    altKey: false,
    shiftKey: false,
    metaKey: false,
    isComposing: false,
  });
  // The contents keep the keys that move through them and press an entry: Home and
  // End don't jump the book, Space doesn't turn the page.
  for (const k of ["Home", "End", "ArrowDown", "Enter", " "]) {
    expect(bookKeepsKey("list", key(k)), k).toBe(true);
  }
  expect(bookKeepsKey("list", key("F4"))).toBe(false);
  // The progress line keeps the keys that move it.
  expect(bookKeepsKey("slider", key("ArrowRight"))).toBe(true);
  expect(bookKeepsKey("slider", key("Tab"))).toBe(false);
  expect(bookKeepsKey("text", key("ArrowLeft"))).toBe(true);
  expect(bookKeepsKey(null, key("ArrowLeft"))).toBe(false);
});

test("Part II's book keys run the reader's commands", async () => {
  const keymap = buildKeymap(listCommands(), {});
  const run = async (keys: string) => {
    const id = keymap.lookup("book", formatSequence(parseSequence(keys)));
    expect(id, keys).toBeDefined();
    await getCommand(id ?? "")?.run(CTX);
  };
  for (const keys of [
    "PageUp",
    "Shift+Space",
    "PageDown",
    "Space",
    "Left",
    "Right",
    "Home",
    "End",
    "F4",
    "Alt+Left",
    "Alt+Right",
    "2",
    "S",
    "A",
    "Ctrl+=",
    "=",
    "Ctrl+-",
    "-",
    "Ctrl+0",
    "0",
    "F11",
    "Esc",
    "F2",
    "Del",
    "Shift+Del",
    "Ctrl+Shift+C",
    "Ctrl+C",
    "L",
  ]) {
    await run(keys);
  }
  expect(calls).toEqual([
    "previous",
    "previous",
    "next",
    "next",
    "left",
    "right",
    "start",
    "end",
    "contents",
    "back",
    "forward",
    "columns 2",
    "scrolled",
    "settings",
    "text larger",
    "text larger",
    "text smaller",
    "text smaller",
    "text reset",
    "text reset",
    "full-screen",
    "leave",
    "rename",
    "delete false",
    "delete true",
    "copy-path",
    "copy",
    "link",
  ]);
  expect(keymap.conflicts).toEqual([]);
});

test("the toolbar is in Part II's order", () => {
  const labels = bookToolbar(listCommands(), false).map(
    (c) => c.short ?? titleOf(c, CTX),
  );
  expect(labels).toEqual([
    "Previous page",
    "Next page",
    "Larger text",
    "Smaller text",
    "Fit",
    "Contents",
    "1",
    "2",
    "Scrolled",
    "Aa",
    "Read aloud",
    "Mark",
    "Rename",
    "Delete",
    "Copy path",
    "Copy",
    "Link to pane",
  ]);
  expect(
    [
      "book.contents",
      "book.one-column",
      "book.two-columns",
      "book.scrolled",
    ].map((id) => getCommand(id)?.bar),
  ).toEqual([66, 67.1, 67.2, 67.3]);
  // One column is labelled 1 and has no key of its own (Part II).
  expect(getCommand("book.one-column")?.keys ?? []).toEqual([]);
});

test("Read aloud and Stop reading are commands of their own", async () => {
  await getCommand("book.read-aloud")?.run(CTX);
  await getCommand("book.stop-reading")?.run(CTX);
  expect(calls).toEqual(["read-aloud", "stop-reading"]);
  const title = (id: string) => {
    const command = getCommand(id);
    return command === undefined ? "" : titleOf(command, CTX);
  };
  expect([title("book.read-aloud"), title("book.stop-reading")]).toEqual([
    "Read aloud",
    "Stop reading",
  ]);
});
