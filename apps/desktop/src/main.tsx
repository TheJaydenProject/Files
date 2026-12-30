import { getCurrentWindow } from "@tauri-apps/api/window";
import { lazy, StrictMode, Suspense } from "react";
import { createRoot } from "react-dom/client";
import { App } from "./app";
import { commands } from "./bindings";
import { registerAllCommands } from "./commands/register-all";
import { archiveControls } from "./features/archive/archive-actions";
import { binControls } from "./features/bin/bin-actions";
import { compareControls } from "./features/compare/compare-actions";
import { byteControls } from "./features/editor/active-byte-view";
import { EDITOR_LABEL, editorControls } from "./features/editor/active-editor";
import { jsonTreeControls } from "./features/editor/active-json-tree";
import { frameControls } from "./features/frame/active-frame";
import { windowTabControls } from "./features/frame/active-window-tabs";
import { openNewWindow } from "./features/frame/new-window";
import { checksumControls } from "./features/index/checksum-actions";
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
import { placesControls } from "./features/places/favourites";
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
  editor: editorControls,
  jsonTree: jsonTreeControls,
  bytes: byteControls,
  terminal: terminalControls,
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

// A viewer window loads the same page and shows the picture instead of panes; the
// editor window shows its tabs of text.
const label = getCurrentWindow().label;
const page = label.startsWith("viewer-") ? (
  <ViewerWindow />
) : label === EDITOR_LABEL ? (
  <Suspense fallback={null}>
    <EditorWindow />
  </Suspense>
) : (
  <App />
);
createRoot(root).render(<StrictMode>{page}</StrictMode>);
