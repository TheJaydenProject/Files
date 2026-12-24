import { useEffect, useRef, useState } from "react";
import {
  commands,
  type IpcError_Serialize,
  type PaneView_Serialize,
} from "../../bindings";
import { type ActivePane, setActivePane } from "./active-pane";
import { AddressBar } from "./address-bar";
import { applyFilterKey } from "./quick-filter";
import { StatusLine } from "./status-line";
import { usePane } from "./use-listing";
import { VirtualList } from "./virtual-list";
import "./pane.css";

type ViewResult =
  | { status: "ok"; data: PaneView_Serialize }
  | { status: "error"; error: IpcError_Serialize };

function markOnce(name: string): void {
  if (performance.getEntriesByName(name).length === 0) performance.mark(name);
}

/** One folder pane: address, details view and status line (DESIGN Part II). */
export function Pane({
  tab,
  startAddress,
}: {
  tab: number;
  startAddress: string | null;
}) {
  const pane = usePane(tab, startAddress);
  const { state, dispatch } = pane;
  const rows = state.delta?.rowsInView ?? 0;
  const [notice, setNotice] = useState<string | null>(null);
  const pageRows = useRef(20);
  const pendingFilter = useRef<string | null>(null);
  const { open } = pane;

  // The start folder opens here rather than in usePane, so a failure can show below.
  useEffect(() => {
    if (startAddress === null) return;
    void open(startAddress).then((message) => {
      if (message !== null) setNotice(message);
    });
  }, [startAddress, open]);

  // Marks for the design-proving test (DESIGN 16); usePane clears them on each open.
  useEffect(() => {
    if (rows > 0 && pane.rowAt(0) !== undefined) markOnce("listing:first-rows");
    if (
      state.delta?.done &&
      (rows === 0 || pane.rowAt(state.cursor) !== undefined)
    ) {
      markOnce("listing:sorted");
    }
  });

  const openRow = async (index: number) => {
    const row = pane.rowAt(index);
    if (row === undefined || state.generation === null) return;
    setNotice(null);
    // The row's listing goes along: Rust refuses an id from a listing it has replaced.
    const result = await commands.entryOpen({
      tab,
      entry: row.id,
      generation: state.generation,
    });
    if (result.status === "error") setNotice(result.error.message);
    else if (result.data.kind === "navigated") pane.show(result.data.view);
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

  const controls: ActivePane = {
    moveCursor: (by) => {
      switch (by) {
        case "home":
          return dispatch({ type: "cursor", to: 0 });
        case "end":
          return dispatch({ type: "cursor", to: rows - 1 });
        case "pageUp":
          return dispatch({ type: "move", by: -pageRows.current });
        case "pageDown":
          return dispatch({ type: "move", by: pageRows.current });
        default:
          return dispatch({ type: "move", by });
      }
    },
    open: () => void openRow(state.cursor),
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
    filterKey: (key) => {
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

  // Keys reach this pane through the active-pane holder, with the latest state.
  useEffect(() => {
    setActivePane(controls);
  });
  useEffect(() => () => setActivePane(null), []);

  return (
    <section className="pane" aria-label={state.address}>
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
      />
      {notice !== null && (
        <p className="pane-notice" role="status">
          {notice}
        </p>
      )}
      {state.error !== null ? (
        <p className="pane-error" role="alert">
          {state.error}
        </p>
      ) : (
        <VirtualList
          rows={rows}
          cursor={state.cursor}
          generation={state.generation}
          rowAt={pane.rowAt}
          fetchRows={(first, count) => void pane.fetchRows(first, count)}
          onPick={(index) => dispatch({ type: "cursor", to: index })}
          onOpen={(index) => void openRow(index)}
          onPageRows={(n) => {
            pageRows.current = n;
          }}
        />
      )}
      <StatusLine delta={state.delta} filter={state.filter} />
    </section>
  );
}
