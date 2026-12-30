// A vimrc as Files reads it (Part II "Editor settings": a real ~\_vimrc is parsed): the
// lines it can do, and every other line listed, never skipped quietly.

export type MapMode = "n" | "i" | "v" | "x" | "o";

export interface VimMap {
  mode: MapMode;
  lhs: string;
  rhs: string;
  noremap: boolean;
}

export interface ParsedVimrc {
  leader?: string;
  /** `[editor]` setting names with their values as text. */
  settings: [name: string, value: string][];
  maps: VimMap[];
  problems: { line: number; text: string }[];
}

/** vim's option names (and short forms) that are editor settings, with their kind. */
const OPTIONS: Readonly<Record<string, { name: string; isNumber: boolean }>> = {
  tabstop: { name: "tabstop", isNumber: true },
  ts: { name: "tabstop", isNumber: true },
  shiftwidth: { name: "shiftwidth", isNumber: true },
  sw: { name: "shiftwidth", isNumber: true },
  softtabstop: { name: "softtabstop", isNumber: true },
  sts: { name: "softtabstop", isNumber: true },
  expandtab: { name: "expandtab", isNumber: false },
  et: { name: "expandtab", isNumber: false },
  number: { name: "number", isNumber: false },
  nu: { name: "number", isNumber: false },
  relativenumber: { name: "relativenumber", isNumber: false },
  rnu: { name: "relativenumber", isNumber: false },
  cursorline: { name: "cursorline", isNumber: false },
  cul: { name: "cursorline", isNumber: false },
  wrap: { name: "wrap", isNumber: false },
  list: { name: "list", isNumber: false },
  ignorecase: { name: "ignorecase", isNumber: false },
  ic: { name: "ignorecase", isNumber: false },
  smartcase: { name: "smartcase", isNumber: false },
  scs: { name: "smartcase", isNumber: false },
};

/** The map commands, with the modes each covers and whether it remaps. */
const MAP_COMMANDS: Readonly<
  Record<string, { modes: MapMode[]; noremap: boolean }>
> = {
  map: { modes: ["n", "v", "o"], noremap: false },
  nmap: { modes: ["n"], noremap: false },
  imap: { modes: ["i"], noremap: false },
  vmap: { modes: ["v"], noremap: false },
  xmap: { modes: ["x"], noremap: false },
  omap: { modes: ["o"], noremap: false },
  noremap: { modes: ["n", "v", "o"], noremap: true },
  nnoremap: { modes: ["n"], noremap: true },
  inoremap: { modes: ["i"], noremap: true },
  vnoremap: { modes: ["v"], noremap: true },
  xnoremap: { modes: ["x"], noremap: true },
  onoremap: { modes: ["o"], noremap: true },
};

/** `<silent>` and `<unique>` change nothing Files does; these others it can't do. */
const HARMLESS_FLAGS = new Set(["<silent>", "<unique>"]);
const BLOCK_STARTS = /^(function!?|if|while|for|try|augroup)\b/;
const BLOCK_ENDS = /^(endfunction|endf|endif|endwhile|endfor|endtry)\b/;

/** One `set` line's options; null when one of them is something Files can't do. */
function parseSet(args: string): [string, string][] | null {
  const found: [string, string][] = [];
  for (const word of args.split(/\s+/).filter((w) => w !== "")) {
    const assign = /^([a-z]+)[=:](.*)$/.exec(word);
    if (assign !== null) {
      const option = OPTIONS[assign[1] ?? ""];
      const value = assign[2] ?? "";
      if (option === undefined || !option.isNumber || !/^\d+$/.test(value)) {
        return null;
      }
      found.push([option.name, value]);
      continue;
    }
    const negated = /^no([a-z]+)$/.exec(word);
    const direct = OPTIONS[word];
    const option = direct ?? OPTIONS[negated?.[1] ?? ""];
    if (option === undefined || option.isNumber) return null;
    found.push([option.name, direct === undefined ? "false" : "true"]);
  }
  return found;
}

/** `let mapleader = ","`: the leader, or null for another `let`. */
function parseLeader(rest: string): string | null {
  const match = /^(?:g:)?mapleader\s*=\s*(["'])(.*)\1\s*$/.exec(rest);
  if (match === null) return null;
  const value = match[2] ?? "";
  if (/^\\<space>$/i.test(value)) return " ";
  return [...value].length === 1 ? value : null;
}

/**
 * The lines of `text` Files can do: `set` (vim's option names that are editor
 * settings), `let mapleader`, and the map commands with their noremap forms. Any other
 * line, a whole function or if block included, is listed with its number, and nothing
 * of it is applied.
 */
export function parseVimrc(text: string): ParsedVimrc {
  const parsed: ParsedVimrc = { settings: [], maps: [], problems: [] };
  let depth = 0;
  const lines = text.split(/\r?\n/);
  lines.forEach((raw, index) => {
    const line = raw.trim();
    const number = index + 1;
    const problem = () => parsed.problems.push({ line: number, text: line });
    if (depth > 0) {
      problem();
      if (BLOCK_STARTS.test(line)) depth++;
      if (BLOCK_ENDS.test(line)) depth--;
      return;
    }
    if (line === "" || line.startsWith('"')) return;
    if (BLOCK_STARTS.test(line)) {
      depth = 1;
      problem();
      return;
    }
    const [command = "", ...words] = line.split(/\s+/);
    const rest = line.slice(command.length).trim();
    if (command === "set" || command === "se") {
      const options = parseSet(rest);
      if (options === null) problem();
      else parsed.settings.push(...options);
      return;
    }
    if (command === "let") {
      const leader = parseLeader(rest);
      if (leader === null) problem();
      else parsed.leader = leader;
      return;
    }
    const map = MAP_COMMANDS[command];
    if (map === undefined) {
      problem();
      return;
    }
    const args = [...words];
    while (
      args[0]?.startsWith("<") &&
      HARMLESS_FLAGS.has(args[0].toLowerCase())
    ) {
      args.shift();
    }
    const [lhs, ...rhsWords] = args;
    const rhs = rhsWords.join(" ");
    // <buffer>, <expr> and friends, a <Plug> map or a missing side: can't be done.
    if (
      lhs === undefined ||
      rhs === "" ||
      /^<(buffer|expr|script|nowait|special)>$/i.test(lhs) ||
      /<plug>/i.test(rhs)
    ) {
      problem();
      return;
    }
    for (const mode of map.modes) {
      parsed.maps.push({ mode, lhs, rhs, noremap: map.noremap });
    }
  });
  return parsed;
}

/** Settings a vimrc (or `:set`) gives, as values over config.toml's `[editor]`. */
export function overridesFrom(
  settings: readonly [string, string][],
): Record<string, number | boolean> {
  const out: Record<string, number | boolean> = {};
  for (const [name, value] of settings) {
    out[name] = /^\d+$/.test(value) ? Number(value) : value === "true";
  }
  return out;
}

/** A map's keys with `<leader>` written as the leader key, as vim mode takes them. */
export function leaderKeys(lhs: string, leader: string): string {
  const key = leader === " " ? "<Space>" : leader;
  return lhs.replace(/<leader>/gi, key);
}

/** The vim mode contexts a map applies in; operator-pending maps have none here. */
export function vimContexts(mode: MapMode): string[] {
  switch (mode) {
    case "n":
      return ["normal"];
    case "v":
    case "x":
      return ["visual"];
    case "i":
      return ["insert"];
    case "o":
      return [];
  }
}
