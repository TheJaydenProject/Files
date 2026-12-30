import { expect, test } from "bun:test";
import {
  leaderKeys,
  overridesFrom,
  parseVimrc,
  searchWithCase,
  vimContexts,
  withoutOverride,
} from "./vimrc";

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

test("blocks end where vim ends them: augroup END, short end commands, one-line ifs", () => {
  const augroup = parseVimrc(
    [
      "augroup vimrc",
      "  autocmd!",
      "  autocmd BufWritePre * :%s/\\s\\+$//e",
      "augroup END",
      "set ts=2 sw=2 et",
      "nnoremap <leader>w :w<CR>",
    ].join("\n"),
  );
  expect(augroup.problems.map((p) => p.line)).toEqual([1, 2, 3, 4]);
  expect(augroup.settings).toEqual([
    ["tabstop", "2"],
    ["shiftwidth", "2"],
    ["expandtab", "true"],
  ]);
  expect(augroup.maps).toEqual([
    { mode: "n", lhs: "<leader>w", rhs: ":w<CR>", noremap: true },
  ]);
  for (const end of ["endfunc", "endfun", "endfu", "endf"]) {
    const parsed = parseVimrc(
      ["func! Trim()", "  %s/\\s\\+$//e", end, "set ts=4"].join("\n"),
    );
    expect(`${end} ${JSON.stringify(parsed.settings)}`).toBe(
      `${end} [["tabstop","4"]]`,
    );
    expect(parsed.problems.map((p) => p.line)).toEqual([1, 2, 3]);
  }
  const oneLine = parseVimrc(
    ["if has('win32') | set shell=cmd | endif", "set number"].join("\n"),
  );
  expect(oneLine.problems.map((p) => p.line)).toEqual([1]);
  expect(oneLine.settings).toEqual([["number", "true"]]);
});

test("a set line may end in a comment; sw=0 is a number like any other", () => {
  const parsed = parseVimrc('set ts=4 sw=0 " tabs as in the kernel style');
  expect(parsed.problems).toEqual([]);
  expect(parsed.settings).toEqual([
    ["tabstop", "4"],
    ["shiftwidth", "0"],
  ]);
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

test("a setting changed by hand takes over from the vimrc's for it", () => {
  const overrides = { wrap: false, tabstop: 2 };
  expect(withoutOverride(overrides, "wrap")).toEqual({ tabstop: 2 });
  expect(withoutOverride(overrides, "minimap")).toBe(overrides);
});

test("ignorecase and smartcase reach vim's / search", () => {
  // vim mode's own rule is ignorecase with smartcase: the query goes as typed.
  expect(searchWithCase("foo", true, true)).toBe("foo");
  // ignorecase off: a capital that matches nothing keeps case for every query.
  expect(searchWithCase("foo", false, true)).toBe("foo(?:A){0}");
  expect(searchWithCase("Foo", false, false)).toBe("Foo");
  // ignorecase without smartcase: capitals ignore case too.
  expect(searchWithCase("Foo", true, false)).toBe("Foo/i");
  expect(searchWithCase(String.raw`a\/b`, true, false)).toBe(
    String.raw`a\/b/i`,
  );
  expect(searchWithCase("", false, false)).toBe("");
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
