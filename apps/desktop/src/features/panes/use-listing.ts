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
  type ListingDelta_Serialize,
  type PaneView_Serialize,
  type SortSpec,
} from "../../bindings";
import { ListingCache } from "./listing-cache";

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
}

export type PaneAction =
  | { type: "opened"; view: PaneView_Serialize }
  | { type: "delta"; delta: ListingDelta_Serialize }
  | { type: "cursor"; to: number }
  /** After a change on disk: the cursor's entry, at row `from` before, is at `row` now. */
  | { type: "follow"; from: number; row: number }
  | { type: "move"; by: number }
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
  };
}

function markOnce(name: string): void {
  if (performance.getEntriesByName(name).length === 0) performance.mark(name);
}

function clampCursor(cursor: number, rowsInView: number): number {
  return Math.min(Math.max(0, cursor), Math.max(0, rowsInView - 1));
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
      return {
        ...s,
        generation: d.generation,
        delta: d,
        cursor: clampCursor(wanted, d.rowsInView),
        error: d.error?.message ?? null,
      };
    }
    case "cursor":
      return { ...s, cursor: clampCursor(a.to, s.delta?.rowsInView ?? 0) };
    // A cursor moved meanwhile (a key, a click) is where its owner put it.
    case "follow":
      return s.cursor === a.from
        ? { ...s, cursor: clampCursor(a.row, s.delta?.rowsInView ?? 0) }
        : s;
    // Relative to the cursor as it is now, so fast repeated keys never miss a step.
    case "move":
      return {
        ...s,
        cursor: clampCursor(s.cursor + a.by, s.delta?.rowsInView ?? 0),
      };
    case "filter":
      return { ...s, filter: a.text, cursor: 0 };
    case "editPath":
      return { ...s, editingPath: a.on };
  }
}

/**
 * One pane tab: its state, the rows fetched so far, and the calls that change it. Rust
 * owns the listing; this keeps only counts and the windows of rows asked for. `sortRef`
 * holds the tab's sort, which every open sends so the first rows come sorted.
 */
export function usePane(
  tab: number,
  startAddress: string | null,
  sortRef: RefObject<SortSpec>,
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
        { tab, address, sort: sortRef.current },
        channel,
      );
      if (result.status === "error") return result.error.message;
      show(result.data);
      return null;
    },
    [tab, cache, show, sortRef],
  );

  /** Asks Rust for rows of the current version; a stale answer is dropped. */
  const fetchRows = useCallback(
    async (firstRow: number, count: number) => {
      const key = `${cache.version}:${firstRow}:${count}`;
      if (inFlight.current.has(key)) return;
      inFlight.current.add(key);
      const follow = followRef.current;
      const result = await commands.listingWindow({
        tab,
        firstRow,
        count,
        follow: follow?.id ?? null,
      });
      inFlight.current.delete(key);
      if (result.status === "ok" && cache.accept(result.data)) {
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
    [tab, cache],
  );

  return {
    state,
    dispatch,
    rowAt: rows.row,
    isFresh: rows.isFresh,
    open,
    fetchRows,
    show,
  };
}
