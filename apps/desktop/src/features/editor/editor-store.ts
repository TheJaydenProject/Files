// The editor window's state outside React (one editor window per page), so its actions
// can read and change it at once; the window reads it through useEditorStore.

import { useSyncExternalStore } from "react";
import type { EditorConfig_Serialize, Eol } from "../../bindings";
import type { Area } from "../../commands/registry";
import type { CloseWhich } from "./editor-tabs";

/** An encoding to save in, and whether the file starts with a byte order mark. */
export interface SaveEncoding {
  encoding: string;
  bom: boolean;
}

/** One tab: a file (or a new text) and how it was read. */
export interface Tab {
  id: number;
  /** The file; null for a new text not yet saved. */
  path: string | null;
  name: string;
  encoding: string;
  bom: boolean;
  eol: Eol;
  readOnly: boolean;
  /** Why it opened read-only, in a sentence. */
  note: string | null;
  size: number;
  isBinary: boolean;
  /** Its text is in CodeMirror: false for a file too big to edit, or a binary one. */
  isText: boolean;
  isChanged: boolean;
  /** The cursor, as a position in the text. */
  cursor: number;
  /** A file too big to edit: its lines as last counted, and the first one in view. */
  totalLines: number;
  topLine: number;
  /** Size and last change when read or saved, which Alt+F watches. */
  stamp: { size: number; modifiedMs: number } | null;
  /** The file kind's format mode (Alt+T, the first chip): JSON tree, Markdown styling. */
  formatOn: boolean;
  /** The byte view shows (Ctrl+Shift+H; a binary file opens in it). */
  bytesOn: boolean;
  /** The file's own indent unit ("  ", "\t"), found when it opened (`detect_indent`)
   * or set by Convert/Indent with…; null for the settings'. */
  indent: string | null;
  /** A tab kept from last time whose file can't be read now (an offline drive): it
   * stays, with its note, until it's closed or F5 reads the file. */
  isUnreachable?: boolean;
}

/** What the bar under the tabs asks. */
export type Prompt =
  | { kind: "open"; text: string }
  | { kind: "open-folder"; text: string }
  | { kind: "save-as"; text: string }
  | { kind: "save-encoding"; text: string }
  | { kind: "reopen-encoding"; text: string }
  /** Another program changed the file since the tab read it: Overwrite, Reload or Cancel. */
  | { kind: "save-changed"; id: number; path: string; as?: SaveEncoding }
  /** Save as names a file that's there already: Replace it? */
  | { kind: "save-replace"; id: number; path: string; as?: SaveEncoding }
  /** Save range as names a file that's there already: Replace it? */
  | { kind: "bytes-replace"; target: string }
  | { kind: "go-to"; text: string }
  | { kind: "unsaved"; which: CloseWhich; ids: number[] }
  | { kind: "reload"; id: number }
  | { kind: "close-window" }
  | { kind: "bytes-save-range"; text: string }
  | { kind: "bytes-compare"; text: string }
  | { kind: "indent-with"; text: string };

/** The status line's cursor facts for a text tab. */
export interface Caret {
  line: number;
  lines: number;
  column: number;
  /** Lines the selection touches; 0 with no selection. */
  selectedLines: number;
  /** A JSONL text: its records, and the one on the cursor's line (none on a blank). */
  records?: number;
  cursorRecord?: number;
}

export interface EditorStore {
  config: EditorConfig_Serialize | null;
  keys: Readonly<Record<string, string | readonly string[]>>;
  tabs: readonly Tab[];
  activeId: number | null;
  prompt: Prompt | null;
  problem: string | null;
  caret: Caret;
  isFollowing: boolean;
  /** Ctrl+G or Alt+F in a big file: the line to show, counted so a repeat still moves. */
  jump: { line: number; count: number } | null;
  /** The folder pane (Alt+E) and its width, kept in state.toml's `[editor]`. */
  paneShown: boolean;
  paneWidth: number;
  /** The editor settings (Ctrl+,) are open. */
  settingsOpen: boolean;
  /** Settings the vimrc and `:set` give, over config.toml's `[editor]`. */
  vimOverrides: Readonly<Record<string, number | boolean>>;
  /** The vimrc's lines Files can't do, listed (Review Focus 5). */
  vimProblems: readonly { line?: number; text: string }[];
  /** The folder pane's folder; null until a file or Alt+O gives one. */
  paneRoot: string | null;
  /** Ctrl+H in the folder pane. */
  paneHidden: boolean;
  /** Ctrl+Shift+N's box, and Ctrl+Shift+F's search in the folder pane's place. */
  finderOpen: boolean;
  searchOpen: boolean;
  /** Alt+I. */
  inspectorShown: boolean;
  /** The palette (Ctrl+Shift+P) is open over this key area's commands. */
  paletteArea: Area | null;
  /** The palette's commands run last, most recent first (this session). */
  paletteRecent: readonly string[];
  /** Ctrl+Shift+V (in place of the text) or Ctrl+K V (beside it). */
  preview: { toSide: boolean } | null;
  /** The text the preview or the JSON tree shows: the tab's, a moment after each change. */
  previewText: string;
}

/** `[editor]` as it applies: config.toml's, with the vimrc's and `:set`'s on top. */
export function effectiveConfig(): EditorConfig_Serialize | null {
  const { config, vimOverrides } = store;
  return config === null ? null : { ...config, ...vimOverrides };
}

let store: EditorStore = {
  config: null,
  keys: {},
  tabs: [],
  activeId: null,
  prompt: null,
  problem: null,
  caret: { line: 1, lines: 1, column: 1, selectedLines: 0 },
  isFollowing: false,
  jump: null,
  paneShown: true,
  paneWidth: 260,
  settingsOpen: false,
  vimOverrides: {},
  vimProblems: [],
  paneRoot: null,
  paneHidden: false,
  finderOpen: false,
  searchOpen: false,
  inspectorShown: false,
  paletteArea: null,
  paletteRecent: [],
  preview: null,
  previewText: "",
};
const listeners = new Set<() => void>();

export function getStore(): EditorStore {
  return store;
}

export function setStore(change: Partial<EditorStore>): void {
  store = { ...store, ...change };
  for (const listener of listeners) listener();
}

/** Changes one tab, by id. */
export function updateTab(id: number, change: Partial<Tab>): void {
  setStore({
    tabs: store.tabs.map((t) => (t.id === id ? { ...t, ...change } : t)),
  });
}

export function activeTab(): Tab | undefined {
  return store.tabs.find((t) => t.id === store.activeId);
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

export function useEditorStore(): EditorStore {
  return useSyncExternalStore(subscribe, getStore);
}
