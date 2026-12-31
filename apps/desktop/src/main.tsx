import { getCurrentWindow } from "@tauri-apps/api/window";
import { lazy, StrictMode, Suspense } from "react";
import { createRoot } from "react-dom/client";
import { App } from "./app";
import { commands } from "./bindings";
import { registerAllCommands } from "./commands/register-all";
import { CrashBoundary } from "./components/crash-boundary";
import { archiveControls } from "./features/archive/archive-actions";
import { binControls } from "./features/bin/bin-actions";
import { bookControls } from "./features/books/active-book";
import { booksControls } from "./features/books/books-actions";
import { captureControls } from "./features/capture/capture-actions";
import { compareControls } from "./features/compare/compare-actions";
import { byteControls } from "./features/editor/active-byte-view";
import {
  editorControls,
  markUnsavedAgain,
} from "./features/editor/active-editor";
import { jsonTreeControls } from "./features/editor/active-json-tree";
import { frameControls } from "./features/frame/active-frame";
import { windowTabControls } from "./features/frame/active-window-tabs";
import { openNewWindow } from "./features/frame/new-window";
import { workspaceControls } from "./features/frame/workspace-actions";
import { checksumControls } from "./features/index/checksum-actions";
import { linkActions, linkControls } from "./features/link/active-link";
import { notesControls, notify } from "./features/notifications/notes";
import {
  ExitQuestions,
  onExitQuestionStay,
} from "./features/ops/exit-questions";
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
import { cloudControls } from "./features/panes/cloud-actions";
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
import { asksWithExitQuestions, windowKind } from "./window-kind";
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
  workspaces: workspaceControls,
  cloud: cloudControls,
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
  switch (windowKind(label)) {
    case "viewer":
      return <ViewerWindow />;
    case "editor":
      return (
        <Suspense fallback={null}>
          <EditorWindow />
        </Suspense>
      );
    case "pdf":
      return (
        <Suspense fallback={null}>
          <PdfWindow />
        </Suspense>
      );
    case "book":
      return (
        <Suspense fallback={null}>
          <BookWindow />
        </Suspense>
      );
    case "link":
      return (
        <Suspense fallback={null}>
          <LinkWindow />
        </Suspense>
      );
    case "panes":
      // Remote edits' saves go back in the background; their questions and words show
      // in a window of panes, never in the viewer, a reader or the editor.
      listenToQuestions();
      listenToEditWatch();
      return <App />;
  }
}

const label = getCurrentWindow().label;
if (windowKind(label) === "editor") onExitQuestionStay(markUnsavedAgain);
const asksExitQuestions = asksWithExitQuestions(label);
createRoot(root).render(
  <StrictMode>
    {/* A crash leaves the window closable: a pane window's page asked the exit
        questions itself, so its fallback asks them instead (review B-15). */}
    <CrashBoundary
      fallback={asksExitQuestions ? null : <ExitQuestions />}
      // The editor's close keeps what its crashed page can't save (review W2).
      note={
        windowKind(label) === "editor"
          ? "Closing it keeps a copy of its unsaved text, which Files offers the next time it starts."
          : undefined
      }
    >
      {windowFor(label)}
    </CrashBoundary>
    {/* Left as the last window, or in front as Files exits, it asks Rust's questions. */}
    {asksExitQuestions && <ExitQuestions />}
  </StrictMode>,
);
