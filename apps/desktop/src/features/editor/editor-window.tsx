import { useEffect, useMemo, useRef } from "react";
import { commands, events } from "../../bindings";
import { createDispatcher, fieldKeepsKey } from "../../commands/dispatcher";
import { buildKeymap } from "../../commands/keymap";
import { type Area, getCommand, listCommands } from "../../commands/registry";
import { isInDialogKeepingKeys } from "../../components/dialog-keys";
import { formatSize } from "../../lib/format-size";
import { Titlebar } from "../frame/titlebar";
import { Palette } from "../palette/palette";
import { paletteItems } from "../palette/palette-model";
import { activeByteView } from "./active-byte-view";
import { type EditorWindowControls, setActiveEditor } from "./active-editor";
import { hasJsonTree, jsonTreeControls } from "./active-json-tree";
import { BigFileView } from "./big-file-view";
import { ByteView } from "./byte-view";
import {
  activate,
  attachView,
  changeTextSize,
  close,
  convertIndent,
  find,
  focusText,
  followOnce,
  goTo,
  indentsWithSpaces,
  insertTime,
  isTextFocused,
  isWrapped,
  keepUnsavedSoon,
  nameOf,
  newText,
  openAt,
  openPaths,
  reconfigureTab,
  refreshPreview,
  reload,
  reopenWith,
  restoreTexts,
  save,
  saveTab,
  stepTabBy,
  textAndCursor,
  toggleExpandtab,
  toggleMinimap,
  toggleWrap,
} from "./editor-actions";
import { editorKeepsKey, editorTitle } from "./editor-model";
import { EditorSettings } from "./editor-settings";
import {
  activeTab,
  effectiveConfig,
  getStore,
  type Prompt,
  setStore,
  type Tab,
  updateTab,
  useEditorStore,
} from "./editor-store";
import { keptTabs, sessionKeeper } from "./editor-tabs";
import { FileFinder, FolderSearch } from "./finder";
import { FolderPane, folderOf } from "./folder-pane";
import { levelWidth, parseIndentWith } from "./indent-model";
import { Inspector } from "./inspector";
import { JsonTree } from "./json-tree";
import { pathAt } from "./json-tree-model";
import { MarkdownPreview } from "./markdown-preview";
import { encodingChoice } from "./save-model";
import { indentLabel, wrapsFor } from "./setup";
import { languageOf, statusParts } from "./status";
import { defineExCommands, loadVimrc } from "./vim-mode";
import { searchWithCase } from "./vimrc";
import "./editor.css";

const CTX = { area: "editor" as const };

function runCommand(id: string): void {
  const command = getCommand(id);
  if (command === undefined) return;
  (async () => command.run(CTX))().catch((e: unknown) => {
    console.error(`Command ${id} failed:`, e);
  });
}

/** Enter in vim mode's `/` or `?` prompt: the query as `ignorecase` and `smartcase`
 * say (vim mode's own search keeps both on), rewritten before vim mode reads it. */
function caseVimSearch(e: KeyboardEvent): void {
  const input = e.target;
  if (e.key !== "Enter" || !(input instanceof HTMLInputElement)) return;
  if (input.closest(".cm-vim-panel") === null) return;
  const prefix = input.previousSibling?.textContent ?? "";
  const config = effectiveConfig();
  if ((prefix !== "/" && prefix !== "?") || config === null) return;
  input.value = searchWithCase(
    input.value,
    config.ignorecase,
    config.smartcase,
  );
}

/** Which key area a key press belongs to, by where the keyboard is. */
function areaOf(target: EventTarget | null): Area {
  if (!(target instanceof Element)) return "editor";
  if (target.closest(".editor-bytes") !== null) return "bytes";
  if (target.closest(".editor-tree") !== null) return "jsontree";
  return "editor";
}

/** Whether the focused element keeps a key from the window's commands. */
function keepsKey(e: KeyboardEvent): boolean {
  const target = e.target;
  if (!(target instanceof Element)) return false;
  // The text and CodeMirror's own boxes (find): typing stays, chords are the window's.
  if (target.closest(".cm-editor") !== null) return editorKeepsKey(e);
  if (
    target instanceof HTMLInputElement ||
    target instanceof HTMLTextAreaElement
  ) {
    return fieldKeepsKey("text", e);
  }
  return false;
}

const controls: EditorWindowControls = {
  save: (asNew) => void save(asNew),
  saveWithEncoding: () => {
    const tab = activeTab();
    if (tab?.isText !== true) return;
    const text = tab.bom ? `${tab.encoding} with BOM` : tab.encoding;
    setStore({ prompt: { kind: "save-encoding", text } });
  },
  reopenWithEncoding: () => {
    const tab = activeTab();
    if (tab === undefined || tab.path === null) return;
    setStore({ prompt: { kind: "reopen-encoding", text: tab.encoding } });
  },
  reload: () => void reload(),
  insertTime,
  close: (which) => close(which),
  stepTab: stepTabBy,
  newText,
  open: () => {
    const path = activeTab()?.path ?? null;
    const folder =
      path === null ? "" : path.slice(0, path.lastIndexOf("\\") + 1);
    setStore({ prompt: { kind: "open", text: folder } });
  },
  goTo: () => setStore({ prompt: { kind: "go-to", text: "" } }),
  isFollowing: () => getStore().isFollowing,
  toggleFollow: () => {
    const isFollowing = !getStore().isFollowing;
    // Following starts from where the file stands now.
    const tab = activeTab();
    if (tab !== undefined) updateTab(tab.id, { stamp: null });
    setStore({ isFollowing });
  },
  find: () => find("open"),
  findNext: () => find("next"),
  findPrevious: () => find("previous"),
  isWrapped,
  toggleWrap,
  hasMinimap: () => getStore().config?.minimap ?? false,
  toggleMinimap,
  openSettings: () => setStore({ settingsOpen: true }),
  textSize: changeTextSize,
  paneShown: () => getStore().paneShown,
  togglePane: () => {
    const paneShown = !getStore().paneShown;
    setStore({ paneShown, searchOpen: false });
    if (paneShown) ensurePaneRoot();
    else focusText();
  },
  openFolder: () =>
    setStore({
      prompt: { kind: "open-folder", text: getStore().paneRoot ?? "" },
    }),
  findFile: () => {
    if (ensurePaneRoot()) setStore({ finderOpen: true });
  },
  searchFolder: () => {
    if (ensurePaneRoot()) setStore({ searchOpen: true, paneShown: true });
  },
  showsHidden: () => getStore().paneHidden,
  toggleHidden: () => setStore({ paneHidden: !getStore().paneHidden }),
  switchFocus: () => {
    const side = document.querySelector<HTMLElement>(
      ".editor-search input, .editor-folder-tree, .editor-inspector",
    );
    if (isTextFocused() && side !== null) side.focus();
    else focusText();
  },
  isFormatOn: () => activeTab()?.formatOn ?? false,
  toggleFormat: () => {
    const tab = activeTab();
    if (tab !== undefined && hasFormatMode(tab)) {
      updateTab(tab.id, { formatOn: !tab.formatOn });
      reconfigureTab(tab.id);
      refreshPreview();
      // The JSON tree takes the keyboard when it shows; the text when it goes.
      requestAnimationFrame(() => {
        const tree = document.querySelector<HTMLElement>(".editor-tree");
        if (tree !== null) tree.focus();
        else focusText();
      });
    }
  },
  markdownPreview: (toSide) => {
    const tab = activeTab();
    if (tab === undefined || languageOf(tab.name) !== "markdown") {
      setStore({ problem: "The preview shows Markdown files (.md)." });
      return;
    }
    const shown = getStore().preview;
    const preview =
      shown !== null && shown.toSide === toSide ? null : { toSide };
    setStore({ preview });
    if (preview !== null) refreshPreview();
    else focusText();
  },
  copyJsonPath: () => {
    const tab = activeTab();
    const language = tab === undefined ? "" : languageOf(tab.name);
    if (language !== "json" && language !== "jsonl") {
      setStore({ problem: "Copy JSON path works in a JSON or JSONL file." });
      return;
    }
    if (hasJsonTree()) {
      jsonTreeControls.copy("path");
      return;
    }
    const now = textAndCursor();
    if (now === null) return;
    const path = pathAt(now.text, language === "jsonl", now.cursor);
    if (path === null) {
      setStore({ problem: "The cursor is in no JSON value." });
      return;
    }
    void commands.editorClipboardSet({ text: path }).then((result) => {
      if (result.status === "error")
        setStore({ problem: result.error.message });
    });
  },
  bytesShown: () => activeTab()?.bytesOn ?? false,
  toggleBytes: () => {
    const tab = activeTab();
    if (tab === undefined) return;
    if (tab.path === null) {
      setStore({
        problem: "Save the text first: the byte view shows a file's bytes.",
      });
      return;
    }
    if (tab.isBinary) {
      setStore({ problem: "A binary file shows only its bytes." });
      return;
    }
    if (tab.isChanged) {
      setStore({
        problem: tab.bytesOn
          ? "Save the byte view's edits first (Ctrl+S)."
          : "Save first: the byte view shows the file as it is on disk.",
      });
      return;
    }
    if (tab.bytesOn) {
      // Back to the text, read again: the bytes may have been saved.
      void commands.bytesClose({ path: tab.path });
      updateTab(tab.id, { bytesOn: false });
      void reload(true);
      return;
    }
    updateTab(tab.id, { bytesOn: true });
    requestAnimationFrame(() =>
      document.querySelector<HTMLElement>(".editor-bytes")?.focus(),
    );
  },
  convertIndent: (to) => {
    const tab = activeTab();
    const config = effectiveConfig();
    if (tab === undefined || config === null) return;
    void convertIndent(
      to === "tabs"
        ? { kind: "tabs" }
        : { kind: "spaces", width: levelWidth(tab.indent, config) },
    );
  },
  indentWith: () => {
    if (activeTab()?.isText === true) {
      setStore({ prompt: { kind: "indent-with", text: "" } });
    }
  },
  indentsWithSpaces,
  toggleExpandtab,
  openPalette: () =>
    setStore({ paletteArea: areaOf(document.activeElement), prompt: null }),
  inspectorShown: () => getStore().inspectorShown,
  toggleInspector: () =>
    setStore({ inspectorShown: !getStore().inspectorShown }),
};

/** JSON, JSONL and Markdown have a format mode: the JSON tree, Markdown's styling. */
function hasFormatMode(tab: Tab): boolean {
  return ["json", "jsonl", "markdown"].includes(languageOf(tab.name));
}

/** The folder pane's folder, from the file shown when none was opened; false for none. */
function ensurePaneRoot(): boolean {
  if (getStore().paneRoot !== null) return true;
  const path = activeTab()?.path ?? null;
  if (path === null) {
    setStore({
      prompt: { kind: "open-folder", text: "" },
    });
    return false;
  }
  setStore({ paneRoot: folderOf(path) });
  return true;
}

/** The bar between the folder pane and the text: drag it, or Left and Right on it. */
function PaneResizer(props: { width: number }) {
  const { width } = props;
  const clampWidth = (w: number) => Math.min(640, Math.max(160, Math.round(w)));
  return (
    // biome-ignore lint/a11y/useSemanticElements: a focusable splitter has no element of its own.
    <div
      className="editor-resizer"
      role="separator"
      aria-orientation="vertical"
      aria-label="Folder pane width"
      aria-valuenow={width}
      aria-valuemin={160}
      aria-valuemax={640}
      tabIndex={0}
      onPointerDown={(e) => {
        const startX = e.clientX;
        e.currentTarget.setPointerCapture(e.pointerId);
        const move = (m: PointerEvent) =>
          setStore({ paneWidth: clampWidth(width + m.clientX - startX) });
        const stop = () => {
          window.removeEventListener("pointermove", move);
          window.removeEventListener("pointerup", stop);
        };
        window.addEventListener("pointermove", move);
        window.addEventListener("pointerup", stop);
      }}
      onKeyDown={(e) => {
        const step =
          e.key === "ArrowLeft" ? -16 : e.key === "ArrowRight" ? 16 : 0;
        if (step === 0) return;
        e.preventDefault();
        setStore({ paneWidth: clampWidth(width + step) });
      }}
    />
  );
}

/** The byte view's edits mark its tab unsaved (a stable function, for its effect). */
function markBytesChanged(isChanged: boolean): void {
  const tab = activeTab();
  if (tab !== undefined && tab.isChanged !== isChanged) {
    updateTab(tab.id, { isChanged });
  }
}

/** A problem to show under the tabs (a stable function, for effects that take it). */
function showProblem(message: string): void {
  setStore({ problem: message });
}

function openFromPane(path: string): void {
  setStore({ finderOpen: false });
  void openPaths([path]);
}

/** The answer to the close question: save every changed tab, or let them go, then close. */
async function closeWindow(saveFirst: boolean): Promise<void> {
  setStore({ prompt: null });
  if (saveFirst) {
    for (const tab of getStore().tabs) {
      if (!tab.isChanged) continue;
      if (tab.path === null) {
        // A new text needs a name first: it shows, asking where.
        activate(tab.id);
        setStore({ prompt: { kind: "save-as", text: "" } });
        return;
      }
      if (!(await saveTab(tab, tab.path))) return;
    }
  }
  await commands.editorMarkUnsaved({ unsaved: false });
  await commands.windowClose();
}

/** The bar under the tabs: a path or a place to type, or a question with buttons. */
function PromptBar(props: { prompt: Prompt; tabs: readonly Tab[] }) {
  const { prompt, tabs } = props;
  const cancel = () => {
    setStore({ prompt: null });
    focusText();
  };
  const submit = (text: string) => {
    if (prompt.kind === "open") {
      setStore({ prompt: null });
      void openPaths([text.trim()]);
    } else if (prompt.kind === "save-as") {
      const tab = activeTab();
      setStore({ prompt: null });
      if (tab !== undefined && text.trim() !== "") {
        void saveTab(tab, text.trim());
      }
    } else if (prompt.kind === "save-encoding") {
      const tab = activeTab();
      const choice = encodingChoice(text);
      if (tab === undefined || choice === null) return;
      setStore({ prompt: null });
      // A new text has no file yet: Save as asks where, in the encoding chosen.
      if (tab.path === null) {
        updateTab(tab.id, choice);
        setStore({ prompt: { kind: "save-as", text: "" } });
        return;
      }
      void saveTab(tab, tab.path, choice);
    } else if (prompt.kind === "reopen-encoding") {
      const name = text.trim();
      if (name === "") return;
      setStore({ prompt: null });
      void reopenWith(name);
    } else if (prompt.kind === "go-to") {
      void goTo(text);
    } else if (prompt.kind === "indent-with") {
      const to = parseIndentWith(text);
      if (to === null) {
        setStore({
          problem: "Indent with takes a number of spaces (1 to 16) or tabs.",
        });
        return;
      }
      setStore({ prompt: null });
      void convertIndent(to);
    } else if (
      prompt.kind === "bytes-save-range" ||
      prompt.kind === "bytes-compare"
    ) {
      setStore({ prompt: null });
      activeByteView()?.submitPrompt(prompt.kind, text);
    } else if (prompt.kind === "open-folder") {
      const folder = text.trim().replace(/\\+$/, "") || text.trim();
      setStore({ prompt: null });
      if (folder !== "") {
        setStore({
          paneRoot: /^[a-z]:$/i.test(folder) ? `${folder}\\` : folder,
          paneShown: true,
          searchOpen: false,
        });
      }
    }
  };
  if (prompt.kind === "unsaved") {
    const names = prompt.ids
      .map((id) => tabs.find((t) => t.id === id)?.name)
      .filter((n) => n !== undefined);
    return (
      <div
        className="editor-prompt"
        role="alertdialog"
        aria-label="Unsaved changes"
      >
        <span>
          {names.length === 1
            ? `“${names[0]}” has unsaved changes.`
            : `${names.length} tabs have unsaved changes.`}
        </span>
        <button
          type="button"
          className="button"
          onClick={() => {
            void (async () => {
              for (const id of prompt.ids) {
                const tab = getStore().tabs.find((t) => t.id === id);
                if (tab === undefined) continue;
                if (tab.path === null) {
                  activate(tab.id);
                  setStore({ prompt: { kind: "save-as", text: "" } });
                  return;
                }
                if (!(await saveTab(tab, tab.path))) return;
              }
              close(prompt.which);
            })();
          }}
        >
          Save
        </button>
        <button
          type="button"
          className="button"
          onClick={() => close(prompt.which, true)}
        >
          Don't save
        </button>
        <button type="button" className="button" onClick={cancel}>
          Cancel
        </button>
      </div>
    );
  }
  if (prompt.kind === "save-changed") {
    const tab = tabs.find((t) => t.id === prompt.id);
    return (
      <div
        className="editor-prompt"
        role="alertdialog"
        aria-label="The file changed"
      >
        <span>
          “{nameOf(prompt.path)}” changed on disk since it was opened here.
        </span>
        <button
          type="button"
          className="button"
          onClick={() => {
            setStore({ prompt: null });
            if (tab !== undefined) {
              void saveTab(tab, prompt.path, prompt.as, "overwrite");
            }
          }}
        >
          Overwrite
        </button>
        <button
          type="button"
          className="button"
          onClick={() => {
            activate(prompt.id);
            void reload(true);
          }}
        >
          Reload
        </button>
        <button type="button" className="button" onClick={cancel}>
          Cancel
        </button>
      </div>
    );
  }
  if (prompt.kind === "save-replace" || prompt.kind === "bytes-replace") {
    const target = prompt.kind === "save-replace" ? prompt.path : prompt.target;
    return (
      <div className="editor-prompt" role="alertdialog" aria-label="Replace">
        <span>“{nameOf(target)}” is there already. Replace it?</span>
        <button
          type="button"
          className="button"
          onClick={() => {
            setStore({ prompt: null });
            if (prompt.kind === "bytes-replace") {
              activeByteView()?.submitPrompt("bytes-save-range", target, true);
              return;
            }
            const tab = tabs.find((t) => t.id === prompt.id);
            if (tab !== undefined) {
              void saveTab(tab, prompt.path, prompt.as, "replace");
            }
          }}
        >
          Replace
        </button>
        <button type="button" className="button" onClick={cancel}>
          Cancel
        </button>
      </div>
    );
  }
  if (prompt.kind === "reload") {
    return (
      <div className="editor-prompt" role="alertdialog" aria-label="Reload">
        <span>Read the file again, losing the changes made here?</span>
        <button
          type="button"
          className="button"
          onClick={() => void reload(true)}
        >
          Reload
        </button>
        <button type="button" className="button" onClick={cancel}>
          Cancel
        </button>
      </div>
    );
  }
  if (prompt.kind === "close-window") {
    return (
      <div
        className="editor-prompt"
        role="alertdialog"
        aria-label="Close the editor"
      >
        <span>Some tabs have unsaved changes.</span>
        <button
          type="button"
          className="button"
          onClick={() => void closeWindow(true)}
        >
          Save all and close
        </button>
        <button
          type="button"
          className="button"
          onClick={() => void closeWindow(false)}
        >
          Close without saving
        </button>
        <button type="button" className="button" onClick={cancel}>
          Cancel
        </button>
      </div>
    );
  }
  const labels: Record<string, string> = {
    open: "Open a file",
    "open-folder": "Open a folder in the folder pane",
    "save-as": "Save as",
    "save-encoding":
      "Save with encoding (UTF-8, UTF-8 with BOM, UTF-16 LE, windows-1252…)",
    "reopen-encoding":
      "Reopen with encoding (UTF-8, UTF-16 LE, windows-1252, Shift_JIS…)",
    "go-to": "Go to a line, 50% or @byte",
    "bytes-save-range": "Save the selected bytes as",
    "bytes-compare": "Compare the bytes with",
    "indent-with": "Indent with (2, 4 spaces, or tabs)",
  };
  const label = labels[prompt.kind] ?? "";
  const actions: Record<string, string> = {
    "save-as": "Save",
    "save-encoding": "Save",
    "reopen-encoding": "Reopen",
    "bytes-save-range": "Save",
    "go-to": "Go",
    "bytes-compare": "Compare",
    "indent-with": "Indent",
  };
  return (
    <form
      className="editor-prompt"
      onSubmit={(e) => {
        e.preventDefault();
        const text = new FormData(e.currentTarget).get("text");
        submit(typeof text === "string" ? text : "");
      }}
    >
      <label className="editor-prompt-field">
        <span>{label}</span>
        <input
          // biome-ignore lint/a11y/noAutofocus: the bar opened by a key wants its box at once.
          autoFocus
          name="text"
          defaultValue={prompt.text}
          spellCheck={false}
          autoComplete="off"
          onKeyDown={(e) => {
            if (e.key === "Escape") {
              e.preventDefault();
              e.stopPropagation();
              cancel();
            }
          }}
        />
      </label>
      <button type="submit" className="button">
        {actions[prompt.kind] ?? "Open"}
      </button>
      <button type="button" className="button" onClick={cancel}>
        Cancel
      </button>
    </form>
  );
}

/** The window's session for next launch, written as editor-tabs.ts's keeper decides. */
const keeper = sessionKeeper((kept) => void commands.editorKeep(kept), {
  set: (run, ms) => window.setTimeout(run, ms),
  clear: (id) => window.clearTimeout(id),
});

/** The status line's two sides (Part II "Text editor"). */
function statusOf(
  tab: Tab,
  store: ReturnType<typeof getStore>,
): { left: string; right: string } {
  const { caret } = store;
  // The byte view has its own line (offset, length, mode); lines and indents aren't its.
  if (tab.bytesOn) {
    return { left: "Byte view", right: formatSize(tab.size, 1024) };
  }
  if (tab.isUnreachable === true)
    return { left: "Can't be reached now", right: "" };
  const config =
    store.config === null ? null : { ...store.config, ...store.vimOverrides };
  const eol = tab.eol === "CrLf" ? "CRLF" : tab.eol === "Lf" ? "LF" : "Mixed";
  return statusParts({
    cursorLine: tab.isText ? caret.line : tab.topLine + 1,
    lines: tab.isText ? caret.lines : tab.totalLines,
    sizeBytes: tab.size,
    encoding: tab.encoding,
    eol,
    indent: config === null ? "" : indentLabel(config, tab.indent),
    language: languageOf(tab.name),
    selectedLines: tab.isText ? caret.selectedLines : 0,
    column: tab.isText ? caret.column : undefined,
    // A JSONL text's records; a file too big to hold shows its lines only.
    records: tab.isText ? caret.records : undefined,
    cursorRecord: tab.isText ? caret.cursorRecord : undefined,
  });
}

/**
 * Files' text editor (DESIGN FR-14, Part II "Text editor window"): one window, many
 * files as tabs that reopen next launch, each saved in the encoding and line ends it
 * came with.
 */
export function EditorWindow() {
  const store = useEditorStore();
  const hostRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    const host = hostRef.current;
    if (host === null) return;
    return attachView(host);
  }, []);

  // The settings first (CodeMirror's extensions come from them), then the tabs kept last
  // time and the files waiting for the window.
  useEffect(() => {
    let isCurrent = true;
    const opened = events.editorOpenFiles.listen((e) => {
      const { paths, restores } = e.payload;
      void openPaths(paths).then(() => restoreTexts(restores));
    });
    void (async () => {
      const settings = await commands.settingsGet();
      if (!isCurrent || settings.status !== "ok") return;
      setStore({
        config: settings.data.config.editor,
        keys: settings.data.config.keys,
      });
      defineExCommands();
      await loadVimrc();
      // Rust holds the files opened meanwhile until the window asks for its session,
      // and sends later ones as events: the window listens before it asks.
      await opened;
      if (!isCurrent) return;
      const session = await commands.editorSession();
      if (!isCurrent) return;
      if (getStore().tabs.length === 0) {
        setStore({
          paneShown: session.saved.tree,
          paneWidth: session.saved.tree_width,
        });
        const cursors = new Map(
          session.saved.tab.map((t) => [t.path.toLowerCase(), t.cursor]),
        );
        await openPaths(
          session.saved.tab.map((t) => t.path),
          cursors,
        );
      }
      await openPaths(session.open);
      await restoreTexts(session.restores);
      if (!isCurrent) return;
      // Last time's tabs are open: the session may be written from now on.
      keeper.restored();
    })();
    const changed = events.settingsChanged.listen((e) => {
      setStore({
        config: e.payload.settings.config.editor,
        keys: e.payload.settings.config.keys,
      });
      // The vimrc may be another now (or vim off): read again, then every tab follows.
      void loadVimrc();
    });
    const asked = events.editorCloseAsked.listen(() => {
      // Heard: the person answers. Unheard (a crashed page), Rust keeps the unsaved
      // text and lets the window go after a wait (review W2).
      void commands.editorCloseHeard();
      setStore({ prompt: { kind: "close-window" } });
    });
    return () => {
      isCurrent = false;
      for (const stop of [opened, changed, asked]) void stop.then((f) => f());
    };
  }, []);

  useEffect(() => {
    setActiveEditor(controls);
    return () => setActiveEditor(null);
  }, []);

  // The window's keys: the editor's area, or the byte view's or JSON tree's. Built once
  // per change of `[keys]`, so a chord's first key (Ctrl+K) waits across renders.
  const keymap = useMemo(
    () => buildKeymap(listCommands(), store.keys),
    [store.keys],
  );
  useEffect(() => {
    const dispatcher = createDispatcher(keymap, runCommand);
    const onKeyDown = (e: KeyboardEvent) => {
      // A question over the window (Files quitting) has every key, Esc and Enter too.
      if (isInDialogKeepingKeys(e.target)) return;
      caseVimSearch(e);
      if (dispatcher.handle(e, areaOf(e.target), keepsKey(e))) {
        e.preventDefault();
        e.stopPropagation();
      }
    };
    // Capture: before CodeMirror (and vim) see the key.
    window.addEventListener("keydown", onKeyDown, true);
    return () => window.removeEventListener("keydown", onKeyDown, true);
  }, [keymap]);

  // Tabs, cursors and the folder pane are kept for next launch (sessionKeeper: not
  // while last time's tabs open, cursor moves after a rest).
  const kept = JSON.stringify({
    tree: store.paneShown,
    tree_width: store.paneWidth,
    tab: keptTabs(store.tabs),
  });
  useEffect(() => {
    keeper.change(JSON.parse(kept));
  }, [kept]);
  // What waits is written as the window goes or hides.
  useEffect(() => {
    const flush = () => keeper.flush();
    const onHidden = () => {
      if (document.visibilityState === "hidden") flush();
    };
    window.addEventListener("pagehide", flush);
    document.addEventListener("visibilitychange", onHidden);
    return () => {
      window.removeEventListener("pagehide", flush);
      document.removeEventListener("visibilitychange", onHidden);
    };
  }, []);

  // Rust holds the window open while a tab has unsaved changes.
  const isAnyChanged = store.tabs.some((t) => t.isChanged);
  useEffect(() => {
    void commands.editorMarkUnsaved({ unsaved: isAnyChanged });
  }, [isAnyChanged]);
  // Rust keeps the unsaved tabs' text for a Windows restart (DESIGN 10): again whenever
  // which tabs are unsaved changes, at once when none is any more.
  const unsavedIds = store.tabs
    .filter((t) => t.isChanged)
    .map((t) => t.id)
    .join(" ");
  useEffect(() => {
    keepUnsavedSoon(unsavedIds === "");
  }, [unsavedIds]);

  useEffect(() => {
    if (!store.isFollowing) return;
    const timer = window.setInterval(() => void followOnce(), 1000);
    void followOnce();
    return () => window.clearInterval(timer);
  }, [store.isFollowing]);

  // The folder pane's folder, from the first file shown when none was opened.
  const firstPath = store.tabs.find((t) => t.path !== null)?.path ?? null;
  useEffect(() => {
    if (getStore().paneRoot === null && firstPath !== null) {
      setStore({ paneRoot: folderOf(firstPath) });
    }
  }, [firstPath]);

  const tab = store.tabs.find((t) => t.id === store.activeId);
  const textSize = store.config?.text_size ?? 13;
  const status =
    tab === undefined ? { left: "", right: "" } : statusOf(tab, store);
  const language = tab === undefined ? "text" : languageOf(tab.name);
  const isPreviewing =
    store.preview !== null && tab?.isText === true && language === "markdown";
  const isBytes = tab?.bytesOn === true;
  const isTree =
    tab?.formatOn === true &&
    !tab.isBinary &&
    !isBytes &&
    (language === "json" || language === "jsonl");
  const applied =
    store.config === null ? null : { ...store.config, ...store.vimOverrides };
  const isFormatOn = tab?.formatOn ?? false;
  // The chips at the right of the tab row (Part II): the file kind's format mode, then
  // Wrap, Folder pane, Minimap, and Settings, which never glows.
  const chips: {
    id: string;
    label: string;
    title: string;
    lit: boolean | null;
  }[] = [
    ...(language === "json" || language === "jsonl"
      ? [
          {
            id: "editor.json-tree",
            label: "JSON tree",
            title: "JSON tree (Alt+T)",
            lit: isFormatOn,
          },
        ]
      : language === "markdown"
        ? [
            {
              id: "editor.json-tree",
              label: "Markdown",
              title: "Markdown (Alt+T)",
              lit: isFormatOn,
            },
          ]
        : []),
    {
      id: "editor.wrap",
      label: "Wrap",
      title: "Wrap lines (Alt+Z)",
      lit: applied !== null && wrapsFor(applied, language),
    },
    {
      id: "editor.folder-pane",
      label: "Folder pane",
      title: "Folder pane (Alt+E)",
      lit: store.paneShown,
    },
    {
      id: "editor.minimap",
      label: "Minimap",
      title: "Minimap (Alt+M)",
      lit: applied?.minimap ?? false,
    },
    {
      id: "editor.settings",
      label: "Settings",
      title: "Editor settings (Ctrl+,)",
      lit: null,
    },
  ];
  return (
    <div className="editor">
      <Titlebar
        title={editorTitle(tab?.path ?? null, tab?.isChanged ?? false)}
        showsMenu={false}
      />
      <div className="editor-tabrow">
        <div className="editor-tabs" role="tablist" aria-label="Files">
          {store.tabs.map((t) => (
            <div
              key={t.id}
              className="editor-tab"
              data-active={t.id === store.activeId}
            >
              <button
                type="button"
                role="tab"
                aria-selected={t.id === store.activeId}
                aria-label={t.isChanged ? `${t.name}, unsaved` : t.name}
                className="editor-tab-name"
                title={t.path ?? t.name}
                onClick={() => activate(t.id)}
              >
                {t.isChanged && (
                  <span className="editor-tab-dot" aria-hidden="true">
                    ●
                  </span>
                )}
                {t.name}
              </button>
              {/* The pointer twin of Ctrl+W, hidden from assistive tech, which uses
                  that: a button here would put a non-tab inside the tab list (as the
                  pane tabs do; the fix pass's axe scan of the editor window). */}
              <span
                className="editor-tab-close"
                aria-hidden="true"
                title="Close (Ctrl+W)"
                onClick={() => {
                  activate(t.id);
                  close("this");
                }}
              >
                ×
              </span>
            </div>
          ))}
        </div>
        <div
          className="editor-chips"
          role="toolbar"
          aria-label="Editor toggles"
        >
          {chips.map((chip) => (
            <button
              key={chip.id}
              type="button"
              className="editor-chip"
              aria-pressed={chip.lit === null ? undefined : chip.lit}
              title={chip.title}
              onClick={() => runCommand(chip.id)}
            >
              {chip.label}
            </button>
          ))}
        </div>
      </div>
      {store.prompt !== null && (
        <PromptBar prompt={store.prompt} tabs={store.tabs} />
      )}
      {store.problem !== null && (
        <p className="editor-problem" role="alert">
          <span>{store.problem}</span>
          <button
            type="button"
            className="button"
            onClick={() => setStore({ problem: null })}
          >
            Dismiss
          </button>
        </p>
      )}
      {store.vimProblems.length > 0 && (
        <div className="editor-problem" role="alert">
          <span>
            Your vimrc has lines Files can't do (nothing of them applies):{" "}
            {store.vimProblems
              .slice(0, 5)
              .map((p) =>
                p.line === undefined ? p.text : `line ${p.line}: ${p.text}`,
              )
              .join("; ")}
            {store.vimProblems.length > 5 &&
              `; and ${store.vimProblems.length - 5} more`}
          </span>
          <button
            type="button"
            className="button"
            onClick={() => setStore({ vimProblems: [] })}
          >
            Dismiss
          </button>
        </div>
      )}
      {/* The read-only notes are the text's; the byte view edits such files. */}
      {tab !== undefined && tab.note !== null && !tab.bytesOn && (
        <p className="editor-note">{tab.note}</p>
      )}
      <div className="editor-body">
        {store.paneShown && store.paneRoot !== null && (
          <>
            {store.searchOpen ? (
              <div className="editor-side" style={{ width: store.paneWidth }}>
                <FolderSearch
                  root={store.paneRoot}
                  hidden={store.paneHidden}
                  onOpenAt={(path, line, column) =>
                    void openAt(path, line, column)
                  }
                  onClose={() => {
                    setStore({ searchOpen: false });
                    focusText();
                  }}
                />
              </div>
            ) : (
              <FolderPane
                root={store.paneRoot}
                hidden={store.paneHidden}
                width={store.paneWidth}
                current={tab?.path ?? null}
                onOpen={openFromPane}
                onFind={() => setStore({ finderOpen: true })}
                onClose={() => {
                  setStore({ paneShown: false });
                  focusText();
                }}
                onProblem={showProblem}
              />
            )}
            <PaneResizer width={store.paneWidth} />
          </>
        )}
        <div
          ref={hostRef}
          className="editor-host"
          hidden={
            tab === undefined ||
            !tab.isText ||
            isTree ||
            isBytes ||
            (isPreviewing && store.preview?.toSide === false)
          }
        />
        {isBytes && tab?.path != null && applied !== null && (
          <ByteView
            key={tab.path}
            path={tab.path}
            config={applied}
            onChanged={markBytesChanged}
          />
        )}
        {isTree && tab !== undefined && (
          <JsonTree
            text={tab.isText ? store.previewText : null}
            path={tab.path}
            isLines={language === "jsonl"}
            showsPictures={applied?.pictures ?? true}
          />
        )}
        {isPreviewing && tab !== undefined && (
          <MarkdownPreview
            text={store.previewText}
            baseDir={tab.path === null ? "" : folderOf(tab.path)}
          />
        )}
        {tab !== undefined &&
          !tab.isText &&
          !tab.isBinary &&
          tab.isUnreachable !== true &&
          !isTree &&
          !isBytes &&
          tab.path !== null && (
            <BigFileView
              path={tab.path}
              total={tab.totalLines}
              jump={store.jump}
              textSize={textSize}
              onTopLine={(line) => {
                if (
                  getStore().tabs.find((t) => t.id === tab.id)?.topLine !== line
                ) {
                  updateTab(tab.id, { topLine: line });
                }
              }}
            />
          )}
        {tab === undefined && (
          <p className="editor-empty">
            Open a file with Ctrl+O, or press Alt+N for a new text.
          </p>
        )}
        {store.inspectorShown && tab !== undefined && (
          <Inspector
            path={tab.path}
            savedAt={tab.stamp}
            hasDescriptors={(applied?.protobuf_descriptors ?? "").trim() !== ""}
            onClose={() => {
              setStore({ inspectorShown: false });
              focusText();
            }}
          />
        )}
      </div>
      <p className="editor-status" role="status">
        {tab !== undefined && <span>{status.left}</span>}
        {store.isFollowing && <span>Following the end</span>}
        {tab !== undefined && (
          <span className="editor-status-right">{status.right}</span>
        )}
      </p>
      {store.finderOpen && store.paneRoot !== null && (
        <FileFinder
          root={store.paneRoot}
          hidden={store.paneHidden}
          onOpen={openFromPane}
          onClose={() => {
            setStore({ finderOpen: false });
            focusText();
          }}
        />
      )}
      {store.paletteArea !== null && (
        <Palette
          items={paletteItems(
            listCommands(),
            (id) => keymap.keysFor(id),
            store.paletteArea,
          )}
          recent={store.paletteRecent}
          onRun={(id) => {
            setStore({
              paletteArea: null,
              paletteRecent: [
                id,
                ...getStore().paletteRecent.filter((x) => x !== id),
              ].slice(0, 20),
            });
            runCommand(id);
          }}
          onGo={(place) => {
            setStore({ paletteArea: null });
            void openPaths([place]);
          }}
          onClose={() => setStore({ paletteArea: null })}
        />
      )}
      {store.settingsOpen && store.config !== null && (
        <EditorSettings
          config={store.config}
          fileActions={
            tab?.isText === true && (
              <fieldset className="editor-setting editor-file-actions">
                <legend>This file</legend>
                <div className="editor-setting-actions">
                  {[
                    ["editor.indent-to-spaces", "Convert to spaces"],
                    ["editor.indent-to-tabs", "Convert to tabs"],
                    ["editor.indent-with", "Indent with…"],
                  ].map(([id = "", label]) => (
                    <button
                      key={id}
                      type="button"
                      className="button"
                      onClick={() => {
                        setStore({ settingsOpen: false });
                        focusText();
                        runCommand(id);
                      }}
                    >
                      {label}
                    </button>
                  ))}
                </div>
              </fieldset>
            )
          }
          onClose={() => {
            setStore({ settingsOpen: false });
            focusText();
          }}
        />
      )}
    </div>
  );
}
