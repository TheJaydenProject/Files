import { expect, test } from "bun:test";
import { buildKeymap } from "./keymap";
import type { Area, Command } from "./registry";

function command(
  id: string,
  keys: string[],
  areas: Area[] = ["main"],
): Command {
  return { id, on: "window", areas, title: id, keys, run: () => {} };
}

const cmds = [
  command("app.exit", ["Ctrl+Shift+Q"]),
  command("palette.open", ["Ctrl+Shift+P", "Ctrl+K"]),
];

test("a user string adds beside defaults", () => {
  expect(buildKeymap(cmds, { "app.exit": "Q" }).keysFor("app.exit")).toEqual([
    "Ctrl+Shift+Q",
    "Q",
  ]);
});

test("a user array replaces defaults", () => {
  const km = buildKeymap(cmds, { "palette.open": ["Ctrl+P"] });
  expect(km.keysFor("palette.open")).toEqual(["Ctrl+P"]);
  expect(km.lookup("main", "Ctrl+K")).toBeUndefined();
});

test("an empty array unbinds", () => {
  expect(
    buildKeymap(cmds, { "app.exit": [] }).lookup("main", "Ctrl+Shift+Q"),
  ).toBeUndefined();
});

test("a user key beats a default key", () => {
  const km = buildKeymap(cmds, { "app.exit": "Ctrl+K" });
  expect(km.lookup("main", "Ctrl+K")).toBe("app.exit");
  expect(km.conflicts).toContainEqual({
    area: "main",
    keys: "Ctrl+K",
    winner: "app.exit",
    winnerKeys: "Ctrl+K",
    loser: "palette.open",
  });
});

test("between user keys the first in the file wins", () => {
  const km = buildKeymap(cmds, { "app.exit": "F2", "palette.open": "F2" });
  expect(km.lookup("main", "F2")).toBe("app.exit");
  expect(km.conflicts).toContainEqual({
    area: "main",
    keys: "F2",
    winner: "app.exit",
    winnerKeys: "F2",
    loser: "palette.open",
  });
});

test("keys are per area", () => {
  const km = buildKeymap(
    [
      command("editor.save", ["Ctrl+S"], ["editor"]),
      command("ops.sync", ["Ctrl+S"], ["main"]),
    ],
    {},
  );
  expect(km.lookup("editor", "Ctrl+S")).toBe("editor.save");
  expect(km.lookup("main", "Ctrl+S")).toBe("ops.sync");
  expect(km.conflicts).toEqual([]);
});

test("between built-in keys a sequence beats a single chord that starts it", () => {
  const km = buildKeymap(
    [command("a.single", ["Ctrl+K"]), command("b.sequence", ["Ctrl+K V"])],
    {},
  );
  expect(km.lookup("main", "Ctrl+K")).toBeUndefined();
  expect(km.isPrefix("main", "Ctrl+K")).toBe(true);
  expect(km.lookup("main", "Ctrl+K V")).toBe("b.sequence");
  expect(km.conflicts).toContainEqual({
    area: "main",
    keys: "Ctrl+K",
    winner: "b.sequence",
    winnerKeys: "Ctrl+K V",
    loser: "a.single",
  });
});

test("a key you set beats a built-in sequence that starts with it", () => {
  const km = buildKeymap(
    [command("a.single", []), command("b.sequence", ["Ctrl+K V"])],
    { "a.single": "Ctrl+K" },
  );
  expect(km.lookup("main", "Ctrl+K")).toBe("a.single");
  expect(km.isPrefix("main", "Ctrl+K")).toBe(false);
  expect(km.lookup("main", "Ctrl+K V")).toBeUndefined();
  expect(km.conflicts).toContainEqual({
    area: "main",
    keys: "Ctrl+K V",
    winner: "a.single",
    winnerKeys: "Ctrl+K",
    loser: "b.sequence",
  });
});

test("between your own overlapping keys the first in the file wins", () => {
  const both = [command("a.single", []), command("b.sequence", [])];
  const singleFirst = buildKeymap(both, {
    "a.single": "Ctrl+K",
    "b.sequence": "Ctrl+K V",
  });
  expect(singleFirst.lookup("main", "Ctrl+K")).toBe("a.single");
  expect(singleFirst.lookup("main", "Ctrl+K V")).toBeUndefined();

  const sequenceFirst = buildKeymap(both, {
    "b.sequence": "Ctrl+K V",
    "a.single": "Ctrl+K",
  });
  expect(sequenceFirst.lookup("main", "Ctrl+K V")).toBe("b.sequence");
  expect(sequenceFirst.lookup("main", "Ctrl+K")).toBeUndefined();
  expect(sequenceFirst.conflicts).toContainEqual({
    area: "main",
    keys: "Ctrl+K",
    winner: "b.sequence",
    winnerKeys: "Ctrl+K V",
    loser: "a.single",
  });
});

test("an unreadable user key is reported, not bound", () => {
  const km = buildKeymap(cmds, { "app.exit": "Ctrl+Banana" });
  expect(km.keysFor("app.exit")).toEqual(["Ctrl+Shift+Q"]);
  expect(km.invalid).toEqual([
    {
      id: "app.exit",
      keys: "Ctrl+Banana",
      message: expect.stringContaining("Banana"),
    },
  ]);
});

test("a list line of only unreadable keys is reported and ignored, not an unbinding", () => {
  // Final review M-1, Review Focus 4: a typo must not take a command's keys away.
  const km = buildKeymap(cmds, { "app.exit": ["Ctrl+Banana"] });
  expect(km.invalid.map((i) => i.keys)).toEqual(["Ctrl+Banana"]);
  expect(km.keysFor("app.exit")).toEqual(["Ctrl+Shift+Q"]);
  // An empty list still unbinds, as DESIGN 7.6 says.
  expect(buildKeymap(cmds, { "app.exit": [] }).keysFor("app.exit")).toEqual([]);
  // One readable key among typos still replaces the command's own.
  const mixed = buildKeymap(cmds, { "app.exit": ["Ctrl+Banana", "Ctrl+Q"] });
  expect(mixed.keysFor("app.exit")).toEqual(["Ctrl+Q"]);
});
