import { expect, test } from "bun:test";
import type { Area, Command } from "../../commands/registry";
import { type PaletteItem, paletteItems, rankCommands } from "./palette-model";

test("the palette's commands are the ones whose `when` holds as it opens", () => {
  let isHere = false;
  const commands: Command[] = [
    { id: "a", on: "tab", areas: ["main"], title: "Always", run: () => {} },
    {
      id: "b",
      on: "tab",
      areas: ["main"],
      title: "Only here",
      when: () => isHere,
      run: () => {},
    },
    {
      id: "c",
      on: "tab",
      areas: ["main"],
      title: "Menus only",
      palette: false,
      run: () => {},
    },
  ];
  const keysFor = (id: string) => (id === "a" ? ["Ctrl+A"] : []);
  const ids = () => paletteItems(commands, keysFor).map((i) => i.id);
  expect(ids()).toEqual(["a"]);
  isHere = true;
  expect(ids()).toEqual(["a", "b"]);
  expect(paletteItems(commands, keysFor)[0]?.keys).toBe("Ctrl+A");
});

test("a window's palette lists the commands of its key area", () => {
  const commands: Command[] = [
    { id: "m", on: "window", areas: ["main"], title: "Main", run: () => {} },
    {
      id: "e",
      on: "window",
      areas: ["editor", "bytes"],
      title: (c) => `In ${c.area}`,
      run: () => {},
    },
    { id: "b", on: "window", areas: ["bytes"], title: "Bytes", run: () => {} },
  ];
  const rows = (area?: Area) =>
    paletteItems(commands, () => [], area).map((i) => `${i.id} ${i.title}`);
  expect(rows("bytes")).toEqual(["e In bytes", "b Bytes"]);
  expect(rows("editor")).toEqual(["e In editor"]);
  // The main window's palette lists none of the text editor's commands, which do
  // nothing there.
  expect(rows()).toEqual(["m Main"]);
});

test("a greyed command shows greyed in the palette, with its reason", () => {
  const commands: Command[] = [
    { id: "a", on: "tab", areas: ["main"], title: "Works", run: () => {} },
    {
      id: "b",
      on: "tab",
      areas: ["main"],
      title: "Sync books",
      enabled: () => false,
      why: () => "Needs the books' server, not set up yet.",
      run: () => {},
    },
    {
      id: "c",
      on: "tab",
      areas: ["main"],
      title: "Greyed",
      enabled: () => false,
      run: () => {},
    },
  ];
  expect(
    paletteItems(commands, () => []).map((i) => [i.title, i.isEnabled, i.why]),
  ).toEqual([
    ["Works", true, null],
    ["Sync books", false, "Needs the books' server, not set up yet."],
    ["Greyed", false, null],
  ]);
});

const items: PaletteItem[] = [
  { id: "settings.open", title: "Settings", keys: "Ctrl+," },
  { id: "app.exit", title: "Exit Files", keys: "Ctrl+Shift+Q" },
  { id: "palette.open", title: "Command palette", keys: "Ctrl+Shift+P" },
];

test("empty query lists recent commands first", () => {
  expect(rankCommands("", items, ["app.exit"])[0]?.id).toBe("app.exit");
});

test("empty query lists the rest alphabetically after the recent ones", () => {
  expect(rankCommands("", items, ["settings.open"]).map((i) => i.id)).toEqual([
    "settings.open",
    "palette.open",
    "app.exit",
  ]);
});

test("a query keeps only matches, best first", () => {
  expect(rankCommands("set", items, []).map((i) => i.id)).toEqual([
    "settings.open",
  ]);
  // "Exit" starts with e (+10); "Settings" skips one letter (-1); "Command palette" skips 11.
  expect(rankCommands("e", items, []).map((i) => i.id)).toEqual([
    "app.exit",
    "settings.open",
    "palette.open",
  ]);
});
