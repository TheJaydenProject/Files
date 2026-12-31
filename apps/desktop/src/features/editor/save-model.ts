// How a tab's save fits around what is typed while it runs (review A-I3, A-I5).

import { ChangeSet, type ChangeSpec, type Text } from "@codemirror/state";
import type {
  KeepUnsavedRequest_Deserialize as KeepUnsavedRequest,
  KeptTab_Deserialize as KeptTab,
} from "../../bindings";
import type { Tab } from "./editor-store";
import { textToSave } from "./status";

/** The most text of one tab Rust keeps for a Windows restart, in characters. */
export const KEEPS_AT_MOST = 16 * 1024 * 1024;

type KeptFields = Pick<
  Tab,
  "path" | "name" | "encoding" | "bom" | "eol" | "stamp"
>;

/** A tab as Rust was last sent it: its text (CodeMirror's texts never change in place,
 * so a new edit is a new text) and how its file is written. */
export type SentTab = KeptFields & { text: Text };

/**
 * What Rust is told of the unsaved text tabs, which it keeps in case Windows ends the
 * session before they're saved (DESIGN 10): the tabs that changed since `sent`, and
 * every tab still unsaved, so it drops the rest. A byte view's edits are Rust's already,
 * and a file too big to edit has no text here. SIMPLIFICATION: a tab over `limit`
 * characters isn't kept but named in `tooLarge`; a changed tab's whole text crosses IPC,
 * so the ceiling is 16 M characters a tab; the upgrade path is sending a tab's changes
 * against its file instead.
 */
export function unsavedChanges(
  tabs: readonly (KeptFields &
    Pick<Tab, "id" | "isChanged" | "isText" | "bytesOn">)[],
  textOf: (tab: Pick<Tab, "id">) => Text | undefined,
  sent: ReadonlyMap<number, SentTab>,
  limit = KEEPS_AT_MOST,
): {
  request: KeepUnsavedRequest;
  sent: Map<number, SentTab>;
  tooLarge: string[];
} {
  const changed: KeptTab[] = [];
  const now = new Map<number, SentTab>();
  const tooLarge: string[] = [];
  for (const tab of tabs) {
    if (!tab.isChanged || !tab.isText || tab.bytesOn) continue;
    const text = textOf(tab);
    if (text === undefined) continue;
    if (text.length > limit) {
      tooLarge.push(tab.name);
      continue;
    }
    const kept: SentTab = {
      path: tab.path,
      name: tab.name,
      encoding: tab.encoding,
      bom: tab.bom,
      eol: tab.eol,
      stamp: tab.stamp,
      text,
    };
    now.set(tab.id, kept);
    const before = sent.get(tab.id);
    const isSame =
      before !== undefined &&
      before.text === text &&
      before.path === kept.path &&
      before.name === kept.name &&
      before.encoding === kept.encoding &&
      before.bom === kept.bom &&
      before.eol === kept.eol &&
      before.stamp === kept.stamp;
    if (!isSame) {
      changed.push({ id: tab.id, text: { ...kept, text: text.toString() } });
    }
  }
  return {
    request: { changed, unsaved: [...now.keys()] },
    sent: now,
    tooLarge,
  };
}

/** The note naming tabs too large to keep a copy of: saving them is the way. */
export function tooLargeNote(names: readonly string[]): string {
  const quoted = names.map((n) => `“${n}”`);
  const listed =
    quoted.length <= 1
      ? quoted.join("")
      : `${quoted.slice(0, -1).join(", ")} and ${quoted.at(-1)}`;
  return quoted.length === 1
    ? `${listed} is too large for Files to keep a copy of if Windows restarts: save it to keep its changes.`
    : `${listed} are too large for Files to keep a copy of if Windows restarts: save them to keep their changes.`;
}

/**
 * How long the copy waits, `nowMs`, when typing began to wait at `sinceMs`: until
 * typing rests `restMs`, but never past `mostMs` from the first change (review B-14).
 */
export function keepDelay(
  nowMs: number,
  sinceMs: number,
  restMs = 1000,
  mostMs = 5000,
): number {
  return Math.max(0, Math.min(restMs, sinceMs + mostMs - nowMs));
}

/** textToSave's changes to `doc` as a ChangeSet: trailing spaces and tabs off each line
 * (`trim_on_save`), and a line break at the end (`final_newline`). */
export function saveChanges(
  doc: Text,
  rules: { trimOnSave: boolean; finalNewline: boolean },
): ChangeSet {
  const specs: ChangeSpec[] = [];
  if (rules.trimOnSave) {
    for (let n = 1; n <= doc.lines; n++) {
      const line = doc.line(n);
      // As textToSave's /gm: before a line's end, and before a CR a mixed file keeps.
      for (const trailing of line.text.matchAll(/[ \t]+$/gm)) {
        const from = line.from + trailing.index;
        specs.push({ from, to: from + trailing[0].length });
      }
    }
  }
  const trimmed = ChangeSet.of(specs, doc.length).apply(doc).toString();
  // The text as textToSave writes it says whether a final line break is due.
  if (textToSave(doc.toString(), rules).length > trimmed.length) {
    specs.push({ from: doc.length, insert: "\n" });
  }
  return ChangeSet.of(specs, doc.length);
}

/**
 * After `saved` went to disk with `trim` applied, and `since` was typed meanwhile: the
 * changes that give the tab the save's trims without losing what was typed (the trims
 * mapped over it), and the file's text, which "unsaved" compares with.
 */
export function afterSave(
  saved: Text,
  trim: ChangeSet,
  since: ChangeSet,
): { apply: ChangeSet; file: Text } {
  return { apply: trim.map(since), file: trim.apply(saved) };
}

/** Why a tab must not be saved to `path`: a read-only text over its own file (its odd
 * bytes would be lost), or a file another tab holds; null when it may. */
export function saveRefusal(
  tab: {
    id: number;
    path: string | null;
    readOnly: boolean;
    bytesOn: boolean;
    note: string | null;
  },
  path: string,
  tabs: readonly { id: number; path: string | null }[],
): string | null {
  const same = (a: string | null) =>
    a !== null && a.toLowerCase() === path.toLowerCase();
  if (tab.readOnly && !tab.bytesOn && same(tab.path)) {
    return tab.note ?? "This file opened read-only.";
  }
  const other = tabs.find((t) => t.id !== tab.id && same(t.path));
  if (other?.path != null) {
    const name =
      other.path
        .split("\\")
        .filter((p) => p !== "")
        .at(-1) ?? other.path;
    return `“${name}” is open in another tab: save it there, or close that tab first.`;
  }
  return null;
}

/**
 * Whether a save writes at all: an unchanged text over its own file is never written
 * again (a rewrite could only change its bytes), unless it's saved in another encoding.
 */
export function needsWrite(
  tab: {
    path: string | null;
    isChanged: boolean;
    encoding: string;
    bom: boolean;
  },
  path: string,
  as?: { encoding: string; bom: boolean },
): boolean {
  const isOwnFile = tab.path?.toLowerCase() === path.toLowerCase();
  const isNewEncoding =
    as !== undefined && (as.encoding !== tab.encoding || as.bom !== tab.bom);
  return !isOwnFile || tab.isChanged || isNewEncoding;
}

type Stamp = { size: number; modifiedMs: number };

/**
 * What a save tells Rust (final review C1, C2): over its own file, the file as the tab
 * read it, so a change by another program asks Overwrite, Reload or Cancel first; onto
 * another name, that a file there asks Replace it? first. An answer lifts its question.
 */
export function saveRequest(
  tab: { path: string | null; stamp: Stamp | null },
  path: string,
  answer?: "overwrite" | "replace",
): { expected: Stamp | null; replace: boolean } {
  const isOwnFile = tab.path?.toLowerCase() === path.toLowerCase();
  return {
    expected: isOwnFile && answer !== "overwrite" ? tab.stamp : null,
    replace: isOwnFile || answer !== undefined,
  };
}

/**
 * Save with encoding…: the encoding a typed name means, and whether the file starts
 * with a byte order mark (UTF-16 files on Windows do). Any other name goes as typed:
 * Rust knows every encoding's labels and says when it knows none.
 */
export function encodingChoice(
  text: string,
): { encoding: string; bom: boolean } | null {
  const name = text.trim();
  const plain = name.toLowerCase().replace(/[\s_-]+/g, "");
  if (plain === "") return null;
  if (plain === "utf8") return { encoding: "UTF-8", bom: false };
  if (/^utf8(with)?bom$/.test(plain)) return { encoding: "UTF-8", bom: true };
  if (plain === "utf16le") return { encoding: "UTF-16LE", bom: true };
  if (plain === "utf16be") return { encoding: "UTF-16BE", bom: true };
  return { encoding: name, bom: false };
}

/** Runs each key's jobs one after another (a tab's saves never share a moment). */
export function serialQueue(): (
  key: number,
  run: () => Promise<boolean>,
) => Promise<boolean> {
  const last = new Map<number, Promise<boolean>>();
  return (key, run) => {
    const before = last.get(key) ?? Promise.resolve(true);
    const next = before.then(run, run);
    last.set(key, next);
    void next.finally(() => {
      if (last.get(key) === next) last.delete(key);
    });
    return next;
  };
}
