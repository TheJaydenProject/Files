import { beforeEach, expect, test } from "bun:test";
import { paletteItems } from "../features/palette/palette-model";
import {
  type BooksControls,
  NO_BOOKS_SERVER,
  registerBooksCommands,
} from "./books-commands";
import { buildKeymap } from "./keymap";
import { formatSequence, parseSequence } from "./keys";
import { menuEntries } from "./menus";
import { getCommand, listCommands, resetRegistryForTests } from "./registry";

const CTX = { area: "main" as const };
const calls: string[] = [];
let isShelf = true;
const controls: BooksControls = {
  goToBooks: () => calls.push("go to books"),
  chooseFolder: () => calls.push("books folder"),
  isShelf: () => isShelf,
};

beforeEach(() => {
  resetRegistryForTests();
  calls.length = 0;
  isShelf = true;
  registerBooksCommands(controls);
});

test("Ctrl+B goes to the Books shelf", async () => {
  const keymap = buildKeymap(listCommands(), {});
  const id = keymap.lookup("main", formatSequence(parseSequence("Ctrl+B")));
  expect(id).toBe("places.books");
  await getCommand(id ?? "")?.run(CTX);
  expect(calls).toEqual(["go to books"]);
});

test("server_commands_are_greyed_with_reason", async () => {
  const server = [
    "books.sync",
    "books.connect",
    "books.upload-again",
    "books.delete-here",
  ];
  for (const id of server) {
    const command = getCommand(id);
    expect(command?.enabled?.(CTX), id).toBe(false);
    expect(command?.why?.(CTX), id).toBe(NO_BOOKS_SERVER);
    await command?.run(CTX);
  }
  expect(calls).toEqual([]);
  expect(NO_BOOKS_SERVER).toBe("Needs the books' server, not set up yet.");
  // Books folder… works; all five are in a books pane's menu, greyed items saying why.
  const entries = menuEntries(listCommands(), "pane", CTX, () => []).flatMap(
    (e) => (e.kind === "item" ? [e] : []),
  );
  expect(entries.map((e) => [e.title, e.isEnabled, e.why])).toEqual([
    ["Sync books", false, NO_BOOKS_SERVER],
    ["Connect the books' server", false, NO_BOOKS_SERVER],
    ["Books folder…", true, null],
    ["Upload again", false, NO_BOOKS_SERVER],
    ["Delete here", false, NO_BOOKS_SERVER],
  ]);
  await getCommand("books.folder")?.run(CTX);
  expect(calls).toEqual(["books folder"]);
  // Elsewhere, the pane's menu doesn't offer them.
  isShelf = false;
  expect(menuEntries(listCommands(), "pane", CTX, () => [])).toEqual([]);
});

test("a books pane's row menu offers Upload again and Delete here, greyed", () => {
  // Part II's row menu: "Upload again / Delete here (books panes)".
  const row = () =>
    menuEntries(listCommands(), "row", CTX, () => []).flatMap((e) =>
      e.kind === "item" ? [[e.title, e.isEnabled, e.why]] : [],
    );
  expect(row()).toEqual([
    ["Upload again", false, NO_BOOKS_SERVER],
    ["Delete here", false, NO_BOOKS_SERVER],
  ]);
  // Elsewhere, a row's menu doesn't offer them.
  isShelf = false;
  expect(row()).toEqual([]);
});

test("the palette offers the server commands greyed, saying why", () => {
  const greyed = paletteItems(listCommands(), () => [])
    .filter((i) => i.isEnabled === false)
    .map((i) => [i.title, i.why]);
  expect(greyed).toEqual([
    ["Sync books", NO_BOOKS_SERVER],
    ["Connect the books' server", NO_BOOKS_SERVER],
    ["Upload again", NO_BOOKS_SERVER],
    ["Delete here", NO_BOOKS_SERVER],
  ]);
});
