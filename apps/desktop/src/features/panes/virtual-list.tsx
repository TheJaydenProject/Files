import { type ReactNode, useEffect, useRef, useState } from "react";
import type { Row_Serialize } from "../../bindings";
import { useNow } from "../../lib/use-now";
import { DetailsRow, ROW_HEIGHT } from "./details-row";
import { computeWindow } from "./virtual-window";

const OVERSCAN = 10;

function ColumnHeader({
  className,
  children,
}: {
  className?: string;
  children: ReactNode;
}) {
  return (
    // biome-ignore lint/a11y/useFocusableInteractive: focus stays on the grid; headers don't sort yet.
    // biome-ignore lint/a11y/useSemanticElements: a virtualised div grid; see DetailsRow.
    <span role="columnheader" className={className}>
      {children}
    </span>
  );
}

interface VirtualListProps {
  rows: number;
  cursor: number;
  /** The listing shown; a new one scrolls to the cursor and may take focus. */
  generation: number | null;
  rowAt(index: number): Row_Serialize | undefined;
  fetchRows(firstRow: number, count: number): void;
  onPick(index: number): void;
  onOpen(index: number): void;
  /** How many rows PageUp and PageDown move: one screen less a row of overlap. */
  onPageRows(rows: number): void;
}

/**
 * The details view: renders only the rows on screen (DESIGN D-13), asks Rust for the
 * rows it lacks plus one window ahead each way, and keeps the cursor row in view.
 */
export function VirtualList({
  rows,
  cursor,
  generation,
  rowAt,
  fetchRows,
  onPick,
  onOpen,
  onPageRows,
}: VirtualListProps) {
  const gridRef = useRef<HTMLDivElement>(null);
  const listRef = useRef<HTMLDivElement>(null);
  const nowMs = useNow();
  const [scrollTop, setScrollTop] = useState(0);
  const [height, setHeight] = useState(0);

  useEffect(() => {
    const list = listRef.current;
    if (list === null) return;
    const observer = new ResizeObserver(() => setHeight(list.clientHeight));
    observer.observe(list);
    return () => observer.disconnect();
  }, []);

  useEffect(() => {
    onPageRows(Math.max(1, Math.floor(height / ROW_HEIGHT) - 1));
  }, [height, onPageRows]);

  const { first, count } = computeWindow(
    scrollTop,
    height,
    ROW_HEIGHT,
    rows,
    OVERSCAN,
  );

  // After every render: one request covers the window and one window either side.
  useEffect(() => {
    if (count === 0) return;
    const start = Math.max(0, first - count);
    const end = Math.min(rows, first + 2 * count);
    for (let i = start; i < end; i++) {
      if (rowAt(i) === undefined) {
        fetchRows(start, end - start);
        return;
      }
    }
  });

  // Also on a new listing: the cursor may keep its number while the folder changes, and
  // a mouse-scrolled position must not carry over (final review M-5).
  useEffect(() => {
    const list = listRef.current;
    if (list === null || generation === null) return;
    const top = cursor * ROW_HEIGHT;
    if (top < list.scrollTop) list.scrollTop = top;
    else if (top + ROW_HEIGHT > list.scrollTop + list.clientHeight) {
      list.scrollTop = top + ROW_HEIGHT - list.clientHeight;
    }
  }, [cursor, generation]);

  // Screen readers announce the cursor row through aria-activedescendant only while the
  // grid has focus; give it focus when a listing opens and nothing else holds it
  // (final review M-12).
  useEffect(() => {
    const isFocusFree =
      document.activeElement === null ||
      document.activeElement === document.body;
    if (generation !== null && isFocusFree) {
      gridRef.current?.focus({ preventScroll: true });
    }
  }, [generation]);

  // ARIA grid pattern over divs (see DetailsRow for why not a <table>).
  return (
    // biome-ignore lint/a11y/useSemanticElements: a virtualised div grid; see DetailsRow.
    <div
      ref={gridRef}
      className="pane-grid"
      role="grid"
      aria-label="Files and folders"
      aria-rowcount={rows + 1}
      aria-activedescendant={rows > 0 ? `pane-row-${cursor}` : undefined}
      tabIndex={0}
    >
      {/* biome-ignore lint/a11y/useFocusableInteractive: focus stays on the grid. */}
      {/* biome-ignore lint/a11y/useSemanticElements: a virtualised div grid; see DetailsRow. */}
      <div className="pane-columns" role="row" aria-rowindex={1}>
        <ColumnHeader>Name</ColumnHeader>
        <ColumnHeader className="pane-size">Size</ColumnHeader>
        <ColumnHeader>Modified</ColumnHeader>
      </div>
      {/* biome-ignore lint/a11y/useSemanticElements: the scrolling body of a virtualised div grid. */}
      <div
        ref={listRef}
        className="pane-list"
        role="rowgroup"
        onScroll={(e) => setScrollTop(e.currentTarget.scrollTop)}
      >
        <div className="pane-list-space" style={{ height: rows * ROW_HEIGHT }}>
          {Array.from({ length: count }, (_, k) => first + k).map((i) => (
            <DetailsRow
              key={i}
              index={i}
              row={rowAt(i)}
              isCursor={i === cursor}
              nowMs={nowMs}
              onPick={onPick}
              onOpen={onOpen}
            />
          ))}
        </div>
      </div>
    </div>
  );
}
