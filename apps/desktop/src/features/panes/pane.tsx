import { useEffect, useState } from "react";
import { commands } from "../../bindings";
import { AddressBar } from "./address-bar";
import { StatusLine } from "./status-line";
import { usePane } from "./use-listing";
import { VirtualList } from "./virtual-list";
import "./pane.css";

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
    if (row === undefined) return;
    setNotice(null);
    const result = await commands.entryOpen({ tab, entry: row.id });
    if (result.status === "error") setNotice(result.error.message);
    else if (result.data.kind === "navigated") pane.show(result.data.view);
  };

  return (
    <section className="pane" aria-label={state.address}>
      <AddressBar
        address={state.address}
        isEditing={state.editingPath}
        onEdit={() => dispatch({ type: "editPath", on: true })}
        onSubmit={(text) => void pane.open(text)}
        onCancel={() => dispatch({ type: "editPath", on: false })}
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
          rowAt={pane.rowAt}
          fetchRows={(first, count) => void pane.fetchRows(first, count)}
          onPick={(index) => dispatch({ type: "cursor", to: index })}
          onOpen={(index) => void openRow(index)}
        />
      )}
      <StatusLine delta={state.delta} />
    </section>
  );
}
