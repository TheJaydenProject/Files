import { expect, test } from "bun:test";
import { EDITOR_SETTINGS, valueFor } from "./editor-settings-catalog";

test("every [editor] key has a row, in Part II's five groups", () => {
  const groups: Record<string, string[]> = {};
  for (const row of EDITOR_SETTINGS) {
    groups[row.group] = [...(groups[row.group] ?? []), row.key];
  }
  expect(groups).toEqual({
    Indent: [
      "expandtab",
      "shiftwidth",
      "tabstop",
      "softtabstop",
      "detect_indent",
    ],
    Look: [
      "number",
      "relativenumber",
      "cursorline",
      "wrap",
      "wrap_prose",
      "list",
      "listchars",
      "minimap",
      "pictures",
      "text_size",
      "font",
    ],
    Keys: ["vim", "leader", "vimrc", "ignorecase", "smartcase"],
    Files: [
      "enter",
      "bound",
      "trim_on_save",
      "final_newline",
      "new_eol",
      "bytes_copy",
      "protobuf_descriptors",
    ],
    Bytes: [
      "byteswidth",
      "bytesgroup",
      "bytesoffset",
      "bytestext",
      "bytesupper",
      "bytescolours",
    ],
  });
});

const row = (key: string) => {
  const found = EDITOR_SETTINGS.find((r) => r.key === key);
  if (found === undefined) throw new Error(`no row for ${key}`);
  return found;
};

test("numbers keep to Part II's ranges", () => {
  expect(valueFor(row("shiftwidth"), "20")).toEqual({ kind: "int", value: 16 });
  expect(valueFor(row("text_size"), "4")).toEqual({ kind: "int", value: 8 });
  expect(valueFor(row("bound"), "2000")).toEqual({ kind: "int", value: 1024 });
  expect(valueFor(row("bytes_copy"), "0")).toEqual({ kind: "int", value: 1 });
  expect(valueFor(row("tabstop"), "two")).toBeNull();
});

test("a choice is saved as the kind its value is", () => {
  expect(valueFor(row("byteswidth"), "fit")).toEqual({
    kind: "str",
    value: "fit",
  });
  expect(valueFor(row("byteswidth"), "24")).toEqual({ kind: "int", value: 24 });
  expect(valueFor(row("new_eol"), "CRLF")).toEqual({
    kind: "str",
    value: "CRLF",
  });
  expect(valueFor(row("vim"), "false")).toEqual({ kind: "bool", value: false });
  // The leader is one character.
  expect(valueFor(row("leader"), " \\ ")).toEqual({ kind: "str", value: "\\" });
  expect(valueFor(row("leader"), "ab")).toBeNull();
});
