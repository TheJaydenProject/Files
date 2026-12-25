import type { KeyBindingDto } from "../../bindings";
import type { Keymap, UserKeys } from "../../commands/keymap";
import {
  chordFromEvent,
  formatSequence,
  type KeyEventLike,
  parseSequence,
} from "../../commands/keys";
import {
  type Area,
  type Command,
  type Ctx,
  titleOf,
} from "../../commands/registry";

/** One of a command's keys on the Keyboard shortcuts page. */
export interface ShortcutKey {
  keys: string;
  /** False when another command holds it: it stays in the list but does nothing. */
  isUsed: boolean;
  /** It comes from your `[keys]` line rather than the command's own. */
  isYours: boolean;
}

export interface ShortcutRow {
  id: string;
  title: string;
  /** The command's own keys, then yours; or yours alone when your line replaces them. */
  keys: readonly ShortcutKey[];
  /** Your `[keys]` line as written; null when there is none. */
  userKeys: readonly string[] | null;
  /** "not used: also on <title>", or why a key of yours can't be read. */
  note?: string;
}

/** What a button on a row asks for. */
export type ShortcutChange =
  | { kind: "change"; keys: string }
  | { kind: "add"; keys: string }
  | { kind: "clear" }
  | { kind: "reset" };

/** The grammar's spelling of a key, or the text as it is when it can't be read. */
function spelled(keys: string): string {
  try {
    return formatSequence(parseSequence(keys));
  } catch {
    return keys;
  }
}

/** Every command, by title, with its keys and what's wrong with them (DESIGN 7.6, B-7). */
export function shortcutRows(
  commands: readonly Command[],
  keymap: Keymap,
  userKeys: UserKeys,
  ctx: Ctx = { area: "main" },
): ShortcutRow[] {
  const titles = new Map(commands.map((c) => [c.id, titleOf(c, ctx)]));
  const rows = commands.map((command): ShortcutRow => {
    const line = userKeys[command.id];
    const used = new Set(keymap.keysFor(command.id));
    const added = typeof line === "string" ? spelled(line) : null;
    const keys = keymap.listedKeys(command.id).map((keys) => ({
      keys,
      isUsed: used.has(keys),
      // Every key of a list line is yours; a string line adds just the one.
      isYours: Array.isArray(line) || keys === added,
    }));
    // A command in several areas loses the same key once per area.
    const winners = new Set(
      keymap.conflicts
        .filter((c) => c.loser === command.id)
        .map((c) => titles.get(c.winner) ?? c.winner),
    );
    const notes = [
      ...keymap.invalid
        .filter((k) => k.id === command.id)
        .map((k) => k.message),
      ...[...winners].map((title) => `not used: also on ${title}`),
    ];
    return {
      id: command.id,
      title: titles.get(command.id) ?? command.id,
      keys,
      userKeys:
        line === undefined ? null : typeof line === "string" ? [line] : line,
      ...(notes.length > 0 && { note: notes.join("; ") }),
    };
  });
  return rows.sort((a, b) => a.title.localeCompare(b.title));
}

/** Rows whose title, id or one of whose keys has `query` in it, ignoring case. */
export function filterShortcutRows(
  rows: readonly ShortcutRow[],
  query: string,
): ShortcutRow[] {
  const q = query.trim().toLowerCase();
  if (q === "") return [...rows];
  return rows.filter(
    (r) =>
      r.title.toLowerCase().includes(q) ||
      r.id.toLowerCase().includes(q) ||
      r.keys.some((k) => k.keys.toLowerCase().includes(q)),
  );
}

/**
 * The `[keys]` line a button writes, or null when nothing would change. Change makes the
 * key the command's only one; Add puts it beside the rest. A string line adds just one
 * key to the command's own (DESIGN 7.6), so a second key of yours writes the whole list.
 */
export function bindingFor(
  row: ShortcutRow,
  change: ShortcutChange,
): KeyBindingDto | null {
  switch (change.kind) {
    case "change":
      return { kind: "replace", keys: [change.keys] };
    case "add": {
      const listed = row.keys.map((k) => k.keys);
      if (listed.includes(change.keys)) return null;
      return row.userKeys === null
        ? { kind: "add", keys: change.keys }
        : { kind: "replace", keys: [...listed, change.keys] };
    }
    case "clear":
      return { kind: "replace", keys: [] };
    case "reset":
      return { kind: "reset" };
  }
}

/**
 * What a key press means while a row waits for its key: the key as the grammar writes
 * it, "cancel" for Esc, or null to keep waiting (a modifier alone, IME input, or a key
 * repeating: the press that started the wait, Enter on Change, may still be held).
 */
export function capturedKey(
  e: KeyEventLike & { repeat: boolean },
): string | "cancel" | null {
  if (e.repeat) return null;
  const chord = chordFromEvent(e);
  if (chord === null) return null;
  const keys = formatSequence([chord]);
  return keys === "Esc" ? "cancel" : keys;
}

export interface KeySheetRow {
  id: string;
  title: string;
  keys: readonly string[];
}

/** The F1 sheet (B-23): every command with a key that works in `area`, by title. */
export function keySheetRows(
  commands: readonly Command[],
  keymap: Keymap,
  area: Area,
  ctx: Ctx = { area },
): KeySheetRow[] {
  return commands
    .filter((c) => c.areas.includes(area))
    .map((c) => ({
      id: c.id,
      title: titleOf(c, ctx),
      keys: keymap.keysFor(c.id).filter((k) => keymap.lookup(area, k) === c.id),
    }))
    .filter((row) => row.keys.length > 0)
    .sort((a, b) => a.title.localeCompare(b.title));
}
