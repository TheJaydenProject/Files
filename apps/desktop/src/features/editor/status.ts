// The editor's status line (Part II "Text editor") and the small rules beside it.

import { formatSize } from "../../lib/format-size";

/** What the status line shows. */
export interface StatusInput {
  cursorLine: number;
  lines: number;
  sizeBytes: number;
  encoding: string;
  /** "LF", "CRLF" or "Mixed". */
  eol: string;
  /** "4 spaces", "Tabs". */
  indent: string;
  language: string;
  /** Lines the selection touches; 0 or absent with no selection. */
  selectedLines?: number;
  column?: number;
  /** A JSONL file: its records, and the one the cursor is in (from 0). */
  records?: number;
  cursorRecord?: number;
}

/**
 * The status line's two sides (Part II): at the left the cursor (`1 / 408 lines`, a
 * JSONL record `[26]`), the selection and the column; at the right a JSONL file's
 * records, then `714 KB  UTF-8  LF  4 spaces  json`.
 */
export function statusParts(s: StatusInput): { left: string; right: string } {
  const left = [`${s.cursorLine} / ${s.lines} lines`];
  if (s.cursorRecord !== undefined) left.unshift(`[${s.cursorRecord}]`);
  const selected = s.selectedLines ?? 0;
  if (selected > 0) {
    left.push(`${selected} ${selected === 1 ? "line" : "lines"} selected`);
  }
  if (s.column !== undefined) left.push(`Col ${s.column}`);
  const right = [
    formatSize(s.sizeBytes, 1024),
    s.encoding,
    s.eol,
    s.indent,
    s.language,
  ];
  if (s.records !== undefined) right.unshift(`${s.records} records`);
  return { left: left.join("  "), right: right.join("  ") };
}

/** The whole status line, both sides. */
export function statusText(s: StatusInput): string {
  const { left, right } = statusParts(s);
  return `${left}  ${right}`;
}

/** The numbers (from 1) of a text's blank lines: in JSONL, the lines with no record. */
export function blankLines(lines: Iterable<string>): number[] {
  const out: number[] = [];
  let number = 0;
  for (const line of lines) {
    number++;
    if (line.trim() === "") out.push(number);
  }
  return out;
}

/**
 * A JSONL text's records and the one on the cursor's line (from 0; none on a blank
 * line), from its line count and its blank lines (sorted, as blankLines gives them).
 */
export function recordsAt(
  lines: number,
  blanks: readonly number[],
  cursorLine: number,
): { records: number; cursorRecord?: number } {
  const records = lines - blanks.length;
  // How many blank lines come before the cursor's: a binary search, as a file can have
  // many.
  let low = 0;
  let high = blanks.length;
  while (low < high) {
    const middle = (low + high) >> 1;
    if ((blanks[middle] ?? 0) < cursorLine) low = middle + 1;
    else high = middle;
  }
  if (blanks[low] === cursorLine) return { records };
  return { records, cursorRecord: cursorLine - 1 - low };
}

/** Languages by extension; the rest of a file's name is text. */
const BY_EXTENSION: Readonly<Record<string, string>> = {
  json: "json",
  json5: "json",
  jsonc: "json",
  geojson: "json",
  jsonl: "jsonl",
  ndjson: "jsonl",
  md: "markdown",
  markdown: "markdown",
  js: "javascript",
  mjs: "javascript",
  cjs: "javascript",
  jsx: "jsx",
  ts: "typescript",
  mts: "typescript",
  cts: "typescript",
  tsx: "tsx",
  rs: "rust",
  py: "python",
  pyi: "python",
  css: "css",
  scss: "css",
  less: "css",
  html: "html",
  htm: "html",
  xhtml: "html",
  vue: "html",
  svelte: "html",
  xml: "xml",
  xsd: "xml",
  xsl: "xml",
  svg: "xml",
  csproj: "xml",
  vcxproj: "xml",
  props: "xml",
  targets: "xml",
  plist: "xml",
  manifest: "xml",
  c: "cpp",
  h: "cpp",
  cc: "cpp",
  cpp: "cpp",
  cxx: "cpp",
  hpp: "cpp",
  hh: "cpp",
  hxx: "cpp",
  inl: "cpp",
  java: "java",
  sql: "sql",
  yaml: "yaml",
  yml: "yaml",
  go: "go",
  php: "php",
  toml: "toml",
  ini: "ini",
  cfg: "ini",
  conf: "ini",
  ps1: "powershell",
  psm1: "powershell",
  psd1: "powershell",
  sh: "shell",
  bash: "shell",
  zsh: "shell",
  bat: "batch",
  cmd: "batch",
  csv: "csv",
  tsv: "csv",
  log: "log",
};

/** A file's language, by its name: "json", "markdown", "rust"... or "text". */
export function languageOf(name: string): string {
  const lower = name.toLowerCase();
  if (lower === "makefile" || lower.endsWith(".mk")) return "makefile";
  if (lower === "dockerfile") return "dockerfile";
  const dot = lower.lastIndexOf(".");
  if (dot < 0) return "text";
  return BY_EXTENSION[lower.slice(dot + 1)] ?? "text";
}

/**
 * The text a save writes (Part II "Editor settings", Files group): trailing spaces and
 * tabs off each line with `trim_on_save`, a line break at the end with `final_newline`.
 */
export function textToSave(
  text: string,
  rules: { trimOnSave: boolean; finalNewline: boolean },
): string {
  let out = rules.trimOnSave ? text.replace(/[ \t]+$/gm, "") : text;
  if (rules.finalNewline && out !== "" && !out.endsWith("\n")) out += "\n";
  return out;
}

/** `text_size`'s default and range (Part II: 13 px, 8 to 32). */
export const TEXT_SIZE = { normal: 13, min: 8, max: 32 } as const;

/** Ctrl+=, Ctrl+- and Ctrl+0: one pixel up or down within the range, or the default. */
export function nextTextSize(
  size: number,
  how: "bigger" | "smaller" | "reset",
): number {
  if (how === "reset") return TEXT_SIZE.normal;
  const next = how === "bigger" ? size + 1 : size - 1;
  return Math.min(TEXT_SIZE.max, Math.max(TEXT_SIZE.min, next));
}
