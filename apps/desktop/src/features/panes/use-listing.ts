import { Channel } from "@tauri-apps/api/core";
import {
  type RefObject,
  useCallback,
  useEffect,
  useReducer,
  useRef,
  useState,
} from "react";
import {
  commands,
  type GroupSpec,
  type ListingDelta_Serialize,
  type PaneView_Serialize,
  type SelectChange_Deserialize,
  type SortSpec,
} from "../../bindings";
import { ListingCache } from "./listing-cache";
import {
  FOLLOWING,
  type SelectAction,
  type Selecting,
  selectionReducer,
} from "./selection-model";

export interface PaneState {
  address: string;
  /** The listing shown, as Rust names it in every delta; null before the first. */
  generation: number | null;
  delta: ListingDelta_Serialize | null;
  cursor: number;
  filter: string;
  error: string | null;
  editingPath: boolean;
  /** Whether Back, Forward and Up have somewhere to go, as Rust's last view said. */
  canBack: boolean;
  canForward: boolean;
  canUp: boolean;
  /** The window's part of the selection; Rust keeps the rows chosen (DESIGN D-13). */
  selecting: Selecting;
  /** Selection changes for Rust not sent yet, oldest first. */
  asks: SelectChange_Deserialize[];
}

export type PaneAction =
  | { type: "opened"; view: PaneView_Serialize }
  | { type: "delta"; delta: ListingDelta_Serialize }
  /**
   * The cursor to row `to`: plainly, extending the selection to it (Shift), keeping the
   * selection (Ctrl), or putting that row in or out of it (Ctrl+click).
   */
  | { type: "cursor"; to: number; how?: "plain" | "extend" | "keep" | "toggle" }
  /** After a change on disk: the cursor's entry, at row `from` before, is at `row` now. */
  | { type: "follow"; from: number; row: number }
  | { type: "move"; by: number; how?: "plain" | "extend" | "keep" }
  /** Space (the cursor's row in or out), Ctrl+A, Ctrl+D, Ctrl+Shift+I. */
  | { type: "select"; what: "toggle" | "all" | "clear" | "invert" }
  /** "Select the marked files": exactly the rows with these names. */
  | { type: "selectNames"; names: string[] }
  /** The first `count` asks went to Rust. */
  | { type: "flushed"; count: number }
  | { type: "filter"; text: string }
  | { type: "editPath"; on: boolean };

export function initialPane(address: string): PaneState {
  return {
    address,
    generation: null,
    delta: null,
    cursor: 0,
    filter: "",
    error: null,
    editingPath: false,
    canBack: false,
    canForward: false,
    canUp: false,
    selecting: FOLLOWING,
    asks: [],
  };
}

function markOnce(name: string): void {
  if (performance.getEntriesByName(name).length === 0) performance.mark(name);
}

function clampCursor(cursor: number, rowsInView: number): number {
  return Math.min(Math.max(0, cursor), Math.max(0, rowsInView - 1));
}

/** The cursor at `cursor`, the selection after `action`, and its ask queued for Rust. */
function selecting(
  s: PaneState,
  cursor: number,
  action: SelectAction,
): PaneState {
  const { next, ask } = selectionReducer(s.selecting, action);
  return {
    ...s,
    cursor,
    selecting: next,
    asks: ask === null ? s.asks : [...s.asks, ask],
  };
}

export function paneReducer(s: PaneState, a: PaneAction): PaneState {
  switch (a.type) {
    // The listing itself arrives in deltas, which name their generation; a view only
    // says where the pane is and which filter Rust applies (final review I-1, I-2).
    case "opened":
      return {
        ...s,
        address: a.view.address,
        filter: a.view.filter,
        editingPath: false,
        canBack: a.view.canBack,
        canForward: a.view.canForward,
        canUp: a.view.canUp,
      };
    case "delta": {
      const d = a.delta;
      // A folder left behind may still have updates on the way; they are dropped.
      if (s.generation !== null && d.generation < s.generation) return s;
      // A new listing starts at the top, or at the row Rust picked: the folder you came
      // from after Up, or the row F5 kept.
      const isNewListing = d.generation !== s.generation;
      const wanted = d.selectRow ?? (isNewListing ? 0 : s.cursor);
      const cursor = clampCursor(wanted, d.rowsInView);
      return {
        ...s,
        generation: d.generation,
        delta: d,
        cursor,
        error: d.error?.message ?? null,
        // A new listing starts with the cursor's row as its selection; asks not yet
        // sent named rows of the old one.
        ...(isNewListing && {
          selecting: selectionReducer(s.selecting, { type: "reset", cursor })
            .next,
          asks: [],
        }),
      };
    }
    case "cursor": {
      const to = clampCursor(a.to, s.delta?.rowsInView ?? 0);
      return a.how === "toggle"
        ? selecting(s, to, { type: "toggle", row: to, cursor: s.cursor })
        : selecting(s, to, {
            type: "move",
            how: a.how ?? "plain",
            from: s.cursor,
            to,
          });
    }
    // A cursor moved meanwhile (a key, a click) is where its owner put it.
    case "follow":
      return s.cursor === a.from
        ? { ...s, cursor: clampCursor(a.row, s.delta?.rowsInView ?? 0) }
        : s;
    // Relative to the cursor as it is now, so fast repeated keys never miss a step.
    case "move": {
      const to = clampCursor(s.cursor + a.by, s.delta?.rowsInView ?? 0);
      return selecting(s, to, {
        type: "move",
        how: a.how ?? "plain",
        from: s.cursor,
        to,
      });
    }
    case "select":
      switch (a.what) {
        case "toggle":
          return selecting(s, s.cursor, {
            type: "toggle",
            row: s.cursor,
            cursor: s.cursor,
          });
        case "invert":
          return selecting(s, s.cursor, { type: "invert", cursor: s.cursor });
        default:
          return selecting(s, s.cursor, { type: a.what });
      }
    // No names: the selection follows the cursor again, as after a plain move.
    case "selectNames":
      return {
        ...s,
        selecting: { ...s.selecting, isChosen: a.names.length > 0 },
        asks: [
          ...s.asks,
          a.names.length > 0
            ? { kind: "names", names: a.names }
            : { kind: "followCursor" },
        ],
      };
    case "flushed":
      return { ...s, asks: s.asks.slice(a.count) };
    // The rows renumber: a later Shift range starts from the top.
    case "filter":
      return {
        ...s,
        filter: a.text,
        cursor: 0,
        selecting: { ...s.selecting, anchor: 0 },
      };
    case "editPath":
      return { ...s, editingPath: a.on };
  }
}

/**
 * One pane tab: its state, the rows fetched so far, and the calls that change it. Rust
 * owns the listing; this keeps only counts and the windows of rows asked for. `sortRef`
 * holds the tab's sort, which every open sends so the first rows come sorted;
 * `columnsRef` the columns whose cells each window asks for.
 */
export function usePane(
  tab: number,
  startAddress: string | null,
  sortRef: RefObject<SortSpec>,
  columnsRef: RefObject<readonly string[]>,
  groupRef: RefObject<GroupSpec>,
) {
  const [state, dispatch] = useReducer(
    paneReducer,
    initialPane(startAddress ?? ""),
  );
  const [cache] = useState(() => new ListingCache());
  // A new object whenever the cached rows change, so the list re-renders with them.
  const [rows, setRows] = useState(() => cache.view());
  const inFlight = useRef(new Set<string>());
  // True from an open until its listing's first delta: until then the state still
  // holds the previous folder, which must not set the new folder's marks.
  const isAwaitingListing = useRef(false);
  // The listing of the latest delta, and the cursor as last rendered, for the channel.
  const generationRef = useRef<number | null>(null);
  const cursorRef = useRef(0);
  useEffect(() => {
    cursorRef.current = state.cursor;
  });
  // After a change on disk: the entry the cursor was on, until a window says where it
  // is now (final review I-4).
  const followRef = useRef<{ id: number; from: number } | null>(null);

  // Selection changes reach Rust one after another, in the order the keys came: two
  // commands sent at once may run in either order.
  const sending = useRef(Promise.resolve());
  useEffect(() => {
    const asks = state.asks;
    if (asks.length === 0) return;
    dispatch({ type: "flushed", count: asks.length });
    for (const change of asks) {
      // A tab closed meanwhile has no selection left to change: its error says no more.
      sending.current = sending.current.then(async () => {
        try {
          await commands.listingSelect({ tab, change });
        } catch (e) {
          console.error("A selection change didn't reach Rust:", e);
        }
      });
    }
  }, [state.asks, tab]);
  const whenSelected = useCallback(() => sending.current, []);

  // Marks for the design-proving test (DESIGN 16): listing:open is set by `open`.
  useEffect(() => {
    if (isAwaitingListing.current) return;
    const rowsInView = state.delta?.rowsInView ?? 0;
    if (rowsInView > 0 && rows.row(0) !== undefined) {
      markOnce("listing:first-rows");
    }
    if (
      state.delta?.done &&
      (rowsInView === 0 || rows.row(state.cursor) !== undefined)
    ) {
      markOnce("listing:sorted");
    }
  });

  const show = useCallback((view: PaneView_Serialize) => {
    dispatch({ type: "opened", view });
  }, []);

  /** Lists `address` in this tab. Resolves to Rust's message when it can't. */
  const open = useCallback(
    async (address: string): Promise<string | null> => {
      const channel = new Channel<ListingDelta_Serialize>();
      // Each open has its own channel, so its first message is the new listing's.
      channel.onmessage = (delta) => {
        isAwaitingListing.current = false;
        const isSameListing = delta.generation === generationRef.current;
        if (delta.live && isSameListing) {
          const id = cache.row(cursorRef.current)?.id;
          if (id !== undefined) {
            followRef.current = { id, from: cursorRef.current };
          }
        }
        if (cache.reset(delta.version, isSameListing)) setRows(cache.view());
        if (
          generationRef.current === null ||
          delta.generation >= generationRef.current
        ) {
          generationRef.current = delta.generation;
        }
        dispatch({ type: "delta", delta });
      };
      isAwaitingListing.current = true;
      performance.clearMarks();
      performance.mark("listing:open");
      const result = await commands.listingOpen(
        { tab, address, sort: sortRef.current, group: groupRef.current },
        channel,
      );
      if (result.status === "error") return result.error.message;
      show(result.data);
      return null;
    },
    [tab, cache, show, sortRef, groupRef],
  );

  /**
   * Asks Rust for rows of the current version, with the cells of the columns shown; a
   * stale answer, or one for columns no longer shown, is dropped.
   */
  const fetchRows = useCallback(
    async (firstRow: number, count: number) => {
      const columns = [...(columnsRef.current ?? [])];
      const columnsKey = columns.join(",");
      const key = `${cache.version}:${firstRow}:${count}:${columnsKey}`;
      if (inFlight.current.has(key)) return;
      inFlight.current.add(key);
      const follow = followRef.current;
      const result = await commands.listingWindow({
        tab,
        firstRow,
        count,
        follow: follow?.id ?? null,
        columns,
      });
      inFlight.current.delete(key);
      const isCurrent = (columnsRef.current ?? []).join(",") === columnsKey;
      if (result.status === "ok" && isCurrent && cache.accept(result.data)) {
        setRows(cache.view());
      }
      // Gone or filtered out, the entry leaves the cursor on the row that took its place.
      if (
        result.status === "ok" &&
        follow !== null &&
        followRef.current === follow
      ) {
        followRef.current = null;
        const row = result.data.followRow;
        if (row !== null) dispatch({ type: "follow", from: follow.from, row });
      }
    },
    [tab, cache, columnsRef],
  );

  /** The columns changed: the rows on screen stay until they come again with their cells. */
  const restale = useCallback(() => {
    cache.stale();
    setRows(cache.view());
  }, [cache]);

  /**
   * Before a change that renumbers the rows (a grouping, a view with or without group
   * headers): the cursor stays on its entry, wherever the next window says it is now.
   */
  const followCursorEntry = useCallback(() => {
    const row = cache.row(cursorRef.current);
    if (row !== undefined && !row.group) {
      followRef.current = { id: row.id, from: cursorRef.current };
    }
  }, [cache]);

  return {
    state,
    dispatch,
    rowAt: rows.row,
    isFresh: rows.isFresh,
    open,
    fetchRows,
    restale,
    followCursorEntry,
    show,
    whenSelected,
  };
}
