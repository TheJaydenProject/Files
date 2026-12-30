import { getCurrentWindow } from "@tauri-apps/api/window";
import { lazy, StrictMode, Suspense } from "react";
import { createRoot } from "react-dom/client";
import { App } from "./app";
import { commands } from "./bindings";
import { registerAllCommands } from "./commands/register-all";
import { archiveControls } from "./features/archive/archive-actions";
import { binControls } from "./features/bin/bin-actions";
import { bookControls } from "./features/books/active-book";
import { booksControls } from "./features/books/books-actions";
import { captureControls } from "./features/capture/capture-actions";
import { compareControls } from "./features/compare/compare-actions";
import { byteControls } from "./features/editor/active-byte-view";
import { EDITOR_LABEL, editorControls } from "./features/editor/active-editor";
import { jsonTreeControls } from "./features/editor/active-json-tree";
import { frameControls } from "./features/frame/active-frame";
import { windowTabControls } from "./features/frame/active-window-tabs";
import { openNewWindow } from "./features/frame/new-window";
import { checksumControls } from "./features/index/checksum-actions";
import { linkActions, linkControls } from "./features/link/active-link";
import { notesControls, notify } from "./features/notifications/notes";
import { isLocalFolder, opsControls } from "./features/ops/ops-actions";
import {
  activePane,
  columnsControls,
  groupControls,
  paneControls,
  paneViewControls,
  previewControls,
  selectControls,
  viewPaneControls,
} from "./features/panes/active-pane";
import { gitControls } from "./features/panes/git-state";
import { scaleStep } from "./features/panes/zoom";
import { pdfControls } from "./features/pdf/active-pdf";
import { placesControls } from "./features/places/favourites";
import { listenToEditWatch } from "./features/remote/edit-actions";
import { remoteControls } from "./features/remote/net-actions";
import { listenToQuestions } from "./features/remote/net-questions";
import { renameControls } from "./features/rename/rename-actions";
import { searchControls } from "./features/search/search-actions";
import { terminalControls } from "./features/terminal/terminal-store";
import { sizesControls } from "./features/usage/sizes-actions";
import { viewerControls } from "./features/viewer/active-viewer";
import { ViewerWindow } from "./features/viewer/viewer-window";
import { windowScale } from "./look";
import { setOverlay } from "./overlay";
import "./styles/tokens.css";
import "./app.css";

registerAllCommands({
  app: {
    palette: () => setOverlay("palette"),
    newWindow: () => void openNewWindow(),
    settings: () => setOverlay("settings"),
    shortcuts: () => setOverlay("shortcuts"),
    settingsFolder: () =>
      void commands.settingsGet().then((result) => {
        if (result.status === "error") {
          console.error(
            `The settings folder didn't open: ${result.error.message}`,
          );
          return;
        }
        setOverlay(null);
        const pane = activePane();
        pane?.openPlace(result.data.folder);
        pane?.focusList();
      }),
    diagnostics: () => setOverlay("diagnostics"),
    logFolder: () =>
      void commands.diagnosticsInfo().then((info) => {
        setOverlay(null);
        const pane = activePane();
        pane?.openPlace(info.logs);
        pane?.focusList();
      }),
    keySheet: () => setOverlay("keys"),
    keysBack: () => {
      setOverlay(null);
      // The dialog hands focus back to whatever had it; Esc promises the list.
      requestAnimationFrame(() => activePane()?.focusList());
    },
  },
  pane: paneControls,
  select: selectControls,
  frame: frameControls,
  paneView: paneViewControls,
  viewPane: viewPaneControls,
  columns: columnsControls,
  group: groupControls,
  // Rust saves both [folders] keys and tells every window, as after an edit on disk.
  view: {
    toggleHidden: () =>
      void commands.foldersToggleHidden().then((result) => {
        if (result.status === "error") {
          notify(`Hidden files didn't toggle: ${result.error.message}`);
        }
      }),
    // Rust saves look.scale, zooms every window and tells them all.
    zoomWindow: (by) =>
      void commands
        .settingsSet({
          key: "look.scale",
          value: { kind: "float", value: scaleStep(windowScale(), by) },
        })
        .then((result) => {
          if (result.status === "error") {
            notify(`The window didn't zoom: ${result.error.message}`);
          }
        }),
  },
  places: placesControls,
  windowTabs: windowTabControls,
  ops: opsControls,
  notes: notesControls,
  checksums: checksumControls,
  preview: previewControls,
  viewer: viewerControls,
  pdf: pdfControls,
  book: bookControls,
  books: booksControls,
  marks: {
    showsLocalFolder: () => isLocalFolder(activePane()?.address() ?? ""),
    selectMarked: () => {
      const pane = activePane();
      if (pane === null) return;
      void commands
        .marksList({ folder: pane.address() })
        .then((names) => pane.selectNames(names));
    },
  },
  sizes: sizesControls,
  git: gitControls,
  search: searchControls,
  archive: archiveControls,
  rename: renameControls,
  bin: binControls,
  compare: compareControls,
  capture: captureControls,
  remote: remoteControls,
  editor: editorControls,
  jsonTree: jsonTreeControls,
  bytes: byteControls,
  terminal: terminalControls,
  link: linkControls,
  linkActions,
});

// Vite replaces the flag at build time, so normal builds drop this branch and the file.
if (import.meta.env.VITE_E2E === "1") {
  void import("./test-hooks").then((hooks) => hooks.installTestHooks());
}

const root = document.getElementById("root");
if (!root) throw new Error("index.html has no #root element");

// The editor and its CodeMirror load only in the editor window.
const EditorWindow = lazy(() =>
  import("./features/editor/editor-window").then((m) => ({
    default: m.EditorWindow,
  })),
);
// The readers bring pdf.js and foliate-js, which the other windows don't load.
const PdfWindow = lazy(() =>
  import("./features/pdf/pdf-window").then((m) => ({ default: m.PdfWindow })),
);
const BookWindow = lazy(() =>
  import("./features/books/book-window").then((m) => ({
    default: m.BookWindow,
  })),
);
// Link's window: another PC's screen, decoded as it comes.
const LinkWindow = lazy(() =>
  import("./features/link/link-window").then((m) => ({
    default: m.LinkWindow,
  })),
);

/** What a window shows: the viewer, a reader or the editor's tabs of text, else panes. */
function windowFor(label: string) {
  if (label.startsWith("viewer-")) return <ViewerWindow />;
  if (label === EDITOR_LABEL) {
    return (
      <Suspense fallback={null}>
        <EditorWindow />
      </Suspense>
    );
  }
  if (label.startsWith("pdf-")) {
    return (
      <Suspense fallback={null}>
        <PdfWindow />
      </Suspense>
    );
  }
  if (label.startsWith("book-")) {
    return (
      <Suspense fallback={null}>
        <BookWindow />
      </Suspense>
    );
  }
  if (label.startsWith("link-")) {
    return (
      <Suspense fallback={null}>
        <LinkWindow />
      </Suspense>
    );
  }
  // Remote edits' saves go back in the background; their questions and words show in
  // a window of panes, never in the viewer, a reader or the editor.
  listenToQuestions();
  listenToEditWatch();
  return <App />;
}

createRoot(root).render(
  <StrictMode>{windowFor(getCurrentWindow().label)}</StrictMode>,
);
