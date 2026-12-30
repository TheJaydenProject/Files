import { useEffect, useMemo, useRef } from "react";
import { commands, events } from "../../bindings";
import { createDispatcher, fieldKeepsKey } from "../../commands/dispatcher";
import { buildKeymap } from "../../commands/keymap";
import { type Area, getCommand, listCommands } from "../../commands/registry";
import { Titlebar } from "../frame/titlebar";
import { type EditorWindowControls, setActiveEditor } from "./active-editor";
import { BigFileView } from "./big-file-view";
import {
  activate,
  attachView,
  changeTextSize,
  close,
  find,
  focusText,
  followOnce,
  goTo,
  insertTime,
  isWrapped,
  newText,
  openPaths,
  reload,
  save,
  saveTab,
  stepTabBy,
  toggleMinimap,
  toggleWrap,
} from "./editor-actions";
import { editorKeepsKey, editorTitle } from "./editor-model";
import { EditorSettings } from "./editor-settings";
import {
  activeTab,
  getStore,
  type Prompt,
  setStore,
  type Tab,
  updateTab,
  useEditorStore,
} from "./editor-store";
import { keptTabs } from "./editor-tabs";
import { indentLabel } from "./setup";
import { languageOf, statusParts } from "./status";
import { defineExCommands, loadVimrc } from "./vim-mode";
import "./editor.css";

const CTX = { area: "editor" as const };

function runCommand(id: string): void {
  const command = getCommand(id);
  if (command === undefined) return;
  (async () => command.run(CTX))().catch((e: unknown) => {
    console.error(`Command ${id} failed:`, e);
  });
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
};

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
    } else if (prompt.kind === "go-to") {
      void goTo(text);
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
  const label =
    prompt.kind === "open"
      ? "Open a file"
      : prompt.kind === "save-as"
        ? "Save as"
        : "Go to a line, 50% or @byte";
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
        {prompt.kind === "save-as"
          ? "Save"
          : prompt.kind === "open"
            ? "Open"
            : "Go"}
      </button>
      <button type="button" className="button" onClick={cancel}>
        Cancel
      </button>
    </form>
  );
}

/** The status line's two sides (Part II "Text editor"). */
function statusOf(
  tab: Tab,
  store: ReturnType<typeof getStore>,
): { left: string; right: string } {
  const { caret } = store;
  const config =
    store.config === null ? null : { ...store.config, ...store.vimOverrides };
  const eol = tab.eol === "CrLf" ? "CRLF" : tab.eol === "Lf" ? "LF" : "Mixed";
  return statusParts({
    cursorLine: tab.isText ? caret.line : tab.topLine + 1,
    lines: tab.isText ? caret.lines : tab.totalLines,
    sizeBytes: tab.size,
    encoding: tab.encoding,
    eol,
    indent: config === null ? "" : indentLabel(config, null),
    language: languageOf(tab.name),
    selectedLines: tab.isText ? caret.selectedLines : 0,
    column: tab.isText ? caret.column : undefined,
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
    void (async () => {
      const settings = await commands.settingsGet();
      if (!isCurrent || settings.status !== "ok") return;
      setStore({
        config: settings.data.config.editor,
        keys: settings.data.config.keys,
      });
      defineExCommands();
      await loadVimrc();
      if (!isCurrent || getStore().tabs.length > 0) return;
      const session = await commands.editorSession();
      if (!isCurrent) return;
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
      await openPaths(session.open);
    })();
    const opened = events.editorOpenFiles.listen((e) => {
      void openPaths(e.payload.paths);
    });
    const changed = events.settingsChanged.listen((e) => {
      setStore({
        config: e.payload.settings.config.editor,
        keys: e.payload.settings.config.keys,
      });
      // The vimrc may be another now (or vim off): read again, then every tab follows.
      void loadVimrc();
    });
    const asked = events.editorCloseAsked.listen(() => {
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
      if (dispatcher.handle(e, areaOf(e.target), keepsKey(e))) {
        e.preventDefault();
        e.stopPropagation();
      }
    };
    // Capture: before CodeMirror (and vim) see the key.
    window.addEventListener("keydown", onKeyDown, true);
    return () => window.removeEventListener("keydown", onKeyDown, true);
  }, [keymap]);

  // Tabs, cursors and the folder pane are kept for next launch, a moment after a change.
  const kept = JSON.stringify({
    tree: store.paneShown,
    tree_width: store.paneWidth,
    tab: keptTabs(store.tabs),
  });
  const isLoaded = store.config !== null;
  useEffect(() => {
    if (!isLoaded) return;
    const timer = window.setTimeout(() => {
      void commands.editorKeep(JSON.parse(kept));
    }, 800);
    return () => window.clearTimeout(timer);
  }, [kept, isLoaded]);

  // Rust holds the window open while a tab has unsaved changes.
  const isAnyChanged = store.tabs.some((t) => t.isChanged);
  useEffect(() => {
    void commands.editorMarkUnsaved({ unsaved: isAnyChanged });
  }, [isAnyChanged]);

  useEffect(() => {
    if (!store.isFollowing) return;
    const timer = window.setInterval(() => void followOnce(), 1000);
    void followOnce();
    return () => window.clearInterval(timer);
  }, [store.isFollowing]);

  const tab = store.tabs.find((t) => t.id === store.activeId);
  const textSize = store.config?.text_size ?? 13;
  const status =
    tab === undefined ? { left: "", right: "" } : statusOf(tab, store);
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
              <button
                type="button"
                className="editor-tab-close"
                aria-label={`Close ${t.name}`}
                title="Close (Ctrl+W)"
                onClick={() => {
                  activate(t.id);
                  close("this");
                }}
              >
                ×
              </button>
            </div>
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
      {tab !== undefined && tab.note !== null && (
        <p className="editor-note">{tab.note}</p>
      )}
      <div className="editor-body">
        <div
          ref={hostRef}
          className="editor-host"
          hidden={tab === undefined || !tab.isText}
        />
        {tab !== undefined &&
          !tab.isText &&
          !tab.isBinary &&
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
      </div>
      <p className="editor-status" role="status">
        {tab !== undefined && <span>{status.left}</span>}
        {store.isFollowing && <span>Following the end</span>}
        {tab !== undefined && (
          <span className="editor-status-right">{status.right}</span>
        )}
      </p>
      {store.settingsOpen && store.config !== null && (
        <EditorSettings
          config={store.config}
          fileActions={null}
          onClose={() => {
            setStore({ settingsOpen: false });
            focusText();
          }}
        />
      )}
    </div>
  );
}
