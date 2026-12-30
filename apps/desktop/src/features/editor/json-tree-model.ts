// The JSON tree of a JSON or JSONL text the editor holds (Part II "Text editor": JSON and
// JSONL parse into a collapsible tree). Only open containers are read, and every edit
// is a change to the text, so the editor's undo and redo take it back.

export type JsonKind =
  "object" | "array" | "string" | "number" | "bool" | "null";

export interface JsonRow {
  /** `items.1.k`; a JSONL record's starts with its number. */
  path: string;
  /** A member's key, or `[3]` for an element or a record. */
  key: string;
  kind: JsonKind;
  preview: string;
  /** A container's keys or items. */
  count: number | null;
  depth: number;
  /** The value. */
  from: number;
  to: number;
  /** The member: its key (if any) and value; a record: its whole line. */
  memberFrom: number;
  memberTo: number;
  keyFrom: number | null;
  keyTo: number | null;
  /** The members before and after it in its container. */
  prev: [number, number] | null;
  next: [number, number] | null;
  /** Where its container's `{` or `[` is; -1 for a JSONL record or a big file's row. */
  parentAt: number;
  isRecord: boolean;
  /** A big file's row that reads the next page of this level's children. */
  moreOf?: string;
}

/** A node of a big file's tree, as Rust reads it (NodeView). */
export interface BigNode {
  node: number;
  key: string;
  kind: JsonKind;
  preview: string;
  childCount?: number | null;
}

/** A big file's tree reads this many children of a container at a time. */
export const BIG_PAGE = 5000;

/**
 * A big file's levels to read from disk (the top level, "", and each open container),
 * as one string an effect can depend on; null for a text held. JSON keeps the top
 * level's empty name, which a string joined with line breaks would lose when nothing is
 * open (the tree then never read its top level).
 */
export function levelsKey(
  isBig: boolean,
  open: ReadonlySet<string>,
): string | null {
  return isBig ? JSON.stringify(["", ...open]) : null;
}

/** The levels levelsKey named. */
export function levelsOf(key: string | null): string[] {
  return key === null ? [] : (JSON.parse(key) as string[]);
}

/** A row of a big file's tree, shaped like one of a text held. */
function rowOfNode(view: BigNode, depth: number, level: string): JsonRow {
  return {
    path: String(view.node),
    key: view.key,
    kind: view.kind,
    preview: view.preview,
    count: view.childCount ?? null,
    depth,
    from: -1,
    to: -1,
    memberFrom: -1,
    memberTo: -1,
    keyFrom: null,
    keyTo: null,
    prev: null,
    next: null,
    parentAt: -1,
    isRecord: level === "",
  };
}

/** The row after a level's loaded children that reads the next page of them. */
function moreRow(
  level: string,
  depth: number,
  shown: number,
  total: number | null,
): JsonRow {
  const told =
    total === null
      ? `${shown} shown, more below`
      : `${shown} of ${total} shown`;
  return {
    ...rowOfNode(
      { node: -1, key: "…", kind: "null", preview: "", childCount: null },
      depth,
      level,
    ),
    path: `${level}+more`,
    preview: `${told}: Enter shows ${BIG_PAGE} more`,
    isRecord: false,
    moreOf: level,
  };
}

/**
 * The rows of a big file's tree (read from disk a page at a time): the top level ("")
 * and under each open container its children loaded so far; after a level with more
 * children than loaded, a row that reads the next page, saying how many show of how
 * many (`topTotal`, the top level's, once Rust has counted it).
 */
export function bigTreeRows(
  loaded: ReadonlyMap<string, readonly BigNode[]>,
  open: ReadonlySet<string>,
  isComplete: (level: string) => boolean,
  topTotal: number | null = null,
): JsonRow[] {
  const rows: JsonRow[] = [];
  const add = (level: string, depth: number, total: number | null) => {
    const views = loaded.get(level);
    if (views === undefined) return;
    for (const view of views) {
      const row = rowOfNode(view, depth, level);
      rows.push(row);
      if (view.childCount != null && open.has(row.path)) {
        add(row.path, depth + 1, view.childCount);
      }
    }
    const hasMore = total === null ? !isComplete(level) : views.length < total;
    if (hasMore) rows.push(moreRow(level, depth, views.length, total));
  };
  add("", 0, topTotal);
  return rows;
}

/** One text change, in positions of the text before it. */
export interface Change {
  from: number;
  to: number;
  insert: string;
}

/** A container shows at most this many children; the rest wait for the byte view. */
const MOST_CHILDREN = 10_000;
const PREVIEW = 160;

const isSpace = (c: number) => c === 32 || c === 9 || c === 10 || c === 13;

/** Just after the // or /* comment at `at`; `at` when none starts there. Comments
 * (JSONC) only ever show in a read-only tree, but its rows stay right. */
function commentEnd(text: string, at: number): number {
  if (text.charCodeAt(at) !== 47) return at;
  const next = text.charCodeAt(at + 1);
  if (next === 47) {
    const end = text.indexOf("\n", at);
    return end < 0 ? text.length : end + 1;
  }
  if (next === 42) {
    const end = text.indexOf("*/", at + 2);
    return end < 0 ? text.length : end + 2;
  }
  return at;
}

function skipSpace(text: string, at: number): number {
  let i = at;
  while (i < text.length) {
    if (isSpace(text.charCodeAt(i))) i++;
    else {
      const end = commentEnd(text, i);
      if (end === i) break;
      i = end;
    }
  }
  return i;
}

/** Just after the string whose opening quote is at `at`. */
function stringEnd(text: string, at: number): number {
  let i = at + 1;
  while (i < text.length) {
    const c = text.charCodeAt(i);
    if (c === 92) i += 2;
    else if (c === 34) return i + 1;
    else i++;
  }
  return text.length;
}

/** Just after the value starting at `at`. */
function valueEnd(text: string, at: number): number {
  const c = text.charCodeAt(at);
  if (c === 34) return stringEnd(text, at);
  if (c === 123 || c === 91) {
    let depth = 0;
    let i = at;
    while (i < text.length) {
      const d = text.charCodeAt(i);
      if (d === 34) {
        i = stringEnd(text, i);
        continue;
      }
      if (d === 47 && commentEnd(text, i) > i) {
        i = commentEnd(text, i);
        continue;
      }
      if (d === 123 || d === 91) depth++;
      else if (d === 125 || d === 93) {
        depth--;
        if (depth === 0) return i + 1;
      }
      i++;
    }
    return text.length;
  }
  let i = at;
  while (i < text.length) {
    const d = text.charCodeAt(i);
    if (d === 44 || d === 125 || d === 93 || d === 47 || isSpace(d)) break;
    i++;
  }
  return i;
}

interface Child {
  key: string | null;
  keyFrom: number | null;
  keyTo: number | null;
  from: number;
  to: number;
}

function decodeKey(raw: string): string {
  try {
    const value: unknown = JSON.parse(raw);
    return typeof value === "string" ? value : raw;
  } catch {
    return raw.slice(1, -1);
  }
}

/** The children of the container whose `{` or `[` is at `at`. */
function childrenAt(text: string, at: number): Child[] {
  const isObject = text.charCodeAt(at) === 123;
  const out: Child[] = [];
  let i = at + 1;
  while (i < text.length) {
    i = skipSpace(text, i);
    const c = text.charCodeAt(i);
    if (c === 125 || c === 93 || Number.isNaN(c)) break;
    if (c === 44) {
      i++;
      continue;
    }
    let key: string | null = null;
    let keyFrom: number | null = null;
    let keyTo: number | null = null;
    if (isObject) {
      keyFrom = i;
      keyTo = stringEnd(text, i);
      key = decodeKey(text.slice(keyFrom, keyTo));
      i = skipSpace(text, keyTo);
      if (text.charCodeAt(i) === 58) i++;
      i = skipSpace(text, i);
    }
    const to = valueEnd(text, i);
    out.push({ key, keyFrom, keyTo, from: i, to });
    // A broken text that doesn't move on ends the list.
    if (to <= i) break;
    i = to;
  }
  return out;
}

function headOf(
  text: string,
  from: number,
  to: number,
): { kind: JsonKind; preview: string } {
  const c = text.charCodeAt(from);
  if (c === 123) return { kind: "object", preview: "{...}" };
  if (c === 91) return { kind: "array", preview: "[...]" };
  const kind: JsonKind =
    c === 34
      ? "string"
      : c === 116 || c === 102
        ? "bool"
        : c === 110
          ? "null"
          : "number";
  const raw = text.slice(from, Math.min(to, from + PREVIEW));
  return { kind, preview: to - from > PREVIEW ? `${raw}…` : raw };
}

function makeRow(
  text: string,
  child: Child,
  index: number,
  depth: number,
  prefix: string,
  neighbours: { prev: Child | undefined; next: Child | undefined },
  parentAt: number,
): JsonRow {
  const step = child.key ?? String(index);
  const { kind, preview } = headOf(text, child.from, child.to);
  const member = (c: Child | undefined): [number, number] | null =>
    c === undefined ? null : [c.keyFrom ?? c.from, c.to];
  return {
    path: prefix === "" ? step : `${prefix}.${step}`,
    key: child.key ?? `[${index}]`,
    kind,
    preview,
    count:
      kind === "object" || kind === "array"
        ? childrenAt(text, child.from).length
        : null,
    depth,
    from: child.from,
    to: child.to,
    memberFrom: child.keyFrom ?? child.from,
    memberTo: child.to,
    keyFrom: child.keyFrom,
    keyTo: child.keyTo,
    prev: member(neighbours.prev),
    next: member(neighbours.next),
    parentAt,
    isRecord: false,
  };
}

/** The rows the tree shows: the top level, and under each open container its children. */
export function flattenJson(
  text: string,
  isLines: boolean,
  open: ReadonlySet<string>,
): JsonRow[] {
  const rows: JsonRow[] = [];
  const visit = (at: number, depth: number, prefix: string) => {
    const children = childrenAt(text, at).slice(0, MOST_CHILDREN);
    children.forEach((child, i) => {
      const row = makeRow(
        text,
        child,
        i,
        depth,
        prefix,
        { prev: children[i - 1], next: children[i + 1] },
        at,
      );
      rows.push(row);
      if (row.count !== null && open.has(row.path)) {
        visit(child.from, depth + 1, row.path);
      }
    });
  };
  if (!isLines) {
    const start = skipSpace(text, text.charCodeAt(0) === 0xfeff ? 1 : 0);
    const c = text.charCodeAt(start);
    if (c === 123 || c === 91) visit(start, 0, "");
    return rows;
  }
  let record = 0;
  let lineStart = 0;
  while (lineStart < text.length) {
    const newline = text.indexOf("\n", lineStart);
    const lineEnd = newline < 0 ? text.length : newline + 1;
    const from = skipSpace(text, lineStart);
    if (from < lineEnd && from < text.length) {
      const to = valueEnd(text, from);
      const child: Child = { key: null, keyFrom: null, keyTo: null, from, to };
      const row = makeRow(
        text,
        child,
        record,
        0,
        "",
        { prev: undefined, next: undefined },
        -1,
      );
      rows.push({
        ...row,
        memberFrom: lineStart,
        memberTo: lineEnd,
        isRecord: true,
      });
      if (row.count !== null && open.has(row.path)) visit(from, 1, row.path);
      record++;
    }
    if (rows.length > MOST_CHILDREN * 10) break;
    lineStart = lineEnd;
  }
  return rows;
}

/** The tree's line for a row (Part II): `[26]: {...} 5 keys`, `name: "files"`. */
export function labelOf(row: JsonRow): string {
  const one = row.kind === "object" ? "key" : "item";
  const count =
    row.count === null
      ? ""
      : ` ${row.count} ${one}${row.count === 1 ? "" : "s"}`;
  return `${row.key}: ${row.preview}${count}`;
}

/**
 * dd (on one row or a selection): of the rows from `anchor` to `cursor`, those in the
 * cursor row's container go, with the commas between them and a neighbour; null when
 * none.
 */
export function removeRows(
  rows: readonly JsonRow[],
  anchor: number,
  cursor: number,
): Change | null {
  const row = rows[cursor];
  if (row === undefined) return null;
  const picked = rows
    .slice(Math.min(anchor, cursor), Math.max(anchor, cursor) + 1)
    .filter((r) => r.parentAt === row.parentAt && r.depth === row.depth);
  const first = picked[0];
  const last = picked.at(-1);
  if (first === undefined || last === undefined) return null;
  if (row.isRecord) {
    return { from: first.memberFrom, to: last.memberTo, insert: "" };
  }
  if (last.next !== null) {
    return { from: first.memberFrom, to: last.next[0], insert: "" };
  }
  if (first.prev !== null) {
    return { from: first.prev[1], to: last.memberTo, insert: "" };
  }
  return { from: first.memberFrom, to: last.memberTo, insert: "" };
}

/** A JSON value on one line: the spaces and line ends between its tokens taken out. */
function oneLine(value: string): string {
  let out = "";
  let i = 0;
  while (i < value.length) {
    const c = value.charCodeAt(i);
    if (c === 34) {
      const end = stringEnd(value, i);
      out += value.slice(i, end);
      i = end;
      continue;
    }
    if (!isSpace(c)) out += value[i];
    i++;
  }
  return out;
}

/** p and P: the clipboard's JSON after or before the row; beside a JSONL record it is a
 * record of its own, on a line of its own. */
export function pasteChange(
  text: string,
  row: JsonRow,
  pasted: string,
  where: "after" | "before",
): Change {
  if (row.isRecord) {
    const line = /[\r\n]/.test(pasted) ? oneLine(pasted) : pasted;
    if (where === "before") {
      return { from: row.memberFrom, to: row.memberFrom, insert: `${line}\n` };
    }
    const at = row.memberTo;
    const endsLine = text.charCodeAt(at - 1) === 10;
    return { from: at, to: at, insert: endsLine ? `${line}\n` : `\n${line}` };
  }
  return where === "after"
    ? { from: row.memberTo, to: row.memberTo, insert: `, ${pasted}` }
    : { from: row.memberFrom, to: row.memberFrom, insert: `${pasted}, ` };
}

/** What JSON.parse said of `text`, on one short line; null when it parsed. */
function parseError(text: string): string | null {
  try {
    JSON.parse(text);
    return null;
  } catch (e) {
    const message = e instanceof Error ? e.message : String(e);
    return message.replace(/\s+/g, " ").slice(0, 120);
  }
}

/**
 * Why the tree can show the text but not edit it: it isn't strict JSON (comments,
 * trailing commas, JSON5's quoting), or for JSONL a line isn't; null when it is. Edits
 * work on the text's offsets, which only strict JSON keeps right.
 */
export function jsonProblem(text: string, isLines: boolean): string | null {
  const body = text.charCodeAt(0) === 0xfeff ? text.slice(1) : text;
  const why = (detail: string) =>
    `The tree is read-only: this text isn't strict JSON (${detail}). Edit it as text.`;
  if (!isLines) {
    const error = parseError(body);
    return error === null ? null : why(error);
  }
  const lines = body.split("\n");
  for (let i = 0; i < lines.length; i++) {
    const line = lines[i] ?? "";
    if (line.trim() === "") continue;
    const error = parseError(line);
    if (error !== null) return why(`line ${i + 1}: ${error}`);
  }
  return null;
}

/** o and O: a new member after or before the row (`"": null` in an object, `null` else). */
export function addChange(
  text: string,
  row: JsonRow,
  where: "after" | "before",
): Change {
  if (row.isRecord) {
    const at = where === "after" ? row.memberTo : row.memberFrom;
    const needsBreak = where === "after" && !text.slice(0, at).endsWith("\n");
    return { from: at, to: at, insert: needsBreak ? "\n{}\n" : "{}\n" };
  }
  const member = row.keyFrom === null ? "null" : '"": null';
  return where === "after"
    ? { from: row.memberTo, to: row.memberTo, insert: `, ${member}` }
    : { from: row.memberFrom, to: row.memberFrom, insert: `${member}, ` };
}

/** K and J: the member swaps places with the one before or after it. */
export function moveChange(
  text: string,
  row: JsonRow,
  step: 1 | -1,
): Change[] | null {
  const other = step === 1 ? row.next : row.prev;
  if (other === null || row.isRecord) return null;
  const mine = text.slice(row.memberFrom, row.memberTo);
  const theirs = text.slice(other[0], other[1]);
  return [
    { from: row.memberFrom, to: row.memberTo, insert: theirs },
    { from: other[0], to: other[1], insert: mine },
  ];
}

/** r: the member's key, written as JSON. */
export function renameChange(row: JsonRow, key: string): Change {
  return {
    from: row.keyFrom ?? row.from,
    to: row.keyTo ?? row.from,
    insert: JSON.stringify(key),
  };
}

/** i: the value replaced; null when what was typed isn't JSON. */
export function valueChange(row: JsonRow, value: string): Change | null {
  try {
    JSON.parse(value);
  } catch {
    return null;
  }
  return { from: row.from, to: row.to, insert: value.trim() };
}

/**
 * The paths of the containers at or under `under` ("" for all), at most `limit`: what
 * zR (all) and zO (all below) open.
 */
export function containerPaths(
  text: string,
  isLines: boolean,
  under: string,
  limit = 5000,
): string[] {
  const found: string[] = [];
  const everything = new Set<string>();
  // Opening level by level: each pass opens the containers the last one showed.
  for (let depth = 0; depth < 64 && found.length < limit; depth++) {
    const rows = flattenJson(text, isLines, everything);
    let added = 0;
    for (const row of rows) {
      if (row.count === null || everything.has(row.path)) continue;
      const isUnder =
        under === "" || row.path === under || row.path.startsWith(`${under}.`);
      const leadsThere = under.startsWith(`${row.path}.`);
      if (!isUnder && !leadsThere) continue;
      everything.add(row.path);
      if (isUnder) found.push(row.path);
      added++;
      if (found.length >= limit) break;
    }
    if (added === 0) break;
  }
  return found;
}

/** The path of the deepest member holding `offset`, within the container at `at`. */
function descend(
  text: string,
  at: number,
  prefix: string,
  offset: number,
): string {
  const c = text.charCodeAt(at);
  if (c !== 123 && c !== 91) return prefix;
  const children = childrenAt(text, at);
  for (let i = 0; i < children.length; i++) {
    const child = children[i];
    if (child === undefined) continue;
    if (offset < (child.keyFrom ?? child.from) || offset > child.to) continue;
    const step = child.key ?? String(i);
    const path = prefix === "" ? step : `${prefix}.${step}`;
    return offset > child.from ? descend(text, child.from, path, offset) : path;
  }
  return prefix;
}

/** Ctrl+Shift+C in the text: the path of the node at `offset`, or null outside any. */
export function pathAt(
  text: string,
  isLines: boolean,
  offset: number,
): string | null {
  if (!isLines) {
    const start = skipSpace(text, text.charCodeAt(0) === 0xfeff ? 1 : 0);
    const path = descend(text, start, "", offset);
    return path === "" ? null : path;
  }
  let record = 0;
  let lineStart = 0;
  while (lineStart <= offset && lineStart < text.length) {
    const newline = text.indexOf("\n", lineStart);
    const lineEnd = newline < 0 ? text.length : newline + 1;
    const from = skipSpace(text, lineStart);
    const isRecord = from < lineEnd;
    if (offset < lineEnd) {
      return isRecord ? descend(text, from, String(record), offset) : null;
    }
    if (isRecord) record++;
    lineStart = lineEnd;
  }
  return null;
}

/** yy, ym, yk and Y: the node's text, its member, its key or its path. */
export function copyText(
  text: string,
  row: JsonRow,
  what: "node" | "member" | "key" | "path",
): string {
  switch (what) {
    case "node":
      return text.slice(row.from, row.to);
    case "member":
      return text.slice(row.memberFrom, row.memberTo).trim();
    case "key":
      return row.keyFrom === null ? row.key.slice(1, -1) : row.key;
    case "path":
      return row.path;
  }
}
