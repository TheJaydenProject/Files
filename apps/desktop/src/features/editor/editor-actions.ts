// What the editor window does: open, save, close and move between tabs, go to a place,
// follow a growing file. CodeMirror's view is one for the window; each text tab keeps
// its own state, swapped into the view when the tab shows.

import { redo, undo } from "@codemirror/commands";
import {
  findNext as findNextMatch,
  findPrevious as findPreviousMatch,
  openSearchPanel,
} from "@codemirror/search";
import { ChangeSet, EditorState, StateEffect, Text } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import {
  commands,
  type Indent,
  type OpenedText_Serialize,
  type RestoredText_Serialize as RestoredText,
  type SettingValue,
} from "../../bindings";
import { activeByteView } from "./active-byte-view";
import { fileByteToPosition, parseGoTo, timestamp } from "./editor-model";
import {
  activeTab,
  type Caret,
  effectiveConfig,
  getStore,
  type SaveEncoding,
  setStore,
  type Tab,
  updateTab,
} from "./editor-store";
import {
  type CloseWhich,
  closeTabs,
  stepTab,
  tabFor,
  unsavedAmong,
} from "./editor-tabs";
import { indentEdits, levelWidth, unitOf } from "./indent-model";
import { restoredTab } from "./recovery";
import {
  afterSave,
  keepDelay,
  needsWrite,
  type SentTab,
  saveChanges,
  saveRefusal,
  saveRequest,
  serialQueue,
  tooLargeNote,
  unsavedChanges,
} from "./save-model";
import { buildExtensions, languageSlot, loadLanguage, wrapsFor } from "./setup";
import { blankLines, languageOf, nextTextSize, recordsAt } from "./status";
import { withoutOverride } from "./vimrc";

let view: EditorView | null = null;
/** Each text tab's CodeMirror state while it isn't the one shown. */
const states = new Map<number, EditorState>();
/** Each text tab's text as last read or saved, which "unsaved" compares with. */
const saved = new Map<number, Text>();
/** What was typed in a tab while its save ran, so the save's trims fit around it. */
const typedDuringSave = new Map<number, ChangeSet>();
/** A tab's saves, one after another. */
const queueSave = serialQueue();
let nextId = 1;

/** The file's name, the last part of its path. */
export function nameOf(path: string): string {
  return (
    path
      .split("\\")
      .filter((p) => p !== "")
      .at(-1) ?? path
  );
}

/** Puts CodeMirror's view in `host`; the returned function takes it away again. */
export function attachView(host: HTMLElement): () => void {
  const tab = activeTab();
  const state =
    (tab === undefined ? undefined : states.get(tab.id)) ??
    EditorState.create({ doc: "" });
  const made = new EditorView({
    parent: host,
    state,
    dispatchTransactions: (transactions, target) => {
      target.update(transactions);
      const shown = activeTab();
      const typed =
        shown === undefined ? undefined : typedDuringSave.get(shown.id);
      if (shown !== undefined && typed !== undefined) {
        typedDuringSave.set(
          shown.id,
          transactions.reduce((all, t) => all.compose(t.changes), typed),
        );
      }
      onUpdate(
        target.state,
        transactions.some((t) => t.docChanged),
      );
    },
  });
  view = made;
  return () => {
    made.destroy();
    if (view === made) view = null;
  };
}

/** A JSONL text's blank lines, found once per version of it (the cursor moves often). */
const blanksOf = new WeakMap<Text, number[]>();

function caretOf(state: EditorState, tab: Tab | undefined): Caret {
  const main = state.selection.main;
  const line = state.doc.lineAt(main.head);
  const selectedLines = main.empty
    ? 0
    : state.doc.lineAt(main.to).number - state.doc.lineAt(main.from).number + 1;
  const caret = {
    line: line.number,
    lines: state.doc.lines,
    column: main.head - line.from + 1,
    selectedLines,
  };
  if (tab === undefined || languageOf(tab.name) !== "jsonl") return caret;
  let blanks = blanksOf.get(state.doc);
  if (blanks === undefined) {
    blanks = blankLines(state.doc.iterLines());
    blanksOf.set(state.doc, blanks);
  }
  return { ...caret, ...recordsAt(state.doc.lines, blanks, line.number) };
}

function onUpdate(state: EditorState, docChanged: boolean): void {
  const tab = activeTab();
  if (tab === undefined || !tab.isText) return;
  states.set(tab.id, state);
  const isChanged = docChanged
    ? !(saved.get(tab.id)?.eq(state.doc) ?? false)
    : tab.isChanged;
  const cursor = state.selection.main.head;
  setStore({
    tabs: getStore().tabs.map((t) =>
      t.id === tab.id ? { ...t, isChanged, cursor } : t,
    ),
    caret: caretOf(state, tab),
  });
  const needsText = getStore().preview !== null || tab.formatOn;
  if (docChanged && needsText) schedulePreview();
  if (docChanged) keepUnsavedSoon();
}

let keepTimer: ReturnType<typeof setTimeout> | undefined;
/** When the oldest change not yet sent to Rust was made; null when none waits. */
let keepWaitingSince: number | null = null;
/** The unsaved tabs as Rust was last sent them. */
let sentTabs: ReadonlyMap<number, SentTab> = new Map();
/** The tabs the last too-large note named, so each note shows once. */
let notedTooLarge = "";

/**
 * Sends Rust what changed in the unsaved tabs once typing rests for a second, and every
 * few seconds while it goes on (at once with `now`), so a Windows restart that won't
 * wait still leaves a copy (DESIGN 10).
 */
export function keepUnsavedSoon(now = false): void {
  clearTimeout(keepTimer);
  if (now) {
    sendUnsaved();
    return;
  }
  const at = Date.now();
  keepWaitingSince ??= at;
  keepTimer = setTimeout(sendUnsaved, keepDelay(at, keepWaitingSince));
}

function sendUnsaved(): void {
  keepWaitingSince = null;
  const { request, sent, tooLarge } = unsavedChanges(
    getStore().tabs,
    (t) => {
      const tab = getStore().tabs.find((x) => x.id === t.id);
      return tab === undefined ? undefined : stateOf(tab)?.doc;
    },
    sentTabs,
  );
  const isSame =
    request.changed.length === 0 &&
    request.unsaved.length === sentTabs.size &&
    request.unsaved.every((id) => sentTabs.has(id));
  sentTabs = sent;
  const named = tooLarge.join("\n");
  if (named !== notedTooLarge) {
    notedTooLarge = named;
    if (tooLarge.length > 0) setStore({ problem: tooLargeNote(tooLarge) });
  }
  if (!isSame) void commands.editorKeepUnsaved(request);
}

/** The JSON tree's edits: changes to the text shown, which undo takes back. */
export function applyChanges(
  changes: readonly { from: number; to: number; insert: string }[],
): boolean {
  const tab = activeTab();
  if (view === null || tab === undefined || !tab.isText) return false;
  if (tab.readOnly) {
    setStore({ problem: tab.note ?? "This file opened read-only." });
    return false;
  }
  view.dispatch({ changes: [...changes] });
  refreshPreview();
  return true;
}

/** u and Ctrl+R in the JSON tree: the text's own undo and redo. */
export function historyStep(way: "undo" | "redo"): void {
  if (view === null) return;
  if (way === "undo") undo(view);
  else redo(view);
  refreshPreview();
}

let previewTimer = 0;

/** The preview follows the text a moment after typing pauses. */
function schedulePreview(): void {
  window.clearTimeout(previewTimer);
  previewTimer = window.setTimeout(refreshPreview, 250);
}

/** The preview shows the text of the tab shown, now. */
export function refreshPreview(): void {
  const tab = activeTab();
  const state = tab === undefined ? undefined : stateOf(tab);
  setStore({ previewText: state?.doc.toString() ?? "" });
}

/** A tab takes its extensions again (its format mode changed). */
export function reconfigureTab(id: number): void {
  const tab = getStore().tabs.find((t) => t.id === id);
  if (tab === undefined || !tab.isText) return;
  const effects = StateEffect.reconfigure.of(extensionsFor(tab));
  if (id === getStore().activeId && view !== null) {
    view.dispatch({ effects });
    return;
  }
  const state = states.get(id);
  if (state !== undefined) states.set(id, state.update({ effects }).state);
}

/** The extensions of a tab's CodeMirror state, from the settings and its file. */
function extensionsFor(tab: Tab) {
  const config = effectiveConfig();
  if (config === null) return [];
  return buildExtensions(config, {
    language: languageOf(tab.name),
    readOnly: tab.readOnly,
    keepsCr: tab.eol === "Mixed",
    formatOn: tab.formatOn,
    indent: tab.indent,
    name: tab.name,
  });
}

function makeState(tab: Tab, text: string, cursor: number): EditorState {
  const state = EditorState.create({
    doc: text,
    selection: { anchor: Math.min(Math.max(0, cursor), text.length) },
    extensions: extensionsFor(tab),
  });
  applyLanguage(tab.id, languageOf(tab.name));
  return state;
}

/** Once the language's pack has loaded, the tab's text takes it. */
function applyLanguage(id: number, language: string): void {
  void loadLanguage(language).then((extension) => {
    const effects = languageSlot.reconfigure(extension);
    const tab = getStore().tabs.find((t) => t.id === id);
    if (tab === undefined || languageOf(tab.name) !== language) return;
    if (getStore().activeId === id && view !== null) {
      view.dispatch({ effects });
      return;
    }
    const state = states.get(id);
    if (state !== undefined) states.set(id, state.update({ effects }).state);
  });
}

/** A setting changed by hand (Alt+Z, the settings panel) takes over from the vimrc's
 * and `:set`'s value for it, which would otherwise keep winning. */
export function yieldVimOverride(key: string): void {
  const overrides = getStore().vimOverrides;
  const rest = withoutOverride(overrides, key);
  if (rest === overrides) return;
  setStore({ vimOverrides: rest });
  reconfigureAll();
}

function saveSetting(key: string, value: SettingValue): void {
  yieldVimOverride(key);
  void commands.settingsSet({ key: `editor.${key}`, value }).then((result) => {
    if (result.status === "error") setStore({ problem: result.error.message });
  });
}

/** Ctrl+F, F3 and Shift+F3: CodeMirror's find, in the text shown. */
export function find(way: "open" | "next" | "previous"): void {
  if (view === null || activeTab()?.isText !== true) return;
  if (way === "open") openSearchPanel(view);
  else if (way === "next") findNextMatch(view);
  else findPreviousMatch(view);
}

/** Whether the text shown wraps (Markdown by wrap_prose, the rest by wrap). */
export function isWrapped(): boolean {
  const config = effectiveConfig();
  const tab = activeTab();
  return config !== null && tab !== undefined
    ? wrapsFor(config, languageOf(tab.name))
    : false;
}

/** Alt+Z: the wrap setting for this kind of file, the other way. */
export function toggleWrap(): void {
  const tab = activeTab();
  if (tab === undefined || getStore().config === null) return;
  const key = languageOf(tab.name) === "markdown" ? "wrap_prose" : "wrap";
  saveSetting(key, { kind: "bool", value: !isWrapped() });
}

/** Alt+M. */
export function toggleMinimap(): void {
  const config = getStore().config;
  if (config !== null) {
    saveSetting("minimap", { kind: "bool", value: !config.minimap });
  }
}

/** Ctrl+=, Ctrl+- and Ctrl+0. */
export function changeTextSize(how: "bigger" | "smaller" | "reset"): void {
  const config = getStore().config;
  if (config === null) return;
  saveSetting("text_size", {
    kind: "int",
    value: nextTextSize(config.text_size, how),
  });
}

/** The settings changed: every text tab takes the new extensions. */
export function reconfigureAll(): void {
  for (const tab of getStore().tabs) {
    if (!tab.isText) continue;
    const effects = StateEffect.reconfigure.of(extensionsFor(tab));
    if (tab.id === getStore().activeId && view !== null) {
      view.dispatch({ effects });
      continue;
    }
    const state = states.get(tab.id);
    if (state !== undefined)
      states.set(tab.id, state.update({ effects }).state);
  }
}

/** Shows the tab `id` (null: none), keeping the state of the one shown before. */
export function activate(id: number | null): void {
  const current = activeTab();
  if (view !== null && current?.isText === true) {
    states.set(current.id, view.state);
  }
  setStore({ activeId: id, prompt: null });
  const tab = activeTab();
  const state = tab === undefined ? undefined : states.get(tab.id);
  if (view === null) return;
  if (state === undefined) {
    view.setState(EditorState.create({ doc: "" }));
    return;
  }
  view.setState(state);
  setStore({ caret: caretOf(state, tab) });
  if (getStore().preview !== null || tab?.formatOn === true) refreshPreview();
  const shown = view;
  requestAnimationFrame(() => {
    shown.requestMeasure();
    shown.focus();
  });
}

function tabOf(
  id: number,
  path: string,
  opened: OpenedText_Serialize,
  cursor: number,
): Tab {
  return {
    id,
    path,
    name: nameOf(path),
    encoding: opened.encoding,
    bom: opened.bom,
    eol: opened.eol,
    readOnly: opened.readOnly,
    note: opened.note,
    size: opened.size,
    isBinary: opened.isBinary,
    isText: opened.text !== null,
    isChanged: false,
    cursor,
    totalLines: 0,
    topLine: 0,
    // The file as read: a save finds it changed by another program by this.
    stamp: { size: opened.size, modifiedMs: opened.modifiedMs },
    formatOn: false,
    bytesOn: opened.isBinary,
    indent:
      getStore().config?.detect_indent === false ? null : unitOf(opened.indent),
  };
}

/** A file too big to edit: its lines counted (the whole file is read once). */
async function countLines(id: number, path: string): Promise<void> {
  const result = await commands.editorLines({ path, first: 0, count: 0 });
  if (result.status === "error") {
    setStore({ problem: result.error.message });
    return;
  }
  updateTab(id, { totalLines: result.data.total });
}

/** A tab kept from last time whose file can't be read now: kept, saying why. */
function unreachableTab(
  id: number,
  path: string,
  cursor: number,
  why: string,
): Tab {
  return {
    id,
    path,
    name: nameOf(path),
    encoding: "UTF-8",
    bom: false,
    eol: "Lf",
    readOnly: true,
    note: `This file can't be reached now (${why}). Its tab stays for when it can: F5 tries again.`,
    size: 0,
    isBinary: false,
    isText: false,
    isChanged: false,
    cursor,
    totalLines: 0,
    topLine: 0,
    stamp: null,
    formatOn: false,
    bytesOn: false,
    indent: null,
    isUnreachable: true,
  };
}

/**
 * Opens `path` in a tab of its own, or finds the tab holding it; its id, or null. A
 * tab kept from last time (`isKept`) that can't be read stays as an unreachable tab.
 */
async function openFile(
  path: string,
  cursor: number,
  isKept: boolean,
): Promise<number | null> {
  const open = tabFor(getStore().tabs, path);
  if (open >= 0) return getStore().tabs[open]?.id ?? null;
  const result = await commands.editorOpen({ path });
  if (result.status === "error") {
    if (!isKept) {
      setStore({ problem: result.error.message });
      return null;
    }
    const tab = unreachableTab(nextId++, path, cursor, result.error.message);
    setStore({ tabs: [...getStore().tabs, tab] });
    return tab.id;
  }
  // Opened twice at once (a double Enter): the first tab stands.
  const again = tabFor(getStore().tabs, path);
  if (again >= 0) return getStore().tabs[again]?.id ?? null;
  const tab = tabOf(nextId++, path, result.data, cursor);
  if (tab.isText) {
    const state = makeState(tab, result.data.text ?? "", cursor);
    states.set(tab.id, state);
    saved.set(tab.id, state.doc);
  }
  setStore({ tabs: [...getStore().tabs, tab] });
  if (!tab.isText && !tab.isBinary) void countLines(tab.id, path);
  return tab.id;
}

/**
 * Opens files as tabs, in order, and shows the last; `cursors` (by lowercased path)
 * come with the tabs kept from last time, which stay even when their file can't be
 * read now.
 */
export async function openPaths(
  paths: readonly string[],
  cursors?: ReadonlyMap<string, number>,
): Promise<void> {
  let last: number | null = null;
  for (const path of paths) {
    const kept = cursors?.get(path.toLowerCase());
    const id = await openFile(path, kept ?? 0, kept !== undefined);
    if (id !== null) last = id;
  }
  if (last !== null) activate(last);
}

/**
 * Puts back the copies kept when Windows ended a session (DESIGN 10): each into its
 * file's tab as unsaved changes, written the way the file was when the copy was kept,
 * so Ctrl+S saves the file through the usual checks; a copy whose file is gone opens as
 * a new text, whose save asks where.
 */
export async function restoreTexts(
  restores: readonly RestoredText[],
): Promise<void> {
  let last: number | null = null;
  for (const restore of restores) {
    const opened =
      restore.path === null ? null : await openFile(restore.path, 0, false);
    const fileTab = getStore().tabs.find((t) => t.id === opened);
    const tab = restoredTab(restore, fileTab, nextId);
    const isNew = tab.id !== fileTab?.id;
    if (isNew) nextId++;
    const state = makeState(tab, restore.text, 0);
    states.set(tab.id, state);
    if (isNew) {
      saved.set(tab.id, Text.empty);
      setStore({ tabs: [...getStore().tabs, tab] });
    } else {
      // The file as read stays what "unsaved" compares with.
      const isChanged = !(saved.get(tab.id)?.eq(state.doc) ?? false);
      updateTab(tab.id, { ...tab, isChanged });
      if (tab.id === getStore().activeId && view !== null) view.setState(state);
    }
    last = tab.id;
  }
  if (last !== null) activate(last);
}

/** Alt+N: a new text, in the line ends `new_eol` names. */
export function newText(): void {
  const count = getStore().tabs.filter((t) => t.path === null).length;
  const tab: Tab = {
    id: nextId++,
    path: null,
    name: count === 0 ? "New text" : `New text ${count + 1}`,
    encoding: "UTF-8",
    bom: false,
    eol: getStore().config?.new_eol === "CRLF" ? "CrLf" : "Lf",
    readOnly: false,
    note: null,
    size: 0,
    isBinary: false,
    isText: true,
    isChanged: false,
    cursor: 0,
    totalLines: 0,
    topLine: 0,
    stamp: null,
    formatOn: false,
    bytesOn: false,
    indent: null,
  };
  const state = makeState(tab, "", 0);
  states.set(tab.id, state);
  saved.set(tab.id, state.doc);
  setStore({ tabs: [...getStore().tabs, tab] });
  activate(tab.id);
}

/** Closes tabs; with unsaved changes among them it asks first, unless `force`. */
export function close(which: CloseWhich, force = false): void {
  const { tabs, activeId } = getStore();
  const at = tabs.findIndex((t) => t.id === activeId);
  if (at < 0) return;
  const unsaved = unsavedAmong(tabs, at, which);
  if (unsaved.length > 0 && !force) {
    setStore({
      prompt: {
        kind: "unsaved",
        which,
        ids: unsaved.flatMap((i) => {
          const id = tabs[i]?.id;
          return id === undefined ? [] : [id];
        }),
      },
    });
    return;
  }
  const left = closeTabs(tabs, at, which);
  for (const tab of tabs) {
    if (left.tabs.includes(tab)) continue;
    states.delete(tab.id);
    saved.delete(tab.id);
    // Rust forgets the tab's byte edits too: closed unsaved, they're gone for good.
    if (tab.path !== null) void commands.bytesClose({ path: tab.path });
  }
  setStore({ tabs: left.tabs, prompt: null });
  activate(left.tabs[left.active]?.id ?? null);
}

/** Ctrl+Tab and Ctrl+Shift+Tab. */
export function stepTabBy(step: 1 | -1): void {
  const { tabs, activeId } = getStore();
  const at = tabs.findIndex((t) => t.id === activeId);
  const next = tabs[stepTab(at, tabs.length, step)];
  if (next !== undefined) activate(next.id);
}

/** The text of a tab as it is now. */
function stateOf(tab: Tab): EditorState | undefined {
  return tab.id === getStore().activeId && view !== null
    ? view.state
    : states.get(tab.id);
}

/** An encoding to save in, and whether the file starts with a byte order mark. */
/** The person's answer to a save's question: Overwrite a file changed elsewhere, or
 * Replace the file Save as found under the name. */
export type SaveAnswer = "overwrite" | "replace";

/** Saves `tab` to `path`, in its encoding (or `as`, which the tab keeps once saved) and
 * line ends; false when it wasn't saved, or waits for an answer (final review C1, C2:
 * a file another program changed, or a name that's taken, asks first). A tab's saves
 * run one after another. */
export function saveTab(
  tab: Tab,
  path: string,
  as?: SaveEncoding,
  answer?: SaveAnswer,
): Promise<boolean> {
  return queueSave(tab.id, () => saveTabNow(tab.id, path, as, answer));
}

async function saveTabNow(
  id: number,
  path: string,
  as?: SaveEncoding,
  answer?: SaveAnswer,
): Promise<boolean> {
  const found = getStore().tabs.find((t) => t.id === id);
  if (found === undefined) return false;
  const tab = as === undefined ? found : { ...found, ...as };
  const refusal = saveRefusal(tab, path, getStore().tabs);
  if (refusal !== null) {
    setStore({ problem: refusal });
    return false;
  }
  // Nothing changed: the file stays exactly as it is.
  if (!needsWrite(found, path, as)) {
    setStore({ problem: null });
    return true;
  }
  // A tab in the byte view saves its bytes, never its (older) text over them.
  if (tab.bytesOn) return saveBytes(tab, path, answer);
  const state = stateOf(tab);
  if (state === undefined) return false;
  const config = getStore().config;
  const doc = state.doc;
  const trim = saveChanges(doc, {
    trimOnSave: config?.trim_on_save ?? false,
    finalNewline: config?.final_newline ?? false,
  });
  const { expected, replace } = saveRequest(found, path, answer);
  typedDuringSave.set(id, ChangeSet.empty(doc.length));
  const result = await commands.editorSave({
    path,
    text: trim.apply(doc).toString(),
    encoding: tab.encoding,
    bom: tab.bom,
    eol: tab.eol,
    expected,
    replace,
  });
  const typed = typedDuringSave.get(id) ?? ChangeSet.empty(doc.length);
  typedDuringSave.delete(id);
  if (result.status === "error") {
    setStore({ problem: result.error.message });
    return false;
  }
  const outcome = result.data;
  if (outcome.kind !== "saved") {
    setStore({
      prompt: {
        kind: outcome.kind === "changed" ? "save-changed" : "save-replace",
        id,
        path,
        ...(as === undefined ? {} : { as }),
      },
    });
    return false;
  }
  // The tab shows the save's trims, fitted around what was typed while it ran, and
  // stays unsaved when something was.
  const { apply, file } = afterSave(doc, trim, typed);
  saved.set(id, file);
  if (!apply.empty) {
    if (id === getStore().activeId && view !== null) {
      view.dispatch({ changes: apply });
    } else {
      const now = states.get(id);
      if (now !== undefined)
        states.set(id, now.update({ changes: apply }).state);
    }
  }
  const current = stateOf(tab)?.doc ?? file;
  updateTab(id, {
    path,
    name: nameOf(path),
    encoding: tab.encoding,
    bom: tab.bom,
    isChanged: !current.eq(file),
    readOnly: false,
    note: null,
    size: outcome.stamp.size,
    stamp: outcome.stamp,
  });
  setStore({ problem: null });
  return true;
}

/**
 * The byte view's Save and Save as: its edits over the bytes, in the file itself, or in
 * a new file that the tab then shows (the old file stays as it was, as with text). A
 * name that's taken asks Replace it? first.
 */
async function saveBytes(
  tab: Tab,
  path: string,
  answer?: SaveAnswer,
): Promise<boolean> {
  const from = tab.path;
  if (from === null) return false;
  const failed = (message: string) => {
    setStore({ problem: message });
    return false;
  };
  if (path !== from) {
    const info = await commands.bytesOpen({ path: from });
    if (info.status === "error") return failed(info.error.message);
    const saved = await commands.bytesSaveRange({
      path: from,
      offset: 0,
      len: info.data.len,
      target: path,
      replace: answer === "replace",
    });
    if (saved.status === "error") return failed(saved.error.message);
    if (saved.data.kind === "exists") {
      setStore({ prompt: { kind: "save-replace", id: tab.id, path } });
      return false;
    }
    await commands.bytesClose({ path: from });
    updateTab(tab.id, { path, name: nameOf(path), isChanged: false });
    return true;
  }
  const result = await commands.bytesSave({ path });
  if (result.status === "error") return failed(result.error.message);
  updateTab(tab.id, { isChanged: false });
  if (tab.id === getStore().activeId) activeByteView()?.reopen();
  setStore({ problem: null });
  return true;
}

/** Ctrl+S and Ctrl+Shift+S: a new text, or Save as, asks where. True once saved. */
export async function save(asNew: boolean): Promise<boolean> {
  const tab = activeTab();
  if (tab === undefined || (!tab.isText && !tab.bytesOn)) return false;
  if (asNew || tab.path === null) {
    setStore({ prompt: { kind: "save-as", text: tab.path ?? "" } });
    return false;
  }
  // saveTab refuses a read-only text over its own file (the byte view's are fine).
  return saveTab(tab, tab.path);
}

/** Puts what the file holds now into its tab (and its stamp, which later saves check). */
function refill(tab: Tab, opened: OpenedText_Serialize, toEnd: boolean): void {
  if (tab.path === null) return;
  const fresh: Tab = {
    ...tabOf(tab.id, tab.path, opened, tab.cursor),
    topLine: tab.topLine,
    formatOn: tab.formatOn,
    bytesOn: tab.bytesOn || opened.isBinary,
  };
  if (fresh.isText) {
    const text = opened.text ?? "";
    const cursor = toEnd ? text.length : Math.min(tab.cursor, text.length);
    const state = makeState(fresh, text, cursor);
    states.set(tab.id, state);
    saved.set(tab.id, state.doc);
    updateTab(tab.id, { ...fresh, cursor });
    if (getStore().activeId === tab.id && view !== null) {
      view.setState(state);
      view.dispatch({
        effects: EditorView.scrollIntoView(cursor, { y: "end" }),
      });
      setStore({ caret: caretOf(state, fresh) });
      // The preview and the JSON tree take the new text: the tree's edits use its
      // offsets, and the old text's would land in the wrong places.
      refreshPreview();
    }
    return;
  }
  states.delete(tab.id);
  saved.delete(tab.id);
  updateTab(tab.id, fresh);
  if (!fresh.isBinary) void countLines(tab.id, tab.path);
}

/**
 * Reopen with encoding…: the file read again in `encoding` (final review I15: a text
 * read in the wrong encoding is fixed here, its save advice followed with Save with
 * encoding…). Unsaved changes stop it: reading again would lose them.
 */
export async function reopenWith(encoding: string): Promise<void> {
  const tab = activeTab();
  if (tab === undefined || tab.path === null) return;
  if (tab.isChanged) {
    setStore({
      problem:
        "Save or undo the changes first: reopening reads the file again, and they'd be lost.",
    });
    return;
  }
  const result = await commands.editorOpen({ path: tab.path, encoding });
  if (result.status === "error") {
    setStore({ problem: result.error.message });
    return;
  }
  refill(tab, result.data, false);
  setStore({ problem: null });
}

/** F5: reads the file again; unsaved changes are asked about first, unless `force`. */
export async function reload(force = false): Promise<void> {
  const tab = activeTab();
  if (tab === undefined || tab.path === null) return;
  if (tab.isChanged && !force) {
    setStore({ prompt: { kind: "reload", id: tab.id } });
    return;
  }
  const bytes = tab.bytesOn ? activeByteView() : null;
  if (bytes !== null) {
    bytes.reopen();
    setStore({ prompt: null });
    return;
  }
  const result = await commands.editorOpen({ path: tab.path });
  if (result.status === "error") {
    setStore({ problem: result.error.message });
    return;
  }
  refill(tab, result.data, false);
  setStore({ prompt: null });
}

/**
 * Convert indentation to spaces / to tabs / Indent with…: every line's indent written
 * as `to`, a level being the width the text indents by now; one undo step takes it back.
 */
export async function convertIndent(to: Indent): Promise<void> {
  const tab = activeTab();
  const config = effectiveConfig();
  if (view === null || tab === undefined || !tab.isText || config === null)
    return;
  if (tab.readOnly) {
    setStore({ problem: tab.note ?? "This file opened read-only." });
    return;
  }
  const shown = view;
  const before = shown.state.doc.toString();
  const after = await commands.editorConvertIndent({
    text: before,
    to,
    tabWidth: levelWidth(tab.indent, config),
  });
  // Typed into meanwhile: converting the old text would undo the typing.
  if (shown.state.doc.toString() !== before || activeTab()?.id !== tab.id) {
    return;
  }
  const changes = indentEdits(before, after);
  if (changes.length > 0) shown.dispatch({ changes });
  updateTab(tab.id, { indent: unitOf(to) });
  reconfigureTab(tab.id);
}

/** Whether the text shown indents with spaces: its own indent, else `expandtab`. */
export function indentsWithSpaces(): boolean {
  const tab = activeTab();
  if (tab?.indent != null) return tab.indent !== "\t";
  return effectiveConfig()?.expandtab ?? true;
}

/** "Indent with spaces" (the `expandtab` switch, a palette command too): the setting,
 * and new indents in the text shown. Indents already there stay; Convert changes them. */
export function toggleExpandtab(): void {
  const config = effectiveConfig();
  if (config === null) return;
  const spaces = !indentsWithSpaces();
  saveSetting("expandtab", { kind: "bool", value: spaces });
  const tab = activeTab();
  if (tab === undefined || !tab.isText) return;
  const width = levelWidth(null, { ...config, expandtab: true });
  updateTab(tab.id, { indent: spaces ? " ".repeat(width) : "\t" });
  reconfigureTab(tab.id);
}

/** F4: the local date and time at the cursor. */
export function insertTime(): void {
  if (view === null || activeTab()?.isText !== true) return;
  view.dispatch(view.state.replaceSelection(timestamp(new Date())));
  view.focus();
}

/** Ctrl+G's answer: a line, a percent of the way down, or a byte of the file. */
export async function goTo(text: string): Promise<void> {
  const where = parseGoTo(text);
  const tab = activeTab();
  setStore({ prompt: null });
  if (tab === undefined) return;
  if (where === null) {
    setStore({
      problem: `“${text}” isn't a line, a percent or @byte: try 120, 50% or @4096.`,
    });
    return;
  }
  if (tab.isText && view !== null) {
    const doc = view.state.doc;
    let at: number;
    if (where.kind === "line") {
      at = doc.line(Math.min(where.line, doc.lines)).from;
    } else if (where.kind === "percent") {
      at = doc.line(
        Math.max(1, Math.round((doc.lines * where.percent) / 100)),
      ).from;
    } else {
      at = fileByteToPosition(doc.toString(), where.offset, {
        encoding: tab.encoding,
        bom: tab.bom,
        crlf: tab.eol === "CrLf",
      });
    }
    view.dispatch({
      selection: { anchor: at },
      effects: EditorView.scrollIntoView(at, { y: "center" }),
    });
    view.focus();
    return;
  }
  if (tab.isBinary || tab.path === null) return;
  let line: number;
  if (where.kind === "line") {
    line = where.line - 1;
  } else if (where.kind === "percent") {
    line = Math.round(((tab.totalLines - 1) * where.percent) / 100);
  } else {
    const result = await commands.editorLineAtByte({
      path: tab.path,
      offset: where.offset,
    });
    if (result.status === "error") {
      setStore({ problem: result.error.message });
      return;
    }
    line = result.data;
  }
  jumpTo(line);
}

/** Shows line `line` (from 0) of a big file. */
function jumpTo(line: number): void {
  const count = (getStore().jump?.count ?? 0) + 1;
  setStore({ jump: { line: Math.max(0, line), count } });
}

/**
 * Alt+F's watch, once a second: a file that grew or changed is read again and shown at
 * its end; a tab with unsaved changes is left alone.
 */
export async function followOnce(): Promise<void> {
  const tab = activeTab();
  if (tab === undefined || tab.path === null || tab.isChanged) return;
  const stamp = await commands.editorStamp({ path: tab.path });
  if (stamp.status === "error") return;
  const now = stamp.data;
  if (
    tab.stamp !== null &&
    tab.stamp.size === now.size &&
    tab.stamp.modifiedMs === now.modifiedMs
  ) {
    return;
  }
  updateTab(tab.id, { stamp: now });
  // The first look only notes where the file stands.
  if (tab.stamp === null) {
    if (!tab.isText && !tab.isBinary) jumpTo(tab.totalLines);
    return;
  }
  const result = await commands.editorOpen({ path: tab.path });
  if (result.status === "error") return;
  const current = activeTab();
  if (current?.id !== tab.id || current.isChanged) return;
  refill({ ...current, stamp: now }, result.data, true);
  if (!current.isText && !current.isBinary) {
    const lines = await commands.editorLines({
      path: tab.path,
      first: 0,
      count: 0,
    });
    if (lines.status === "ok") jumpTo(lines.data.total - 1);
  }
}

/** Gives the text area the keyboard. */
export function focusText(): void {
  view?.focus();
}

/** The text shown and the cursor in it, now (Copy JSON path in the text). */
export function textAndCursor(): { text: string; cursor: number } | null {
  if (view === null || activeTab()?.isText !== true) return null;
  return {
    text: view.state.doc.toString(),
    cursor: view.state.selection.main.head,
  };
}

/** Whether the text area has the keyboard. */
export function isTextFocused(): boolean {
  return view?.hasFocus ?? false;
}

/** Opens `path` and puts the cursor at `line` and `column` (from 1), as a search found. */
export async function openAt(
  path: string,
  line: number,
  column: number,
): Promise<void> {
  await openPaths([path]);
  const tab = activeTab();
  if (
    tab === undefined ||
    view === null ||
    tab.path?.toLowerCase() !== path.toLowerCase()
  ) {
    return;
  }
  if (!tab.isText) {
    jumpTo(line - 1);
    return;
  }
  const doc = view.state.doc;
  const at = doc.line(Math.min(Math.max(1, line), doc.lines));
  const pos = Math.min(at.to, at.from + Math.max(0, column - 1));
  view.dispatch({
    selection: { anchor: pos },
    effects: EditorView.scrollIntoView(pos, { y: "center" }),
  });
  view.focus();
}
