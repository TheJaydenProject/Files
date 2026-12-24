import { Channel } from "@tauri-apps/api/core";
import { useCallback, useEffect, useReducer, useRef, useState } from "react";
import {
  commands,
  type ListingDelta_Serialize,
  type PaneView_Serialize,
  type Row_Serialize,
} from "../../bindings";
import { ListingCache } from "./listing-cache";

export interface PaneState {
  address: string;
  delta: ListingDelta_Serialize | null;
  cursor: number;
  filter: string;
  error: string | null;
  editingPath: boolean;
}

export type PaneAction =
  | { type: "opened"; view: PaneView_Serialize }
  | { type: "delta"; delta: ListingDelta_Serialize }
  | { type: "cursor"; to: number }
  | { type: "move"; by: number }
  | { type: "filter"; text: string }
  | { type: "editPath"; on: boolean }
  | { type: "failed"; message: string };

export function initialPane(address: string): PaneState {
  return {
    address,
    delta: null,
    cursor: 0,
    filter: "",
    error: null,
    editingPath: false,
  };
}

function clampCursor(cursor: number, rowsInView: number): number {
  return Math.min(Math.max(0, cursor), Math.max(0, rowsInView - 1));
}

export function paneReducer(s: PaneState, a: PaneAction): PaneState {
  switch (a.type) {
    case "opened": {
      const next = {
        ...s,
        address: a.view.address,
        filter: "",
        editingPath: false,
      };
      // The new listing's deltas can beat this answer; one that belongs to it stays.
      if (s.delta !== null && s.delta.version >= a.view.version) return next;
      return { ...next, delta: null, cursor: 0, error: null };
    }
    case "delta":
      return {
        ...s,
        delta: a.delta,
        cursor: clampCursor(a.delta.selectRow ?? s.cursor, a.delta.rowsInView),
        error: a.delta.error?.message ?? null,
      };
    case "cursor":
      return { ...s, cursor: clampCursor(a.to, s.delta?.rowsInView ?? 0) };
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
    case "failed":
      return { ...s, error: a.message, editingPath: false };
  }
}

/**
 * One pane tab: its state, the rows fetched so far, and the calls that change it. Rust
 * owns the listing; this keeps only counts and the windows of rows asked for.
 */
export function usePane(tab: number, startAddress: string | null) {
  const [state, dispatch] = useReducer(
    paneReducer,
    initialPane(startAddress ?? ""),
  );
  const cache = useRef(new ListingCache());
  // Windows land in the mutable cache; bumping this re-renders the rows.
  const [, setWindowsSeen] = useState(0);
  const inFlight = useRef(new Set<string>());

  const show = useCallback((view: PaneView_Serialize) => {
    dispatch({ type: "opened", view });
  }, []);

  const fail = useCallback((message: string) => {
    dispatch({ type: "failed", message });
  }, []);

  /** Lists `address` in this tab; also how a typed path is opened. */
  const open = useCallback(
    async (address: string) => {
      const channel = new Channel<ListingDelta_Serialize>();
      channel.onmessage = (delta) => {
        cache.current.reset(delta.version);
        dispatch({ type: "delta", delta });
      };
      performance.clearMarks();
      performance.mark("listing:open");
      const result = await commands.listingOpen({ tab, address }, channel);
      if (result.status === "ok") show(result.data);
      else fail(result.error.message);
    },
    [tab, show, fail],
  );

  useEffect(() => {
    if (startAddress !== null) void open(startAddress);
  }, [startAddress, open]);

  /** Asks Rust for rows of the current version; a stale answer is dropped. */
  const fetchRows = useCallback(
    async (firstRow: number, count: number) => {
      const key = `${cache.current.version}:${firstRow}:${count}`;
      if (inFlight.current.has(key)) return;
      inFlight.current.add(key);
      const result = await commands.listingWindow({ tab, firstRow, count });
      inFlight.current.delete(key);
      if (result.status === "ok" && cache.current.accept(result.data)) {
        setWindowsSeen((n) => n + 1);
      }
    },
    [tab],
  );

  const rowAt = (index: number): Row_Serialize | undefined =>
    cache.current.row(index);

  return { state, dispatch, rowAt, open, fetchRows, show, fail };
}
