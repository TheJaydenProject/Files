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
  type BookControls,
  bookToolbar,
  registerBookCommands,
} from "./book-commands";

const CTX = { area: "book" as const };
const calls: string[] = [];
const record =
  (name: string) =>
  (...args: unknown[]) => {
    calls.push([name, ...args].join(" "));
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
  contentsShown: () => false,
  toggleContents: record("contents"),
  back: record("back"),
  forward: record("forward"),
  columns: () => 1,
  setColumns: record("columns"),
  isScrolled: () => false,
  toggleScrolled: record("scrolled"),
  settingsShown: () => false,
  toggleSettings: record("settings"),
  isReadingAloud: () => false,
  readAloud: record("read-aloud"),
  stopReading: record("stop-reading"),
  isFullScreen: () => false,
  toggleFullScreen: record("full-screen"),
  leave: record("leave"),
  isMarked: () => false,
  toggleMark: record("mark"),
  rename: record("rename"),
  delete: record("delete"),
  copyPath: record("copy-path"),
  copy: record("copy"),
  isLinked: () => false,
  toggleLink: record("link"),
};

beforeEach(() => {
  resetRegistryForTests();
  calls.length = 0;
  registerBookCommands(controls);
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
  const labels = bookToolbar(listCommands()).map(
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
