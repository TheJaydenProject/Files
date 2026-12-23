import { expect, test } from "bun:test";
import { type PaletteItem, rankCommands } from "./palette-model";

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
