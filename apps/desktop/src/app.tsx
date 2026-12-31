import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";
import {
  lazy,
  Suspense,
  useEffect,
  useState,
  useSyncExternalStore,
} from "react";
import {
  commands,
  events,
  type Favourite,
  type LeftPartial,
  type PinnedEntry,
  type SettingsDto_Serialize,
  type Theme,
} from "./bindings";
import { createDispatcher, fieldKeepsKey } from "./commands/dispatcher";
import { buildKeymap } from "./commands/keymap";
import { menuEntries } from "./commands/menus";
import { registerPinnedCommands } from "./commands/ops-commands";
import {
  type Area,
  type Ctx,
  getCommand,
  listCommands,
  type MenuArea,
  titleOf,
} from "./commands/registry";
import { ContextMenu } from "./components/context-menu";
import {
  compressAskNow,
  extractToAskNow,
} from "./features/archive/archive-actions";
import { CompressDialog } from "./features/archive/compress-dialog";
import { ExtractToDialog } from "./features/archive/extract-to-dialog";
import { PasswordDialog } from "./features/archive/password-dialog";
import { booksFolderOfferNow } from "./features/books/books-actions";
import { BooksFolderDialog } from "./features/books/books-folder-dialog";
import {
  fileAwayAskNow,
  folderAskNow,
  gifAskNow,
  rememberCapture,
  saveCapturesFolder,
  trimAskNow,
} from "./features/capture/capture-actions";
import { CapturesFolderDialog } from "./features/capture/captures-folder-dialog";
import { ExitAskDialog } from "./features/capture/exit-ask-dialog";
import { FileAwayDialog } from "./features/capture/file-away-dialog";
import { GifDialog } from "./features/capture/gif-dialog";
import { TrimDialog } from "./features/capture/trim-dialog";
import { CompareOverlay } from "./features/compare/compare-view";
import { DiagnosticsPage } from "./features/diagnostics/diagnostics-page";
import { recoveryQuestion } from "./features/editor/recovery";
import { Frame } from "./features/frame/frame";
import { openTabAt, takeLinkAnswer } from "./features/frame/link-answer";
import { tabTitle } from "./features/frame/tabs-model";
import { Titlebar } from "./features/frame/titlebar";
import { Toolbar } from "./features/frame/toolbar";
import { useWindowTabs } from "./features/frame/use-window-tabs";
import { WindowTabsBar } from "./features/frame/window-tab-strip";
import { changeLayout } from "./features/frame/window-tabs-model";
import {
  filesWorkspaceDeps,
  workspaceAskNow,
} from "./features/frame/workspace-actions";
import { WorkspaceDialog } from "./features/frame/workspace-dialog";
import { duplicatesFolderNow } from "./features/index/checksum-actions";
import { DuplicatesDialog } from "./features/index/duplicates-dialog";
import { ConsentDialog } from "./features/link/consent-dialog";
import { notify, setNoticeSeconds } from "./features/notifications/notes";
import { NotesList, PoppedNote } from "./features/notifications/notes-view";
import { JobQuestion } from "./features/ops/clash-dialog";
import { askInTurn, askToConfirm } from "./features/ops/confirm";
import { ConfirmDialog } from "./features/ops/confirm-dialog";
import { FinishedJobsDialog } from "./features/ops/finished-jobs";
import { HeldDialog } from "./features/ops/held-dialog";
import { JobCards } from "./features/ops/job-cards";
import { NewFileDialog } from "./features/ops/new-file-dialog";
import {
  opsControls,
  refreshClipboard,
  setConfirmsDeletes,
  targetModeNow,
} from "./features/ops/ops-actions";
import {
  answerStaleCopy,
  closeWindowQuestion,
  quitQuestion,
} from "./features/ops/ops-model";
import { PartialsDialog } from "./features/ops/partials-dialog";
import { PropertiesDialog } from "./features/ops/properties-dialog";
import { TargetDialog } from "./features/ops/target-dialog";
import { Palette } from "./features/palette/palette";
import {
  type PaletteItem,
  paletteItems,
} from "./features/palette/palette-model";
import { activePane } from "./features/panes/active-pane";
import { BOOKS_ADDRESS } from "./features/panes/crumbs";
import { listenForDrags } from "./features/panes/drag";
import { setGitConfig } from "./features/panes/git-state";
import { setFavourites } from "./features/places/favourites";
import { FavouritesBar } from "./features/places/favourites-bar";
import { GoToDialog } from "./features/places/goto-dialog";
import { RecentDialog } from "./features/places/recent-dialog";
import { CacheDialog } from "./features/remote/cache-dialog";
import { ConnectDialog } from "./features/remote/connect-dialog";
import { ConnectionsView } from "./features/remote/connections-view";
import {
  KeyChangedDialog,
  keyChangeNow,
} from "./features/remote/key-changed-dialog";
import { connectStartNow, openConnectAt } from "./features/remote/net-actions";
import { QuestionDialog } from "./features/remote/question-dialog";
import { smbAskNow } from "./features/remote/smb-actions";
import { SmbDialog } from "./features/remote/smb-dialogs";
import { renameSourcesNow, runRenames } from "./features/rename/rename-actions";
import { RenameDialog } from "./features/rename/rename-dialog";
import {
  runSearch,
  searchStartNow,
  setSearchConfig,
} from "./features/search/search-actions";
import { SearchDialog } from "./features/search/search-dialog";
import { KeySheet } from "./features/settings/key-sheet";
import {
  describeConflict,
  describeProblem,
} from "./features/settings/problems";
import { SettingsWindow } from "./features/settings/settings-window";
import { keySheetRows } from "./features/settings/shortcuts-model";
import { useTerminal } from "./features/terminal/terminal-store";
import { setSizesConfig } from "./features/usage/sizes-actions";
import { setWindowScale } from "./look";
import { closeMenu, getMenu, openMenu, subscribeMenu } from "./menu";
import {
  closeOverlay,
  getOverlay,
  isSettingsOverlay,
  setOverlay,
  subscribeOverlay,
} from "./overlay";

// xterm.js loads with the first terminal, not with the window.
const TerminalPanel = lazy(() => import("./features/terminal/terminal-panel"));

const darkQuery = window.matchMedia("(prefers-color-scheme: dark)");
const NO_FAVOURITES: readonly Favourite[] = [];
const NO_PINNED: readonly PinnedEntry[] = [];
const NO_ITEMS: readonly PaletteItem[] = [];
const CTX: Ctx = { area: "main" };
/** The palette's last commands kept, as state.toml's `[palette] commands` keeps them. */
const RECENT_LIMIT = 50;
/** Input types where a key press is typing, not a command. */
const TEXT_INPUTS = new Set([
  "text",
  "search",
  "url",
  "email",
  "password",
  "number",
  "tel",
]);

function applyTheme(theme: Theme): void {
  const isDark = theme === "system" ? darkQuery.matches : theme === "dark";
  document.documentElement.dataset.theme = isDark ? "dark" : "light";
}

/** What kind of field has the keys, for `fieldKeepsKey`. */
function fieldOf(target: EventTarget | null): "text" | "slider" | null {
  if (!(target instanceof HTMLElement)) return null;
  if (target.isContentEditable || target instanceof HTMLTextAreaElement)
    return "text";
  if (!(target instanceof HTMLInputElement)) return null;
  if (target.type === "range") return "slider";
  return TEXT_INPUTS.has(target.type) ? "text" : null;
}

/** Opens `place` in the source pane, from a dialog or the palette, and puts the keys there. */
function goToPlace(place: string): void {
  setOverlay(null);
  const pane = activePane();
  pane?.openPlace(place);
  pane?.focusList();
}

/** A file's folder and name; a drive's root keeps its backslash: "D:\". */
function splitPath(path: string): { folder: string; name: string } {
  const cut = path.lastIndexOf("\\");
  const folder = path.slice(0, cut);
  return {
    folder: folder.endsWith(":") ? `${folder}\\` : folder,
    name: path.slice(cut + 1),
  };
}

/** Opens the folder of the file at `path` in the source pane, with the cursor on it. */
function goToFile(path: string): void {
  setOverlay(null);
  const { folder, name } = splitPath(path);
  const pane = activePane();
  pane?.showFile(folder, name);
  pane?.focusList();
}

function commandTitle(id: string): string {
  const command = getCommand(id);
  return command === undefined ? id : titleOf(command, CTX);
}

/** What a screen reader hears when a menu opens. */
const MENU_LABELS: Partial<Record<MenuArea, string>> = {
  main: "Main menu",
  tab: "Tab menu",
  windowTab: "Window tab menu",
  crumb: "Breadcrumb menu",
  tree: "Folder tree menu",
  pane: "Pane menu",
  view: "View menu",
  sort: "Sort menu",
  group: "Group menu",
  header: "Column menu",
  columns: "Columns menu",
};

/** `args` come from a menu, such as the tab it was opened on. */
function runCommand(id: string, args?: unknown): void {
  const command = getCommand(id);
  if (command === undefined) return;
  (async () => command.run(CTX, args))().catch((e: unknown) => {
    console.error(`Command ${id} failed:`, e);
  });
}

export function App() {
  const [settings, setSettings] = useState<SettingsDto_Serialize | null>(null);
  const [recent, setRecent] = useState<string[]>([]);
  const [home, setHome] = useState<string | null>(null);
  const { windowTabs, update: updateWindowTabs } = useWindowTabs(home);
  const overlay = useSyncExternalStore(subscribeOverlay, getOverlay);
  const menu = useSyncExternalStore(subscribeMenu, getMenu);
  // What Extract to… and Compress to zip or 7z… ask about, kept when they opened.
  const extractToAsk = overlay === "extractTo" ? extractToAskNow() : null;
  const compressAsk = overlay === "compress" ? compressAskNow() : null;
  // The recording the trim or GIF dialog is about, kept when it opened.
  const trimAsk = overlay === "captureTrim" ? trimAskNow() : null;
  const gifAsk = overlay === "captureGif" ? gifAskNow() : null;
  const fileAwayAsk = overlay === "captureFileAway" ? fileAwayAskNow() : null;
  const folderAsk = overlay === "captureFolder" ? folderAskNow() : null;
  const workspaceAsk = overlay === "workspace" ? workspaceAskNow() : null;
  const smbAsk = overlay === "smb" ? smbAskNow() : null;
  const keyChange = overlay === "keyChanged" ? keyChangeNow() : null;
  const connectStart = overlay === "connect" ? connectStartNow() : null;
  // The folder Books folder... offers, worked out as it opened (the shelf fills the pane).
  const booksFolderShown =
    overlay === "booksFolder" ? booksFolderOfferNow() : "";

  // The palette's last commands, from state.toml.
  useEffect(() => {
    void commands.paletteCommandsGet().then((result) => {
      if (result.status === "ok") setRecent(result.data);
    });
  }, []);

  useEffect(() => {
    void commands.appHome().then((result) => {
      // Without a profile folder, start at the system drive's root.
      setHome(result.status === "ok" ? result.data : "C:\\");
    });
  }, []);

  useEffect(() => {
    let isDisposed = false;
    void commands.settingsGet().then((result) => {
      if (isDisposed) return;
      if (result.status === "ok") setSettings(result.data);
      else console.error(`Settings didn't load: ${result.error.message}`);
    });
    const unlisten = events.settingsChanged.listen((event) =>
      setSettings(event.payload.settings),
    );
    return () => {
      isDisposed = true;
      void unlisten.then((stop) => stop());
    };
  }, []);

  // Until the settings arrive, keep the theme and material the window opened with
  // (window.rs); Rust applies the material itself, the page only clears its background.
  const material = settings?.config.look.material;
  useEffect(() => {
    if (material !== undefined) {
      document.documentElement.dataset.material = material;
    }
  }, [material]);

  const theme = settings?.config.look.theme;
  useEffect(() => {
    if (theme === undefined) return;
    applyTheme(theme);
    if (theme !== "system") return;
    // "Follow Windows" tracks Windows while Files runs.
    const onChange = () => applyTheme("system");
    darkQuery.addEventListener("change", onChange);
    return () => darkQuery.removeEventListener("change", onChange);
  }, [theme]);

  // `favourite`, as config.toml names the entries.
  const favourites = settings?.config.favourite ?? NO_FAVOURITES;
  useEffect(() => setFavourites(favourites), [favourites]);
  const scale = settings?.config.look.scale ?? 1;
  useEffect(() => setWindowScale(scale), [scale]);
  // `[[context_menu.pinned]]`: Windows menu entries in Files' row menu, live.
  const pinned = settings?.config.context_menu.pinned ?? NO_PINNED;
  useEffect(() => registerPinnedCommands(opsControls, pinned), [pinned]);
  const confirmsDeletes = settings?.config.deleting.confirm ?? true;
  useEffect(() => setConfirmsDeletes(confirmsDeletes), [confirmsDeletes]);
  const sizes = settings?.config.sizes;
  useEffect(() => {
    if (sizes !== undefined) setSizesConfig(sizes);
  }, [sizes]);
  const git = settings?.config.git;
  useEffect(() => {
    if (git !== undefined) setGitConfig(git);
  }, [git]);
  const search = settings?.config.search;
  useEffect(() => {
    if (search !== undefined) setSearchConfig(search);
  }, [search]);

  // Files' drop target (Rust) asks where the panes are and hands drops to them.
  useEffect(() => listenForDrags(), []);

  // A viewer linked to this window ("Link to pane", L): the pane follows its picture,
  // marked lent while the link lasts. Heard through this window, as the events Rust
  // sends one window are below: a plain listen hears every window's.
  useEffect(() => {
    const here = getCurrentWebviewWindow();
    const unlisten = events.viewerShowing(here).listen((event) => {
      const pane = activePane();
      if (pane === null) return;
      const path = event.payload.path;
      if (path === null) {
        pane.setLent(false);
        return;
      }
      const { folder, name } = splitPath(path);
      pane.setLent(true);
      pane.showFile(folder, name);
    });
    return () => {
      void unlisten.then((stop) => stop());
    };
  }, []);

  // The clipboard changes while another program has the focus: asked again on coming
  // back, so the Paste item reads right.
  useEffect(() => {
    const refresh = () => void refreshClipboard();
    refresh();
    window.addEventListener("focus", refresh);
    return () => window.removeEventListener("focus", refresh);
  }, []);

  const keymap = buildKeymap(listCommands(), settings?.config.keys ?? {});

  useEffect(() => {
    const dispatcher = createDispatcher(keymap, runCommand);
    const onKeyDown = (e: KeyboardEvent) => {
      // Behind an open overlay or menu only the commands that work while typing apply.
      const overlay = getOverlay();
      const inField =
        overlay !== null ||
        getMenu() !== null ||
        fieldKeepsKey(fieldOf(e.target), e);
      // The Settings window has keys of its own: Esc there gives them back to the list.
      const area: Area = isSettingsOverlay(overlay) ? "settings" : "main";
      if (dispatcher.handle(e, area, inField)) {
        e.preventDefault();
        return;
      }
      // Plain typing goes to the pane's quick filter; AltGr characters count as typing.
      const isPlain =
        !e.metaKey &&
        (!(e.ctrlKey || e.altKey) || e.getModifierState("AltGraph"));
      if (!inField && isPlain && activePane()?.filterKey(e.key)) {
        e.preventDefault();
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [keymap]);

  // Worked out as the palette opens. The React Compiler keeps a value until what it
  // reads from props or state changes, and a command's `when` reads the pane instead:
  // kept from the first render, the list showed the commands as they were at startup.
  const items: readonly PaletteItem[] =
    overlay === "palette"
      ? paletteItems(listCommands(), (id) => keymap.keysFor(id))
      : NO_ITEMS;
  // A command in several areas records the same conflict once per area.
  const conflicts = [
    ...new Set(keymap.conflicts.map((c) => describeConflict(c, commandTitle))),
  ];
  // Partial files from copies Files never finished, listed once when it starts; and,
  // with jobs still running, a question before quitting (final review I8).
  const [leftPartials, setLeftPartials] = useState<LeftPartial[]>([]);
  useEffect(() => {
    void commands.partialsLeft().then((found) => {
      if (found.length === 0) return;
      setLeftPartials(found);
      setOverlay("partials");
    });
    // Places in PDFs and books that reading.toml couldn't read, said once (the file as
    // it was is kept as reading.toml.broken).
    void commands.readingProblem().then((problem) => {
      if (problem !== null) notify(problem);
    });
    // Rust sends the exit questions and a waiting link to one window; a plain listen
    // would have every window ask, or take the link first.
    const here = getCurrentWebviewWindow();
    const asked = events.quitAsked(here).listen((e) => {
      void askToConfirm(quitQuestion(e.payload)).then((isWanted) => {
        if (isWanted) void commands.appQuitAnyway();
      });
    });
    // A different copy of Files was launched (B-3): Switch to it, or Keep this one.
    // Rust asks one window, so Keep in one can't empty what Switch in another wanted.
    const stale = events.staleCopy(here).listen((e) => {
      void answerStaleCopy(e.payload.message, {
        switchNow: (quitAnyway) => commands.instanceSwitch({ quitAnyway }),
        keep: () => commands.instanceKeep(),
        confirm: askToConfirm,
        notify,
      });
    });
    // The resident helper stopped answering and main restarted it (DESIGN §10).
    const restarted = events.helperRestarted.listen(() => {
      notify("Capture mode restarted.");
    });
    // A capture ended (FR-16): where it went, or why it failed.
    const captured = events.captureEnded.listen((e) => {
      rememberCapture(e.payload.path);
      notify(e.payload.message);
    });
    // Exiting would cut a recording short: ask first (exit.ask).
    const recordingAsked = events.exitDuringRecording(here).listen(() => {
      setOverlay("exitAsk");
    });
    // With these in place, Rust asks now a close it held before this page listened.
    void Promise.all([asked, stale, recordingAsked]).then(
      () => void commands.windowListening(),
    );
    // Closing this window would end programs in its terminals: Close anyway or Cancel.
    const closeAsked = events.windowCloseAsked(here).listen((e) => {
      void askToConfirm(closeWindowQuestion(e.payload.programs)).then(
        (isWanted) => {
          if (isWanted) void commands.windowCloseAnyway();
        },
      );
    });
    // A files-app:// link (B-11), taken as this window starts (Files may have been
    // started by the link) and whenever Files says one is waiting for this window.
    // A later launch's --run, --open-tab and --select (B-37) come the same way.
    // Two launches close together each wait, and run in the order they came (X13).
    const takeLink = () => {
      void commands.linkPending().then((links) => {
        for (const link of links) {
          takeLinkAnswer(link, {
            runCommand,
            openTab: openTabAt,
            connectLink: (id) => openConnectAt("link", id),
            notify,
          });
        }
      });
    };
    takeLink();
    const linked = events.linkWaiting(here).listen(takeLink);
    // DESIGN D-32: an update is ready ("restart to update"), or didn't install.
    const updated = events.updateNotice.listen((e) => {
      notify(e.payload.message);
    });
    // DESIGN 13: this window's first paint ends its open timing (the Diagnostics page).
    requestAnimationFrame(() =>
      requestAnimationFrame(() => void commands.diagnosticsWindowPainted()),
    );
    // DESIGN 10: Windows ended a session while the editor held unsaved text. Rust gives
    // the copies to the window in front; the question waits behind any other question
    // or dialog (review B-1), and until it's answered it's asked at every start.
    // An effect already cleaned up (React's development double mount) asks nothing: the
    // queue would otherwise hold the question twice.
    let isCurrent = true;
    void commands.recoveryWaiting().then(async (copies) => {
      if (!isCurrent || copies.length === 0) return;
      const answer = await askInTurn(recoveryQuestion(copies));
      if (answer === "yes") {
        // A copy that couldn't be put back is named, and offered again (review W5).
        const opened = await commands.recoveryOpen(copies);
        if (opened.problems.length > 0) notify(opened.problems.join(" "));
      } else if (answer === "other") void commands.recoveryLeave(copies);
    });
    // B-22: a crash report Files hasn't asked about yet.
    void commands.diagnosticsCrashedLastTime().then((report) => {
      if (report === null) return;
      void askToConfirm({
        message: "Files closed unexpectedly last time. Copy diagnostics?",
        detail:
          "They hold no passwords and show your home folder as ~. Paste them wherever you report the problem.",
        confirm: "Copy diagnostics",
        cancel: "Not now",
      }).then(async (isWanted) => {
        if (!isWanted) return;
        const copied = await commands.diagnosticsCopy();
        notify(
          copied.status === "ok" ? "Diagnostics copied." : copied.error.message,
        );
      });
    });
    return () => {
      isCurrent = false;
      // Unmounting (or crashing into the fallback): Rust holds no close for this page.
      void commands.windowStoppedListening();
      void asked.then((stop) => stop());
      void stale.then((stop) => stop());
      void restarted.then((stop) => stop());
      void captured.then((stop) => stop());
      void recordingAsked.then((stop) => stop());
      void closeAsked.then((stop) => stop());
      void linked.then((stop) => stop());
      void updated.then((stop) => stop());
    };
  }, []);
  const noticeSeconds = settings?.config.window.notice_seconds;
  useEffect(() => setNoticeSeconds(noticeSeconds), [noticeSeconds]);
  const problems = settings?.problems ?? [];
  const terminal = useTerminal();

  return (
    <div className="window">
      <Titlebar>
        {windowTabs !== null && (
          <WindowTabsBar windowTabs={windowTabs} update={updateWindowTabs} />
        )}
        <Toolbar
          showsFileButtons={settings?.config.window.buttons ?? true}
          keysFor={(id) => keymap.keysFor(id)}
        />
      </Titlebar>
      <main className="app">
        {problems.map((p) => (
          <p
            key={`${p.file}:${p.line}:${p.column}`}
            className="app-problem"
            role="status"
          >
            {describeProblem(p)}. Files keeps the last good settings until it's
            fixed.
          </p>
        ))}
        {(settings?.notes ?? []).map((n) => (
          <p
            key={`${n.line}:${n.column}:${n.message}`}
            className="app-note"
            role="status"
          >
            {describeProblem(n)}.
          </p>
        ))}
        {settings?.config.window.favourites !== false && (
          <FavouritesBar
            favourites={favourites}
            onOpen={(place) => activePane()?.openPlace(place)}
          />
        )}
        {home !== null &&
          windowTabs?.tabs.map((tab, index) => (
            <Frame
              key={tab.key}
              layout={tab.layout}
              onChange={(change) =>
                updateWindowTabs((s) => changeLayout(s, tab.key, change))
              }
              isShown={index === windowTabs.active}
              home={home}
              favourites={favourites}
              treeFollows={settings?.config.tree.follow ?? true}
              treeFilter={`${settings?.config.folders.hidden ?? false}:${settings?.config.folders.system ?? false}:${settings?.config.git.show ?? true}:${settings?.config.git.clean ?? false}:${settings?.config.tree.wsl ?? true}`}
            />
          ))}
        {terminal.start.count > 0 && (
          <Suspense fallback={null}>
            <TerminalPanel
              size={settings?.config.terminal.size ?? 14}
              closesOnExit={settings?.config.terminal.close ?? true}
            />
          </Suspense>
        )}
      </main>
      {overlay === "palette" && (
        <Palette
          items={items}
          recent={recent}
          onRun={(id) => {
            setOverlay(null);
            const kept = [id, ...recent.filter((x) => x !== id)].slice(
              0,
              RECENT_LIMIT,
            );
            setRecent(kept);
            void commands
              .paletteCommandsSave({ commands: kept })
              .then((result) => {
                if (result.status === "error") {
                  console.error(
                    `the palette could not keep ${id} as run last: ${result.error.message}`,
                  );
                }
              });
            runCommand(id);
          }}
          onGo={goToPlace}
          onClose={() => setOverlay(null)}
        />
      )}
      {overlay === "goto" && (
        <GoToDialog
          folder={activePane()?.address() ?? home ?? ""}
          title={tabTitle(activePane()?.address() ?? home ?? "")}
          onGo={goToPlace}
          onClose={() => setOverlay(null)}
        />
      )}
      {overlay === "held" && <HeldDialog onClose={() => setOverlay(null)} />}
      {overlay === "duplicates" && (
        <DuplicatesDialog
          folder={duplicatesFolderNow()}
          onShow={goToFile}
          onClose={() => setOverlay(null)}
        />
      )}
      {overlay === "compare" && (
        <CompareOverlay onClose={() => setOverlay(null)} />
      )}
      {overlay === "extractTo" && extractToAsk !== null && (
        <ExtractToDialog ask={extractToAsk} onClose={() => setOverlay(null)} />
      )}
      {overlay === "compress" && compressAsk !== null && (
        <CompressDialog ask={compressAsk} onClose={() => setOverlay(null)} />
      )}
      {overlay === "captureTrim" && trimAsk !== null && (
        <TrimDialog ask={trimAsk} onClose={() => setOverlay(null)} />
      )}
      {overlay === "captureGif" && gifAsk !== null && (
        <GifDialog
          ask={gifAsk}
          fps={settings?.config.captures.gif_fps ?? 15}
          onClose={() => setOverlay(null)}
        />
      )}
      {overlay === "captureFileAway" && fileAwayAsk !== null && (
        <FileAwayDialog ask={fileAwayAsk} onClose={() => setOverlay(null)} />
      )}
      {overlay === "captureFolder" && folderAsk !== null && (
        <CapturesFolderDialog
          ask={folderAsk}
          save={saveCapturesFolder}
          onClose={() => setOverlay(null)}
        />
      )}
      {overlay === "exitAsk" && (
        // Its reply can come after the quit question it led to has opened.
        <ExitAskDialog onClose={() => closeOverlay("exitAsk")} />
      )}
      {overlay === "workspace" && workspaceAsk !== null && (
        <WorkspaceDialog
          ask={workspaceAsk}
          deps={filesWorkspaceDeps(notify)}
          onClose={() => setOverlay(null)}
        />
      )}
      {overlay === "notes" && <NotesList onClose={() => setOverlay(null)} />}
      {overlay === "diagnostics" && (
        <DiagnosticsPage
          onClose={() => setOverlay(null)}
          onOpenLogFolder={() => runCommand("app.open-log-folder")}
        />
      )}
      {overlay === "booksFolder" && (
        <BooksFolderDialog
          shown={booksFolderShown}
          onDone={() => {
            setOverlay(null);
            // A shelf open now reads the folder it reads from now.
            if (activePane()?.address() === BOOKS_ADDRESS) {
              goToPlace(BOOKS_ADDRESS);
            }
          }}
          onClose={() => setOverlay(null)}
        />
      )}
      {overlay === "partials" && (
        <PartialsDialog found={leftPartials} onClose={() => setOverlay(null)} />
      )}
      {overlay === "finished" && (
        <FinishedJobsDialog onClose={() => setOverlay(null)} />
      )}
      {overlay === "target" && (
        <TargetDialog mode={targetModeNow()} onClose={() => setOverlay(null)} />
      )}
      {overlay === "properties" && (
        <PropertiesDialog onClose={() => setOverlay(null)} />
      )}
      {overlay === "newFile" && (
        <NewFileDialog onClose={() => setOverlay(null)} />
      )}
      {overlay === "search" && (
        <SearchDialog
          start={searchStartNow()}
          onSearch={async (ask) => {
            const pane = activePane();
            if (pane === null) return null;
            const refusal = await runSearch(pane, ask);
            if (refusal === null) pane.focusList();
            return refusal;
          }}
          onClose={() => setOverlay(null)}
        />
      )}
      {overlay === "rename" && (
        <RenameDialog
          sources={renameSourcesNow()}
          onRun={runRenames}
          onClose={() => {
            setOverlay(null);
            requestAnimationFrame(() => activePane()?.focusList());
          }}
        />
      )}
      {overlay === "recent" && (
        <RecentDialog onGo={goToPlace} onClose={() => setOverlay(null)} />
      )}
      {overlay === "connect" && (
        <ConnectDialog
          // Opened again at another start, it starts afresh there.
          key={
            connectStart === null
              ? "plain"
              : `${connectStart.kind}:${connectStart.host}`
          }
          startKind={connectStart?.kind}
          startHost={connectStart?.host}
          onClose={() => setOverlay(null)}
        />
      )}
      {overlay === "connections" && (
        <ConnectionsView onClose={() => setOverlay(null)} />
      )}
      {overlay === "cache" && <CacheDialog onClose={() => setOverlay(null)} />}
      {overlay === "smb" && smbAsk !== null && (
        <SmbDialog ask={smbAsk} onClose={() => setOverlay(null)} />
      )}
      {overlay === "keyChanged" && keyChange !== null && (
        <KeyChangedDialog change={keyChange} onClose={() => setOverlay(null)} />
      )}
      {menu !== null && (
        <ContextMenu
          key={menu.id}
          entries={menuEntries(listCommands(), menu.area, CTX, keymap.keysFor)}
          x={menu.x}
          y={menu.y}
          label={MENU_LABELS[menu.area] ?? "Menu"}
          onRun={(id) => {
            closeMenu();
            // A submenu (View, Sort By) opens in the menu's place, keeping its args.
            const submenu = getCommand(id)?.submenu;
            if (submenu !== undefined) {
              openMenu({ ...menu, area: submenu });
              return;
            }
            runCommand(id, menu.args);
            // A command that removed the item the menu came from (closing its tab)
            // leaves the focus nowhere; give it back to the list.
            requestAnimationFrame(() => {
              if (document.activeElement === document.body) {
                activePane()?.focusList();
              }
            });
          }}
          onClose={closeMenu}
        />
      )}
      {isSettingsOverlay(overlay) && (
        <SettingsWindow
          // Opened again at the other place, it starts afresh there.
          key={overlay}
          settings={settings}
          keymap={keymap}
          conflicts={conflicts}
          startAt={
            overlay === "shortcuts"
              ? "keys"
              : overlay === "linkSettings"
                ? "link"
                : null
          }
          onSaved={setSettings}
          onOpenFolder={() => runCommand("settings.open-folder")}
          onClose={() => setOverlay(null)}
        />
      )}
      {overlay === "keys" && (
        <KeySheet
          rows={keySheetRows(listCommands(), keymap, "main")}
          onChangeKeys={() => setOverlay("shortcuts")}
          onClose={() => setOverlay(null)}
        />
      )}
      <JobQuestion />
      <ConfirmDialog />
      {/* The running jobs' cards, then the newest note, at the window's corner. */}
      <div className="window-corner">
        <JobCards />
        <PoppedNote />
      </div>
      {/* Over whatever else is open: an archive's password can be asked for any time. */}
      <PasswordDialog />
      {/* A remote place's questions (net.dialog's queue): a host key, a password. */}
      <QuestionDialog />
      {/* Link: another PC asks to see and drive this one. */}
      <ConsentDialog />
    </div>
  );
}
