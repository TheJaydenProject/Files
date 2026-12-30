import { expect, test } from "bun:test";
import { leaderKeys, overridesFrom, parseVimrc, vimContexts } from "./vimrc";

test("parses_leader_settings_and_maps", () => {
  const parsed = parseVimrc(
    [
      '" my vimrc',
      "",
      'let mapleader = " "',
      "set number relativenumber",
      "nnoremap <silent> <leader>w :w<CR>",
      "imap jj <Esc>",
      "map Y y$",
      "xnoremap < <gv",
    ].join("\n"),
  );
  expect(parsed.leader).toBe(" ");
  expect(parsed.settings).toEqual([
    ["number", "true"],
    ["relativenumber", "true"],
  ]);
  expect(parsed.maps).toEqual([
    { mode: "n", lhs: "<leader>w", rhs: ":w<CR>", noremap: true },
    { mode: "i", lhs: "jj", rhs: "<Esc>", noremap: false },
    { mode: "n", lhs: "Y", rhs: "y$", noremap: false },
    { mode: "v", lhs: "Y", rhs: "y$", noremap: false },
    { mode: "o", lhs: "Y", rhs: "y$", noremap: false },
    { mode: "x", lhs: "<", rhs: "<gv", noremap: true },
  ]);
  expect(parsed.problems).toEqual([]);
});

test("unsupported_vimrc_lines_are_listed", () => {
  const parsed = parseVimrc(
    [
      "set ts=4",
      "autocmd BufWritePre * :%s/\\s\\+$//e",
      "function! Hello()",
      '  echo "hi"',
      "endfunction",
      "nnoremap <buffer> x y",
      "set foldmethod=indent",
      "set ts=wide",
    ].join("\n"),
  );
  expect(parsed.problems).toEqual([
    { line: 2, text: "autocmd BufWritePre * :%s/\\s\\+$//e" },
    { line: 3, text: "function! Hello()" },
    { line: 4, text: 'echo "hi"' },
    { line: 5, text: "endfunction" },
    { line: 6, text: "nnoremap <buffer> x y" },
    { line: 7, text: "set foldmethod=indent" },
    { line: 8, text: "set ts=wide" },
  ]);
  // Nothing comes from those lines: no map, and only the first line's setting.
  expect(parsed.maps).toEqual([]);
  expect(parsed.settings).toEqual([["tabstop", "4"]]);
});

test("set_maps_to_editor_settings", () => {
  expect(parseVimrc("set ts=2 et").settings).toEqual([
    ["tabstop", "2"],
    ["expandtab", "true"],
  ]);
  expect(parseVimrc("set noet sw=8 nowrap").settings).toEqual([
    ["expandtab", "false"],
    ["shiftwidth", "8"],
    ["wrap", "false"],
  ]);
  expect(
    overridesFrom([
      ["tabstop", "2"],
      ["expandtab", "false"],
      ["ignorecase", "true"],
    ]),
  ).toEqual({ tabstop: 2, expandtab: false, ignorecase: true });
});

test("the leader stands in for <leader> in a map's keys", () => {
  expect(leaderKeys("<leader>w", ",")).toBe(",w");
  expect(leaderKeys("<Leader>ff", " ")).toBe("<Space>ff");
  expect(leaderKeys("jk", ",")).toBe("jk");
});

test("each map's mode is a context vim mode knows; operator maps aren't", () => {
  expect(vimContexts("n")).toEqual(["normal"]);
  expect(vimContexts("v")).toEqual(["visual"]);
  expect(vimContexts("x")).toEqual(["visual"]);
  expect(vimContexts("i")).toEqual(["insert"]);
  expect(vimContexts("o")).toEqual([]);
});
