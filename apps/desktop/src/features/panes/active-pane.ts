import type {
  CloudBadge,
  GroupBy,
  Items_Deserialize,
  SortSpec,
} from "../../bindings";
import type { ColumnsControls } from "../../commands/columns-commands";
import type { GroupControls } from "../../commands/group-commands";
import type { PaneControls } from "../../commands/nav-commands";
import type { PaneViewControls } from "../../commands/pane-commands";
import type { PreviewControls } from "../../commands/preview-commands";
import type { MenuArea } from "../../commands/registry";
import type { SelectControls } from "../../commands/select-commands";
import type { ViewPaneControls } from "../../commands/view-commands";
import type { ViewId } from "./views/views";

/** What a mounted pane offers to keys and to the frame. */
export interface ActivePane
  extends PaneControls,
    SelectControls,
    Omit<ColumnsControls, "columns"> {
  /** The tab's columns (Part II's ids, "name" first). */
  columns(): readonly string[];
  /** What the tab groups its rows by, kept with the tab. */
  group(): GroupBy;
  setGroup(by: GroupBy): void;
  /** A key the dispatcher didn't use, for the quick filter; true when it was used. */
  filterKey(key: string): boolean;
  /** Opens a folder here, as typing it into the address box would. */
  openPlace(address: string): void;
  /** Opens `folder` here with the cursor on `name` once it is listed. */
  showFile(folder: string, name: string): void;
  /** The tab this pane shows, as Rust names it. */
  tab(): number;
  /** "Select the marked files": exactly the rows with these names. */
  selectNames(names: readonly string[]): void;
  /** How many folders the listing holds. */
  folderCount(): number;
  /** The row under the cursor is a folder. */
  cursorIsFolder(): boolean;
  /** Disk usage of `folder` in place of the list, until Esc or Close. */
  showUsage(folder: string): void;
  /** A linked viewer pins this pane's folder (`data-lent`), or lets it go. */
  setLent(isLent: boolean): void;
  /** The preview panel beside the list (F12). */
  previewShown(): boolean;
  togglePreview(): void;
  zoomPreview(way: "in" | "out" | "fit" | "actual"): void;
  reloadPreview(): void;
  /** Puts the keyboard focus on the list. */
  focusList(): void;
  /** The place shown, as Rust writes it. */
  address(): string;
  sort(): SortSpec;
  /** Sorts the listing and keeps the sort with the tab. */
  setSort(sort: SortSpec): void;
  /** The pane's zoom in percent, kept with the tab. */
  zoom(): number;
  setZoom(zoom: number): void;
  /** The tab's view (DESIGN Part II), kept with the tab. */
  view(): ViewId;
  setView(view: ViewId): void;
  /** "Keep the pane's zoom": a new view takes the zoom along. */
  keepZoom(): boolean;
  setKeepZoom(on: boolean): void;
  /** Opens a menu at the cursor's row, as the palette's View, Sort By and Group By do. */
  openMenu(area: MenuArea): void;
  /** The name of the row under the cursor; null when there is none. */
  cursorName(): string | null;
  /** OneDrive's state of the row under the cursor; null when it isn't a cloud file. */
  cursorCloud(): CloudBadge | null;
  /** Edits the name of the row under the cursor where it is (F2). */
  rename(): void;
  /**
   * Reads the folder again and puts the cursor on `name` once it is listed; with
   * `then: "rename"` its name opens for editing there, as a new item's does in Explorer.
   */
  reveal(name: string, then?: "rename"): Promise<void>;
  /** Shows a message under the list, as a failed open does. */
  notice(message: string): void;
  /**
   * What an operation acts on here: the chosen rows, or the row under the cursor while
   * nothing is chosen, named for Rust by tab and listing; null before a listing.
   */
  chosenItems(): Items_Deserialize | null;
  /** Resolves once Rust has every selection change made so far. */
  whenSelected(): Promise<void>;
  /** Why nothing here can go to the recycle bin; null when it can, or until Rust says. */
  noBin(): string | null;
  /** Files' menu for the cursor's row, or the pane's menu in an empty folder. */
  openFilesMenu(): void;
  /** Where the cursor's row is, in viewport pixels: a menu opened by key opens there. */
  cursorPoint(): { x: number; y: number };
  /** The listing is still coming in. */
  isReading(): boolean;
  /** The cursor's entry's full path (a search result's own); null without one. */
  cursorPath(): string | null;
}

let active: ActivePane | null = null;
const byTab = new Map<number, ActivePane>();

export function setActivePane(pane: ActivePane | null): void {
  active = pane;
}

export function activePane(): ActivePane | null {
  return active;
}

/**
 * Every mounted pane by its tab, so the frame can reach one that isn't the source
 * ("Show this folder in the other pane"). Returns the function that unregisters it.
 */
export function registerPane(tab: number, pane: ActivePane): () => void {
  byTab.set(tab, pane);
  return () => {
    if (byTab.get(tab) === pane) byTab.delete(tab);
  };
}

export function paneOfTab(tab: number): ActivePane | undefined {
  return byTab.get(tab);
}

/** Every mounted pane, in no particular order. */
export function mountedPanes(): ActivePane[] {
  return [...byTab.values()];
}

/**
 * Forwards to whichever pane is active, so the navigation commands can be registered
 * at start-up, before any pane exists.
 */
export const paneControls: PaneControls = {
  moveCursor: (by) => active?.moveCursor(by),
  open: () => active?.open(),
  back: () => active?.back(),
  forward: () => active?.forward(),
  up: () => active?.up(),
  refresh: () => active?.refresh(),
  editPath: () => active?.editPath(),
  openElsewhere: (where) => active?.openElsewhere(where),
};

/** The same, for the sort and zoom commands; no pane means no sort and no zoom. */
export const paneViewControls: PaneViewControls = {
  sort: () => active?.sort() ?? null,
  setSort: (sort) => active?.setSort(sort),
  zoom: () => active?.zoom() ?? null,
  setZoom: (zoom) => active?.setZoom(zoom),
};

/** The same, for the column commands. */
export const columnsControls: ColumnsControls = {
  columns: () => active?.columns() ?? null,
  setColumns: (columns) => active?.setColumns(columns),
  isPc: () => active?.isPc() ?? false,
  fit: (column) => active?.fit(column),
  focusHeader: () => active?.focusHeader(),
};

/** The same, for the preview commands. */
export const previewControls: PreviewControls = {
  isShown: () => active?.previewShown() ?? false,
  toggle: () => active?.togglePreview(),
  zoom: (way) => active?.zoomPreview(way),
  fit: () => active?.zoomPreview("fit"),
  actualSize: () => active?.zoomPreview("actual"),
  reload: () => active?.reloadPreview(),
};

/** The same, for the group commands. */
export const groupControls: GroupControls = {
  group: () => active?.group() ?? null,
  setGroup: (by) => active?.setGroup(by),
  columns: () => active?.columns() ?? null,
};

/** The same, for the view commands. */
export const viewPaneControls: ViewPaneControls = {
  view: () => active?.view() ?? null,
  setView: (view) => active?.setView(view),
  zoom: () => active?.zoom() ?? null,
  setZoom: (zoom) => active?.setZoom(zoom),
  keepZoom: () => active?.keepZoom() ?? null,
  setKeepZoom: (on) => active?.setKeepZoom(on),
  openMenu: (area) => active?.openMenu(area),
};

/** The same, for the selecting keys. */
export const selectControls: SelectControls = {
  moveSelecting: (by, how) => active?.moveSelecting(by, how),
  toggle: () => active?.toggle(),
  all: () => active?.all(),
  none: () => active?.none(),
  invert: () => active?.invert(),
};
