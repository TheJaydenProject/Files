import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
} from "react";
import {
  commands,
  type DriveDto,
  events,
  type GroupBy,
  type GroupSpec,
  type IpcError_Serialize,
  type PaneView_Serialize,
  type Row_Serialize,
  type SortSpec,
} from "../../bindings";
import type { CursorStep } from "../../commands/nav-commands";
import { getCommand, type MenuArea } from "../../commands/registry";
import { openMenu } from "../../menu";
import { givePassword } from "../archive/archive-actions";
import { archiveParts } from "../archive/archive-model";
import { frameControls } from "../frame/active-frame";
import { canMakeIn, dragOut } from "../ops/ops-actions";
import { nextZoom } from "../preview/preview-model";
import {
  PREVIEW_WIDTH,
  PreviewPanel,
  type PreviewTarget,
} from "../preview/preview-panel";
import { RemoteBar } from "../remote/cold-pane";
import { editRemote } from "../remote/edit-actions";
import { remoteChild } from "../remote/edit-model";
import { isRemoteAddress } from "../remote/net-model";
import {
  isContentsSearch,
  searchFolderOf,
  useSearchConfig,
} from "../search/search-actions";
import { isSearchAddress, rowPath, splitPath } from "../search/search-model";
import { alwaysOnNow, isCounting, stopCounting } from "../usage/sizes-actions";
import { TreemapView } from "../usage/treemap-view";
import { type ActivePane, registerPane, setActivePane } from "./active-pane";
import { AddressBar } from "./address-bar";
import { BAR_GLYPHS, BarButton } from "./breadcrumbs";
import {
  binColumns,
  booksColumns,
  fitWidth,
  searchColumns,
  shownColumns,
  valueText,
} from "./columns";
import {
  BIN_ADDRESS,
  BOOKS_ADDRESS,
  CAPTURES_ADDRESS,
  PC_ADDRESS,
} from "./crumbs";
import type { Renaming } from "./details-row";
import { applyFilterKey } from "./quick-filter";
import { selectedCounts } from "./selection-model";
import { StatusLine } from "./status-line";
import { usePane } from "./use-listing";
import { type CellShape, CellView } from "./views/cell-view";
import { gridStep } from "./views/grid-window";
import { type ViewId, viewLayout } from "./views/views";
import { VirtualList } from "./virtual-list";
import "./pane.css";
import "./git-badge.css";

type ViewResult =
  | { status: "ok"; data: PaneView_Serialize }
  | { status: "error"; error: IpcError_Serialize };

interface PaneProps {
  tab: number;
  /** Read once, when the pane mounts; after that it navigates by itself. */
  startAddress: string | null;
  /** The source pane: keys act on it; the other one tints warm (DESIGN Part II). */
  isActive: boolean;
  /** A click or focus inside this pane. */
  onActivate(): void;
  /** The folder shown changed; the layout keeps it for the next start. */
  onPlaceChange(place: string): void;
  /** The tab's sort, as the layout keeps it. */
  sort: SortSpec;
  onSortChange(sort: SortSpec): void;
  /** The tab's zoom in percent, as the layout keeps it. */
  zoom: number;
  onZoomChange(zoom: number): void;
  /** The tab's view (DESIGN Part II), as the layout keeps it. */
  view: ViewId;
  onViewChange(view: ViewId): void;
  /** "Keep the pane's zoom" for this tab. */
  keepZoom: boolean;
  onKeepZoomChange(on: boolean): void;
  /** The tab's columns (Part II's ids, "name" first), as the layout keeps them. */
  columns: readonly string[];
  onColumnsChange(columns: string[]): void;
  /** What the tab groups its rows by, as the layout keeps it. */
  group: GroupBy;
  onGroupChange(group: GroupBy): void;
}

/** Task 2.11 registers it; until then the bar has no clock button. */
const RECENT_COMMAND = "places.recent";

/** How many rows either side of the cursor "Size column to fit" measures. */
const FIT_ROWS = 200;

/** The Captures place's order, as Rust opens it: the newest first. */
const NEWEST_FIRST: SortSpec = {
  field: "modified",
  descending: true,
  foldersFirst: true,
};

/** One folder pane: address, the tab's view and status line (DESIGN Part II). */
export function Pane({
  tab,
  startAddress,
  isActive,
  onActivate,
  onPlaceChange,
  sort,
  onSortChange,
  zoom,
  onZoomChange,
  view,
  onViewChange,
  keepZoom,
  onKeepZoomChange,
  columns,
  onColumnsChange,
  group,
  onGroupChange,
}: PaneProps) {
  const sortRef = useRef(sort);
  useEffect(() => {
    sortRef.current = sort;
  });
  const layout = viewLayout(view, zoom);
  // The columns each window asks Rust for: set before the list's effects fetch rows.
  const columnsRef = useRef<readonly string[]>([]);
  const groupRef = useRef<GroupSpec>({
    by: group,
    headers: layout.kind === "rows",
  });
  const pane = usePane(tab, startAddress, sortRef, columnsRef, groupRef);
  const { state, dispatch } = pane;
  const rows = state.delta?.rowsInView ?? 0;
  const isPc = state.address === PC_ADDRESS;
  const isSearch = isSearchAddress(state.address);
  // The Recycle Bin (B-17): its rows name where items were, not where they are now.
  const isBin = state.address === BIN_ADDRESS;
  // The Captures place opens newest first; a column click sorts it otherwise for this
  // visit, and the tab's own sort stays as it was for its folders.
  const isCaptures = state.address === CAPTURES_ADDRESS;
  const [capturesSort, setCapturesSort] = useState<SortSpec>(NEWEST_FIRST);
  const shownSort = isCaptures ? capturesSort : sort;
  useEffect(() => {
    if (isCaptures) setCapturesSort(NEWEST_FIRST);
  }, [isCaptures]);
  // A capture landing, or a command that made, moved or put back captures, shows there
  // at once: the place isn't watched.
  const showView = pane.show;
  useEffect(() => {
    if (!isCaptures) return;
    const refresh = () =>
      void commands.listingRefresh({ tab }).then((result) => {
        if (result.status === "ok") showView(result.data);
      });
    const ended = events.captureEnded.listen((e) => {
      if (e.payload.path !== null) refresh();
    });
    const changed = events.capturesChanged.listen(refresh);
    return () => {
      void ended.then((unlisten) => unlisten());
      void changed.then((unlisten) => unlisten());
    };
  }, [isCaptures, tab, showView]);
  const searchConfig = useSearchConfig();
  // "Group the results by folder" ([search] by_folder) holds in every results pane; the
  // tab keeps its own grouping for its folders.
  const shownGroup: GroupBy =
    isSearch && searchConfig.by_folder ? "folder" : group;
  // Header rows only where there are rows: the icon views keep the grouped order.
  const groupSpec: GroupSpec = {
    by: shownGroup,
    headers: layout.kind === "rows",
  };
  // A changed grouping (or a view with or without headers) goes to Rust; the first one
  // went with the open.
  const { followCursorEntry } = pane;
  useEffect(() => {
    const before = groupRef.current;
    if (before.by === shownGroup && before.headers === groupSpec.headers) {
      return;
    }
    groupRef.current = { by: shownGroup, headers: groupSpec.headers };
    // The rows renumber; the cursor stays on its file.
    followCursorEntry();
    void commands.listingSetGroup({ tab, group: groupRef.current });
  }, [shownGroup, groupSpec.headers, tab, followCursorEntry]);
  // Search results show Part II's reduced set, whatever the tab's own columns; the Books
  // shelf its own.
  const shown = isSearch
    ? searchColumns(isContentsSearch(state.address))
    : isBin
      ? binColumns()
      : state.address === BOOKS_ADDRESS
        ? booksColumns()
        : shownColumns(columns, isPc);
  // Cells only in the views with columns; the icon views need none.
  const columnsKey =
    layout.kind === "rows" ? shown.map((c) => c.id).join(",") : "";
  const { restale } = pane;
  useLayoutEffect(() => {
    columnsRef.current = columnsKey === "" ? [] : columnsKey.split(",");
    restale();
  }, [columnsKey, restale]);
  // Columns sized to fit, by id, for this pane while Files runs.
  const [widths, setWidths] = useState<Record<string, number>>({});
  const [notice, setNotice] = useState<string | null>(null);
  const [drive, setDrive] = useState<DriveDto | null>(null);
  // Why nothing here can go to the recycle bin, for the chip and for Del.
  const [noBin, setNoBin] = useState<string | null>(null);
  const [renaming, setRenaming] = useState<Renaming | null>(null);
  // A linked viewer pins this pane's folder ("Link to pane").
  const [isLent, setIsLent] = useState(false);
  // Disk usage of this folder, shown in place of the list (Ctrl+Shift+U).
  const [usageFolder, setUsageFolder] = useState<string | null>(null);
  // The preview beside the list (F12), for this pane while Files runs.
  // `fitted`: the fraction of its own size a fitted picture shows at, where Zoom in
  // and out start from.
  const [preview, setPreview] = useState({
    isShown: false,
    width: PREVIEW_WIDTH,
    zoom: null as number | null,
    fitted: 1,
    reload: 0,
  });
  // A new item to rename once the cursor is on it, and a rename being saved.
  const pendingRename = useRef<string | null>(null);
  const isSavingName = useRef(false);
  const driveLetter =
    /^([A-Za-z]):/.exec(state.address)?.[1]?.toUpperCase() ?? null;

  // A visit, for Recent folders: once per folder that listed without an error, so F5
  // and live changes don't count again.
  const visitedRef = useRef<string | null>(null);
  const isListed =
    state.delta?.done === true && state.error === null && state.address !== "";
  useEffect(() => {
    // A search's results are no folder to come back to.
    if (
      !isListed ||
      visitedRef.current === state.address ||
      isSearch ||
      isBin
    ) {
      return;
    }
    visitedRef.current = state.address;
    void commands.recentsVisit({ folder: state.address });
  }, [isListed, state.address, isSearch, isBin]);

  // The drive bar asks again with each new listing (a navigation or F5), not with every
  // change in the folder.
  useEffect(() => {
    if (driveLetter === null || state.generation === null) {
      setDrive(null);
      return;
    }
    let isCurrent = true;
    void commands.driveGet({ letter: driveLetter }).then((result) => {
      if (isCurrent) setDrive(result.status === "ok" ? result.data : null);
    });
    return () => {
      isCurrent = false;
    };
  }, [driveLetter, state.generation]);
  // Asked once per folder: whether its items can go to the recycle bin.
  useEffect(() => {
    setNoBin(null);
    if (!canMakeIn(state.address)) return;
    let isCurrent = true;
    void commands.opsBinRefusal({ folder: state.address }).then((result) => {
      if (isCurrent && result.status === "ok") setNoBin(result.data);
    });
    return () => {
      isCurrent = false;
    };
  }, [state.address]);

  // The file the preview shows: the row under the cursor, not a group's header, a drive
  // in This PC, or an entry inside an archive (no file on disk to read).
  const cursorRow = rows > 0 ? pane.rowAt(state.cursor) : undefined;
  const archive = archiveParts(state.address);
  const previewTarget: PreviewTarget | null =
    isPc ||
    isBin ||
    archive !== null ||
    cursorRow === undefined ||
    cursorRow.group
      ? null
      : {
          path: rowPath(state.address, cursorRow),
          name: cursorRow.name,
          size: cursorRow.size ?? 0,
          isDir: cursorRow.isDir,
          modifiedMs: cursorRow.modifiedMs,
          // An online-only file's preview waits to be asked (13A fix X4).
          cloud: cursorRow.cloud ?? null,
        };

  const sectionRef = useRef<HTMLElement>(null);
  const startRef = useRef(startAddress);
  // How the arrows and PageUp/PageDown move: one cell a row in the details views.
  const shape = useRef<CellShape>({ across: 1, flow: "rows", perPage: 20 });
  const pendingFilter = useRef<string | null>(null);
  const { open } = pane;

  // The start folder opens here rather than in usePane, so a failure can show below.
  // Later changes to the prop are the layout following this pane, not a request to go.
  useEffect(() => {
    const start = startRef.current;
    if (start === null) return;
    void open(start).then((message) => {
      if (message !== null) setNotice(message);
    });
  }, [open]);

  const openRow = async (index: number) => {
    const row = pane.rowAt(index);
    // A group's header opens nothing.
    if (row === undefined || row.group || state.generation === null) return;
    setNotice(null);
    // A file on a server opens through a copy on this PC (Edit, Shift+F4), which
    // refuses programs; its saves go back to the server.
    if (isRemoteAddress(state.address) && !row.isDir) {
      const problem = await editRemote(remoteChild(state.address, row.name));
      if (problem !== null) setNotice(problem);
      return;
    }
    // An encrypted file inside an archive: archive.password, then try again, until it
    // opens or the person gives up.
    while (true) {
      // The row's listing goes along: Rust refuses an id from a listing it has replaced.
      const result = await commands.entryOpen({
        tab,
        entry: row.id,
        generation: state.generation,
      });
      if (result.status === "ok") {
        if (result.data.kind === "navigated") pane.show(result.data.view);
        return;
      }
      const isLocked =
        result.error.code === "needs_password" && archive !== null;
      const isWrong = result.error.message.startsWith("Wrong password");
      if (!isLocked || !(await givePassword(archive.file, isWrong))) {
        setNotice(result.error.message);
        return;
      }
    }
  };

  // Ctrl+Enter and Shift+Enter (Part II): a folder opens in the other pane or a new
  // tab beside this one; a file has nowhere else to go, so it opens as Enter opens it.
  const openRowElsewhere = async (
    index: number,
    where: "otherPane" | "newTab",
  ) => {
    const row = pane.rowAt(index);
    if (row === undefined || row.group || state.generation === null) return;
    if (!row.isDir) return openRow(index);
    setNotice(null);
    const result = await commands.entryPlace({
      tab,
      entry: row.id,
      generation: state.generation,
    });
    if (result.status === "error") setNotice(result.error.message);
    else if (result.data !== null)
      frameControls.openPlace(result.data, tab, where);
  };

  const go = async (step: () => Promise<ViewResult>) => {
    setNotice(null);
    const result = await step();
    if (result.status === "ok") pane.show(result.data);
    else setNotice(result.error.message);
  };

  /** At most one filter call per frame while someone types (DESIGN Part II). */
  const sendFilter = (text: string) => {
    const isScheduled = pendingFilter.current !== null;
    pendingFilter.current = text;
    if (isScheduled) return;
    requestAnimationFrame(() => {
      const latest = pendingFilter.current ?? "";
      pendingFilter.current = null;
      void commands.listingSetFilter({ tab, text: latest });
    });
  };

  const grid = () =>
    sectionRef.current?.querySelector<HTMLElement>(".pane-grid") ?? null;
  // The row menu gets its own point as args: its Windows menu… opens there too.
  const openRowMenu = (x: number, y: number) =>
    openMenu({ area: "row", x, y, args: { x, y }, returnFocus: grid() });
  const cursorPoint = () => {
    const list = grid();
    const row = list
      ?.querySelector(`#pane-row-${state.cursor}`)
      ?.getBoundingClientRect();
    const box = list?.getBoundingClientRect();
    return { x: row?.left ?? box?.left ?? 0, y: row?.bottom ?? box?.top ?? 0 };
  };

  /** Moves the cursor plainly, extending the selection (Shift) or keeping it (Ctrl). */
  const moveTo = (by: CursorStep, how: "plain" | "extend" | "keep") => {
    switch (by) {
      case "home":
        return dispatch({ type: "cursor", to: 0, how });
      case "end":
        return dispatch({ type: "cursor", to: rows - 1, how });
      case "pageUp":
        return dispatch({ type: "move", by: -shape.current.perPage, how });
      case "pageDown":
        return dispatch({ type: "move", by: shape.current.perPage, how });
      case "up":
      case "down":
      case "left":
      case "right": {
        // Left and Right in the details views, or past an edge, go nowhere.
        const to = gridStep(state.cursor, by, shape.current, rows);
        if (to === state.cursor) return;
        return dispatch({ type: "move", by: to - state.cursor, how });
      }
      default:
        return dispatch({ type: "move", by, how });
    }
  };

  /**
   * Fitted widths with column `id` sized to fit (null: every column shown): the widest
   * of its title and its cells in the rows fetched near the cursor, as the list draws them.
   */
  const fitColumns = (id: string | null): Record<string, number> => {
    const list = grid();
    const context = document.createElement("canvas").getContext("2d");
    if (list === null || context === null) return widths;
    context.font = getComputedStyle(
      list.querySelector(".pane-row .pane-cell") ?? list,
    ).font;
    const measure = (text: string) => context.measureText(text).width;
    const nowMs = Date.now();
    const near: Row_Serialize[] = [];
    const end = Math.min(rows, state.cursor + FIT_ROWS);
    for (let i = Math.max(0, state.cursor - FIT_ROWS); i < end; i++) {
      const row = pane.rowAt(i);
      if (row !== undefined && row.values.length === shown.length)
        near.push(row);
    }
    const next = { ...widths };
    shown.forEach((column, k) => {
      if (id !== null && column.id !== id) return;
      next[column.id] = fitWidth(
        [column.title, ...near.map((row) => valueText(row.values[k], nowMs))],
        measure,
      );
    });
    return next;
  };

  const controls: ActivePane = {
    moveCursor: (by) => moveTo(by, "plain"),
    moveSelecting: moveTo,
    toggle: () => dispatch({ type: "select", what: "toggle" }),
    all: () => dispatch({ type: "select", what: "all" }),
    none: () => dispatch({ type: "select", what: "clear" }),
    invert: () => dispatch({ type: "select", what: "invert" }),
    open: () => void openRow(state.cursor),
    openElsewhere: (where) => void openRowElsewhere(state.cursor, where),
    back: () => void go(() => commands.paneBack({ tab })),
    forward: () => void go(() => commands.paneForward({ tab })),
    up: () => void go(() => commands.paneUp({ tab })),
    // F5 keeps the cursor on its row once the folder is read again.
    refresh: () =>
      void go(() =>
        commands.listingRefresh({
          tab,
          selectName: pane.rowAt(state.cursor)?.name ?? null,
        }),
      ),
    editPath: () => dispatch({ type: "editPath", on: true }),
    openPlace: (address) => {
      setNotice(null);
      void open(address).then((message) => {
        if (message !== null) setNotice(message);
      });
    },
    showFile: (folder, name) => {
      setNotice(null);
      // In this folder already: the cursor goes to the row, with no new read.
      if (folder.toLowerCase() === state.address.toLowerCase()) {
        void commands.listingRowOfName({ tab, name }).then((result) => {
          if (result.status === "ok" && result.data !== null) {
            dispatch({ type: "cursor", to: result.data });
          }
        });
        return;
      }
      void open(folder).then(async (message) => {
        if (message !== null) {
          setNotice(message);
          return;
        }
        await go(() => commands.listingRefresh({ tab, selectName: name }));
      });
    },
    tab: () => tab,
    selectNames: (names) =>
      dispatch({ type: "selectNames", names: [...names] }),
    setLent: setIsLent,
    folderCount: () => state.delta?.folders ?? 0,
    cursorIsFolder: () => {
      const row = pane.rowAt(state.cursor);
      return row !== undefined && !row.group && row.isDir;
    },
    showUsage: setUsageFolder,
    previewShown: () => preview.isShown,
    togglePreview: () =>
      setPreview((p) => ({ ...p, isShown: !p.isShown, zoom: null })),
    zoomPreview: (way) =>
      setPreview((p) => ({
        ...p,
        zoom:
          way === "fit"
            ? null
            : way === "actual"
              ? 1
              : nextZoom(p.zoom, way, p.fitted),
      })),
    reloadPreview: () => setPreview((p) => ({ ...p, reload: p.reload + 1 })),
    focusList: () =>
      sectionRef.current
        ?.querySelector<HTMLElement>(".pane-grid")
        ?.focus({ preventScroll: true }),
    address: () => state.address,
    cursorName: () => {
      const row = pane.rowAt(state.cursor);
      return row === undefined || row.group ? null : row.name;
    },
    cursorCloud: () => {
      const row = pane.rowAt(state.cursor);
      return row === undefined || row.group ? null : row.cloud;
    },
    rename: () => {
      const row = pane.rowAt(state.cursor);
      if (row === undefined || row.group) return;
      if (archive !== null) {
        setNotice(
          "What is inside an archive can't be changed. Extract it first.",
        );
        return;
      }
      if (isBin) {
        setNotice("Restore it to rename it: Restore is in its menu.");
        return;
      }
      setRenaming({
        index: state.cursor,
        name: row.name,
        isDir: row.isDir,
        folder: row.folder,
        error: null,
      });
    },
    reveal: async (name, then) => {
      if (then === "rename") pendingRename.current = name;
      await go(() => commands.listingRefresh({ tab, selectName: name }));
    },
    notice: (message) => setNotice(message),
    chosenItems: () => {
      if (state.generation === null || rows === 0) return null;
      // While nothing is chosen, the cursor's entry, by its id: rows may move meanwhile.
      // A group's header under the cursor is nothing to act on.
      const under = pane.rowAt(state.cursor);
      if (!state.selecting.isChosen && under?.group) return null;
      const cursor = state.selecting.isChosen ? null : (under?.id ?? null);
      return { kind: "chosen", tab, generation: state.generation, cursor };
    },
    whenSelected: pane.whenSelected,
    noBin: () => noBin,
    openFilesMenu: () => {
      const at = cursorPoint();
      if (rows > 0) openRowMenu(at.x, at.y);
      else openPaneMenu(at.x, at.y);
    },
    cursorPoint,
    isReading: () => state.delta?.done !== true,
    cursorPath: () => {
      const row = pane.rowAt(state.cursor);
      if (row === undefined || row.group) return null;
      // A search result carries its folder; elsewhere only a folder's rows have a path.
      return row.folder !== null || canMakeIn(state.address)
        ? rowPath(state.address, row)
        : null;
    },
    zoom: () => zoom,
    setZoom: onZoomChange,
    view: () => view,
    setView: onViewChange,
    keepZoom: () => keepZoom,
    setKeepZoom: onKeepZoomChange,
    openMenu: (area: MenuArea) => {
      const at = cursorPoint();
      openMenu({ area, x: at.x, y: at.y, returnFocus: grid() });
    },
    columns: () => columns,
    setColumns: onColumnsChange,
    group: () => group,
    setGroup: onGroupChange,
    isPc: () => isPc,
    fit: (id) => setWidths(fitColumns(id)),
    focusHeader: () =>
      grid()?.querySelector<HTMLButtonElement>(".pane-column-button")?.focus(),
    sort: () => shownSort,
    setSort: (next) => {
      void commands.listingSetSort({ tab, sort: next });
      if (isCaptures) setCapturesSort(next);
      else onSortChange(next);
    },
    filterKey: (key) => {
      // Esc stops a running size count first (Part II), then clears the filter.
      if (key === "Escape" && isCounting()) {
        stopCounting();
        return true;
      }
      const next = applyFilterKey(state.filter, key);
      if (next.action === "up") {
        void go(() => commands.paneUp({ tab }));
        return true;
      }
      if (next.filter === state.filter) return false;
      dispatch({ type: "filter", text: next.filter });
      sendFilter(next.filter);
      return true;
    },
  };

  // Keys reach the source pane through the active-pane holder, with the latest state.
  // React runs every cleanup before any setup, so switching panes never leaves both set.
  useEffect(() => {
    if (!isActive) return;
    setActivePane(controls);
    return () => setActivePane(null);
  });

  useEffect(() => registerPane(tab, controls));

  // A 7z whose names are encrypted lists nothing without its password: ask, then read it
  // again; after a wrong one, ask again saying so. Giving up leaves the reason shown.
  const lockedArchive =
    archive !== null && state.delta?.error?.code === "needs_password"
      ? archive.file
      : null;
  const wasWrong =
    state.delta?.error?.message.startsWith("Wrong password") === true;
  // Asked once per listing: giving up isn't asked again until F5 or "Archive password…".
  // biome-ignore lint/correctness/useExhaustiveDependencies: controls is new each render; the listing it reads again is the one this effect saw.
  useEffect(() => {
    void state.generation;
    if (lockedArchive === null) return;
    let isCurrent = true;
    void givePassword(lockedArchive, wasWrong).then((given) => {
      if (isCurrent && given) controls.refresh();
    });
    return () => {
      isCurrent = false;
    };
  }, [lockedArchive, wasWrong, state.generation]);

  // `search.follow`: the other pane shows the folder of the result under the cursor.
  const followed =
    isSearch &&
    isActive &&
    searchConfig.follow &&
    cursorRow !== undefined &&
    !cursorRow.group
      ? rowPath(state.address, cursorRow)
      : null;
  useEffect(() => {
    const parts = followed === null ? null : splitPath(followed);
    if (parts !== null) {
      frameControls.showFileInOtherPane(parts.folder, parts.name);
    }
  }, [followed]);

  // "Always show folder sizes on local disks": each listing read on this PC's own disks
  // counts its folders once, quietly (no job card or note); the next one stops it.
  const countedRef = useRef<number | null>(null);
  const isOwnDisk = drive?.kind === "fixed";
  useEffect(() => {
    if (!isListed || !isOwnDisk || state.generation === null) return;
    if (countedRef.current === state.generation || !alwaysOnNow()) return;
    countedRef.current = state.generation;
    void commands.sizesQuiet({ tab });
  });

  // A new item's name opens for editing once the cursor reaches its row.
  useEffect(() => {
    const name = pendingRename.current;
    const row = pane.rowAt(state.cursor);
    if (name === null || row?.name !== name) return;
    pendingRename.current = null;
    setRenaming({
      index: state.cursor,
      name,
      isDir: row.isDir,
      folder: row.folder,
      error: null,
    });
  });

  // Another folder: no rename carries over.
  useEffect(() => {
    void state.address;
    pendingRename.current = null;
    setRenaming(null);
  }, [state.address]);

  /** Ends an inline rename: null or the same name changes nothing; a refused name stays open with the reason. */
  const finishRename = async (text: string | null) => {
    const editing = renaming;
    if (editing === null || isSavingName.current) return;
    if (text === null || text === editing.name) {
      if (editing.error !== null) setNotice(null);
      setRenaming(null);
      controls.focusList();
      return;
    }
    isSavingName.current = true;
    // On a server, F2 renames there at once, never over a name taken (review F8).
    const isServer = isRemoteAddress(state.address);
    const result = isServer
      ? await commands.netRename({
          address: remoteChild(state.address, editing.name),
          name: text,
        })
      : await commands.opsRename({
          path: rowPath(state.address, editing),
          name: text,
        });
    isSavingName.current = false;
    if (result.status === "error") {
      // The reason shows on the pane's notice line; the box stays open for another try.
      setNotice(result.error.message);
      setRenaming({ ...editing, error: result.error.message });
      return;
    }
    setNotice(null);
    setRenaming(null);
    // A server's rename answers with the name it gave, trimmed (review G25).
    await controls.reveal(isServer ? result.data : text);
    controls.focusList();
  };

  // A search's results end with Files: the tab keeps the folder searched for next time.
  useEffect(() => {
    if (state.address === "") return;
    onPlaceChange(
      isSearchAddress(state.address)
        ? (searchFolderOf(state.address) ?? state.address)
        : state.address,
    );
  }, [state.address, onPlaceChange]);

  // Becoming the source pane (Tab, or a command) brings the keyboard focus along, unless
  // it is already somewhere inside this pane.
  useEffect(() => {
    const section = sectionRef.current;
    if (!isActive || section === null) return;
    if (section.contains(document.activeElement)) return;
    section
      .querySelector<HTMLElement>(".pane-grid")
      ?.focus({ preventScroll: true });
  }, [isActive]);

  const thumbs =
    layout.showsThumbs && state.generation !== null
      ? { tab, generation: state.generation }
      : null;
  // Stable, so the cell view reports a new shape only when it really changes.
  const onShape = useCallback((next: CellShape) => {
    shape.current = next;
  }, []);

  // What the place said about this listing (a search that read every folder) shows
  // until something newer has to be said.
  const shownNotice = notice ?? state.delta?.note ?? null;

  const recent = getCommand(RECENT_COMMAND);
  const openPaneMenu = (x: number, y: number) =>
    openMenu({
      area: "pane",
      x,
      y,
      returnFocus:
        sectionRef.current?.querySelector<HTMLElement>(".pane-grid") ?? null,
    });

  /** A row's right-click: its menu, a group header's the pane's. */
  const rowMenu = (index: number, x: number, y: number) => {
    if (pane.rowAt(index)?.group) {
      openPaneMenu(x, y);
      return;
    }
    // A row outside the selection is selected alone first, as in Explorer.
    const isChosenRow = state.selecting.isChosen
      ? pane.rowAt(index)?.selected === true
      : index === state.cursor;
    if (!isChosenRow) dispatch({ type: "cursor", to: index, how: "plain" });
    openRowMenu(x, y);
  };

  return (
    <section
      ref={sectionRef}
      className="pane"
      aria-label={state.address}
      data-tab={tab}
      data-active={isActive}
      data-lent={isLent || undefined}
      onPointerDownCapture={onActivate}
      onFocusCapture={onActivate}
    >
      <div className="pane-bar">
        <BarButton
          glyph={BAR_GLYPHS.back}
          label="Back"
          keys="Alt+Left"
          isDisabled={!state.canBack}
          onClick={controls.back}
        />
        <BarButton
          glyph={BAR_GLYPHS.forward}
          label="Forward"
          keys="Alt+Right"
          isDisabled={!state.canForward}
          onClick={controls.forward}
        />
        <BarButton
          glyph={BAR_GLYPHS.up}
          label="Up one folder"
          keys="Alt+Up"
          isDisabled={!state.canUp}
          onClick={controls.up}
        />
        <BarButton
          glyph={BAR_GLYPHS.refresh}
          label="Refresh"
          keys="F5"
          onClick={controls.refresh}
        />
        <AddressBar
          address={state.address}
          isEditing={state.editingPath}
          onEdit={() => dispatch({ type: "editPath", on: true })}
          onSubmit={(text) => {
            setNotice(null);
            // A path Rust rejects stays in the box, with the reason below it.
            void open(text).then((message) => {
              if (message !== null) setNotice(message);
            });
          }}
          onCancel={() => {
            dispatch({ type: "editPath", on: false });
            setNotice(null);
          }}
          onGo={(address) => {
            // The folder you're in reads again, keeping the cursor, as F5 does.
            if (address === state.address) controls.refresh();
            else controls.openPlace(address);
          }}
          onCrumbMenu={(place, x, y) =>
            openMenu({
              area: "crumb",
              x,
              y,
              args: { tab, place },
              returnFocus:
                sectionRef.current?.querySelector<HTMLElement>(".pane-grid") ??
                null,
            })
          }
        />
        {recent !== undefined && (
          <BarButton
            glyph={BAR_GLYPHS.history}
            label="Recent folders"
            keys="Ctrl+P"
            onClick={() => void recent.run({ area: "main" })}
          />
        )}
      </div>
      {isRemoteAddress(state.address) && (
        <RemoteBar
          address={state.address}
          version={state.delta?.version ?? 0}
          isDone={state.delta?.done ?? false}
          onRefresh={controls.refresh}
        />
      )}
      {shownNotice !== null && (
        <p id="pane-notice" className="pane-notice" role="status">
          {shownNotice}
        </p>
      )}
      <div className="pane-body">
        {usageFolder !== null ? (
          <TreemapView
            tab={tab}
            folder={usageFolder}
            cursorName={
              cursorRow === undefined || cursorRow.group ? null : cursorRow.name
            }
            onClose={() => {
              setUsageFolder(null);
              requestAnimationFrame(() => controls.focusList());
            }}
          />
        ) : state.error !== null ? (
          // A folder that's gone keeps its pane menu, with "Remove this folder from the
          // favourites" when it was one (Review Focus 3); keys reach it from the palette.
          <p
            className="pane-error"
            role="alert"
            onContextMenu={(e) => {
              e.preventDefault();
              openPaneMenu(e.clientX, e.clientY);
            }}
          >
            {state.error}
          </p>
        ) : layout.kind === "cells" ? (
          <CellView
            view={view}
            layout={layout}
            rows={rows}
            cursor={state.cursor}
            generation={state.generation}
            rowAt={pane.rowAt}
            isFresh={pane.isFresh}
            fetchRows={(first, count) => void pane.fetchRows(first, count)}
            isFollowing={!state.selecting.isChosen}
            onPick={(index, how) =>
              dispatch({ type: "cursor", to: index, how })
            }
            onDragOut={() => void dragOut()}
            onOpen={(index) => void openRow(index)}
            onShape={onShape}
            folder={state.address}
            thumbs={thumbs}
            onPaneMenu={openPaneMenu}
            onRowMenu={rowMenu}
            renaming={renaming}
            onRenameDone={(text) => void finishRename(text)}
          />
        ) : (
          <VirtualList
            rows={rows}
            cursor={state.cursor}
            generation={state.generation}
            rowAt={pane.rowAt}
            isFresh={pane.isFresh}
            fetchRows={(first, count) => void pane.fetchRows(first, count)}
            isFollowing={!state.selecting.isChosen}
            onPick={(index, how) =>
              dispatch({ type: "cursor", to: index, how })
            }
            onDragOut={() => void dragOut()}
            onOpen={(index) => void openRow(index)}
            onPageRows={(n) => {
              shape.current = { across: 1, flow: "rows", perPage: n };
            }}
            sort={shownSort}
            folder={state.address}
            columns={shown}
            widths={widths}
            onSort={(field) =>
              controls.setSort(
                // The sorted column again turns it round, as in Explorer.
                field === shownSort.field
                  ? { ...shownSort, descending: !shownSort.descending }
                  : { ...shownSort, field, descending: false },
              )
            }
            onHeaderMenu={(column, x, y) =>
              openMenu({
                area: "header",
                x,
                y,
                args: { column },
                returnFocus: grid(),
              })
            }
            onPaneMenu={openPaneMenu}
            onRowMenu={rowMenu}
            zoom={zoom}
            rowHeight={layout.cell.h}
            iconCss={layout.icon}
            thumbs={thumbs}
            renaming={renaming}
            onRenameDone={(text) => void finishRename(text)}
          />
        )}
        {preview.isShown && (
          <PreviewPanel
            target={previewTarget}
            width={preview.width}
            zoom={preview.zoom}
            reload={preview.reload}
            onFitted={(fitted) => setPreview((p) => ({ ...p, fitted }))}
            onWidth={(width) => setPreview((p) => ({ ...p, width }))}
          />
        )}
      </div>
      <StatusLine
        delta={state.delta}
        selected={selectedCounts(
          state.selecting.isChosen,
          rows > 0 ? pane.rowAt(state.cursor) : undefined,
          state.delta?.selected ?? null,
        )}
        filter={state.filter}
        isPc={isPc}
        drive={drive}
        noBin={noBin}
        zoom={zoom}
        iconSize={layout.kind === "cells" ? layout.icon : null}
        onZoom={onZoomChange}
      />
    </section>
  );
}
