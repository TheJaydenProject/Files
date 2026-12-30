import { beforeEach, expect, test } from "bun:test";
import { buildKeymap } from "../../commands/keymap";
import {
  getCommand,
  listCommands,
  resetRegistryForTests,
  titleOf,
} from "../../commands/registry";
import { type ByteControls, registerByteCommands } from "./byte-commands";

let calls: string[] = [];
beforeEach(() => {
  resetRegistryForTests();
  calls = [];
  const controls = new Proxy({} as ByteControls, {
    get:
      (_target, name) =>
      (...args: unknown[]) => {
        calls.push([String(name), ...args.map(String)].join(" "));
        return false;
      },
  });
  registerByteCommands(controls);
});

test("the byte view's keys (Part II) run its commands in the bytes area", () => {
  const map = buildKeymap(listCommands(), {});
  const want: [string, string][] = [
    ["Insert", "bytes.insert-mode"],
    ["Ctrl+F2", "bytes.bookmark"],
    ["F2", "bytes.next-bookmark"],
    ["Shift+F2", "bytes.previous-bookmark"],
    ["F7", "bytes.next-difference"],
    ["Shift+F7", "bytes.previous-difference"],
  ];
  for (const [keys, id] of want) {
    expect(`${keys} ${map.lookup("bytes", keys)}`).toBe(`${keys} ${id}`);
  }
  void getCommand("bytes.next-difference")?.run({ area: "bytes" });
  expect(calls).toEqual(["stepDifference 1"]);
});

test("Fill, Save range, Compare and every Copy as form are commands", () => {
  const titles = listCommands()
    .filter((c) => c.areas.includes("bytes"))
    .map((c) => titleOf(c, { area: "bytes" }));
  for (const title of [
    "Fill with zeros",
    "Save range as…",
    "Compare with…",
    "Copy as hex",
    "Copy as C array",
    "Copy as Rust array",
    "Copy as Python bytes",
    "Copy as base64",
    "Copy as text column",
  ]) {
    expect(titles).toContain(title);
  }
  void getCommand("bytes.copy-c-array")?.run({ area: "bytes" });
  expect(calls).toEqual(["copyAs cArray"]);
});
