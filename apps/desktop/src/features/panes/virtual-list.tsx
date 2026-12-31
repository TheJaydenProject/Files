import {
  type CSSProperties,
  type KeyboardEvent,
  type ReactNode,
  useEffect,
  useRef,
  useState,
} from "react";
import type { Row_Serialize, SortField, SortSpec } from "../../bindings";
import { useNow } from "../../lib/use-now";
import { type ColumnDef, gridTemplate, sortFieldOf } from "./columns";
import { DetailsRow, type Renaming } from "./details-row";
import type { ThumbSource } from "./views/picture";
import { computeWindow, rowsToRender } from "./virtual-window";

const OVERSCAN = 10;

/** A column title that sorts by its column; the sort commands are the keyboard's way. */
function ColumnHeader({
  className,
  column,
  field,
  sort,
  onSort,
  children,
}: {
  className?: string;
  /** Part II's id, for the header menu's Size column to fit. */
  column: string;
  field: SortField;
  sort: SortSpec;
  onSort(field: SortField): void;
  children: ReactNode;
}) {
  const isSorted = sort.field === field;
  const direction = sort.descending ? "descending" : "ascending";
  return (
    // biome-ignore lint/a11y/useFocusableInteractive: focus stays on the grid; the button inside takes the click.
    // biome-ignore lint/a11y/useSemanticElements: a virtualised div grid; see DetailsRow.
    <span
      role="columnheader"
      className={className}
      data-column={column}
      aria-sort={isSorted ? direction : "none"}
    >
      <button
        type="button"
        className="pane-column-button"
        tabIndex={-1}
        onMouseDown={(e) => e.preventDefault()}
        onClick={() => onSort(field)}
      >
        {children}
        {isSorted && (
          <span className="pane-sort-arrow" aria-hidden="true">
            {sort.descending ? "▾" : "▴"}
          </span>
        )}
      </button>
    </span>
  );
}

/** A column title that doesn't sort: attributes, path, dimensions, This PC's drive columns. */
function PlainHeader({
  className,
  column,
  children,
}: {
  className?: string;
  column: string;
  children: ReactNode;
}) {
  return (
    // biome-ignore lint/a11y/useFocusableInteractive: focus stays on the grid; these columns don't sort.
    // biome-ignore lint/a11y/useSemanticElements: a virtualised div grid; see DetailsRow.
    <span role="columnheader" className={className} data-column={column}>
      {children}
    </span>
  );
}

/** Right-aligned titles over right-aligned cells (sizes). */
function headerClass(column: ColumnDef): string | undefined {
  return column.kind === "amount" ? "pane-size" : undefined;
}

/**
 * Keys on a column title reached with "Go to the column header": Left and Right move
 * between the titles that sort, Esc or Down go back to the list. Enter and Space click
 * the title; they stop here, so the list's Enter doesn't open a row instead.
 */
function onHeaderKey(
  e: KeyboardEvent<HTMLDivElement>,
  grid: HTMLElement | null,
) {
  const titles = [
    ...e.currentTarget.querySelectorAll<HTMLButtonElement>(
      ".pane-column-button",
    ),
  ];
  const at = titles.indexOf(document.activeElement as HTMLButtonElement);
  if (at < 0) return;
  switch (e.key) {
    case "ArrowLeft":
    case "ArrowRight": {
      const by = e.key === "ArrowRight" ? 1 : -1;
      titles[(at + by + titles.length) % titles.length]?.focus();
      e.preventDefault();
      break;
    }
    case "Escape":
    case "ArrowDown":
      grid?.focus({ preventScroll: true });
      e.preventDefault();
      break;
    case "Enter":
    case " ":
      break;
    default:
      return;
  }
  e.stopPropagation();
}

interface VirtualListProps {
  rows: number;
  cursor: number;
  /** The listing shown; a new one scrolls to the cursor and may take focus. */
  generation: number | null;
  rowAt(index: number): Row_Serialize | undefined;
  /** False for a row kept on screen from before a change, which is asked for again. */
  isFresh(index: number): boolean;
  fetchRows(firstRow: number, count: number): void;
  /** Nothing chosen: the cursor's row is the selection, painted as such. */
  isFollowing: boolean;
  /** A row was clicked: plainly, with Shift (extend) or with Ctrl (toggle). */
  onPick(index: number, how: "plain" | "extend" | "toggle"): void;
  /** Rows were dragged out of the list: Windows' drag of what is selected starts. */
  onDragOut(): void;
  onOpen(index: number): void;
  /** How many rows PageUp and PageDown move: one screen less a row of overlap. */
  onPageRows(rows: number): void;
  sort: SortSpec;
  /** The folder listed, for the rows' icons. */
  folder: string;
  /** The columns after the name, in their places (This PC's drive columns there). */
  columns: readonly ColumnDef[];
  /** Columns sized to fit, by id; the rest keep Part II's widths. */
  widths: Readonly<Record<string, number>>;
  /** A column title was clicked. */
  onSort(field: SortField): void;
  /** The column titles were right-clicked, on `column` (null: between titles). */
  onHeaderMenu(column: string | null, x: number, y: number): void;
  /** The list was right-clicked outside its rows: the pane menu opens at (x, y). */
  onPaneMenu(x: number, y: number): void;
  /** Row `index` was right-clicked: its menu opens at (x, y). */
  onRowMenu(index: number, x: number, y: number): void;
  /** The pane's zoom in percent: text grows with it. */
  zoom: number;
  /** A row's height and its picture's size in CSS pixels, from the view and zoom. */
  rowHeight: number;
  iconCss: number;
  /** Details + Thumbnails: where the rows' thumbnails come from; null in Details. */
  thumbs: ThumbSource | null;
  /** The row whose name is being edited (F2), if any. */
  renaming: Renaming | null;
  /** The edit ended: the name typed, or null when it was given up. */
  onRenameDone(text: string | null): void;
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
  isFresh,
  fetchRows,
  isFollowing,
  onPick,
  onDragOut,
  onOpen,
  onPageRows,
  sort,
  folder,
  columns,
  widths,
  onSort,
  onHeaderMenu,
  onPaneMenu,
  onRowMenu,
  renaming,
  onRenameDone,
  zoom,
  rowHeight,
  iconCss,
  thumbs,
}: VirtualListProps) {
  const iconSize = Math.round(iconCss * window.devicePixelRatio);
  const gridRef = useRef<HTMLDivElement>(null);
  const listRef = useRef<HTMLDivElement>(null);
  const nowMs = useNow();
  const [scrollTop, setScrollTop] = useState(0);
  // The main button's press on a row, until it is released or becomes a drag. A plain
  // press on a chosen row picks it only on release, so the chosen rows can be dragged
  // together, as in Explorer.
  const press = useRef<{
    x: number;
    y: number;
    index: number;
    isDeferred: boolean;
  } | null>(null);
  const [height, setHeight] = useState(0);

  useEffect(() => {
    const list = listRef.current;
    if (list === null) return;
    const observer = new ResizeObserver(() => setHeight(list.clientHeight));
    observer.observe(list);
    return () => observer.disconnect();
  }, []);

  useEffect(() => {
    onPageRows(Math.max(1, Math.floor(height / rowHeight) - 1));
  }, [height, rowHeight, onPageRows]);

  const { first, count } = computeWindow(
    scrollTop,
    height,
    rowHeight,
    rows,
    OVERSCAN,
  );

  // After every render: one request covers the window and one window either side.
  useEffect(() => {
    if (count === 0) return;
    const start = Math.max(0, first - count);
    const end = Math.min(rows, first + 2 * count);
    for (let i = start; i < end; i++) {
      if (!isFresh(i)) {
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
    const top = cursor * rowHeight;
    if (top < list.scrollTop) list.scrollTop = top;
    else if (top + rowHeight > list.scrollTop + list.clientHeight) {
      list.scrollTop = top + rowHeight - list.clientHeight;
    }
  }, [cursor, generation, rowHeight]);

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
      aria-multiselectable="true"
      aria-activedescendant={rows > 0 ? `pane-row-${cursor}` : undefined}
      tabIndex={0}
      data-view="details"
      style={
        { "--pane-columns": gridTemplate(columns, widths) } as CSSProperties
      }
    >
      {/* biome-ignore lint/a11y/useFocusableInteractive: focus stays on the grid. */}
      {/* biome-ignore lint/a11y/useSemanticElements: a virtualised div grid; see DetailsRow. */}
      <div
        className="pane-columns"
        role="row"
        aria-rowindex={1}
        onContextMenu={(e) => {
          e.preventDefault();
          const title = (e.target as HTMLElement).closest<HTMLElement>(
            "[data-column]",
          );
          onHeaderMenu(title?.dataset.column ?? null, e.clientX, e.clientY);
        }}
        onKeyDown={(e) => onHeaderKey(e, gridRef.current)}
      >
        <ColumnHeader column="name" field="name" sort={sort} onSort={onSort}>
          Name
        </ColumnHeader>
        {columns.map((column) => {
          const field = sortFieldOf(column.id);
          return field === null ? (
            <PlainHeader
              key={column.id}
              column={column.id}
              className={headerClass(column)}
            >
              {column.title}
            </PlainHeader>
          ) : (
            <ColumnHeader
              key={column.id}
              column={column.id}
              className={headerClass(column)}
              field={field}
              sort={sort}
              onSort={onSort}
            >
              {column.title}
            </ColumnHeader>
          );
        })}
      </div>
      {/* biome-ignore lint/a11y/useSemanticElements: the scrolling body of a virtualised div grid. */}
      <div
        ref={listRef}
        className="pane-list"
        role="rowgroup"
        onScroll={(e) => setScrollTop(e.currentTarget.scrollTop)}
        onMouseMove={(e) => {
          const pressed = press.current;
          if (pressed === null) return;
          if ((e.buttons & 1) === 0) {
            press.current = null;
            return;
          }
          // A few pixels with the button down is a drag, not a shaky click.
          if (Math.hypot(e.clientX - pressed.x, e.clientY - pressed.y) < 4)
            return;
          press.current = null;
          onDragOut();
        }}
        onMouseUp={() => {
          const pressed = press.current;
          press.current = null;
          if (pressed?.isDeferred) onPick(pressed.index, "plain");
        }}
        // A right-click on a row opens the row's menu; anywhere else, the pane's.
        onContextMenu={(e) => {
          e.preventDefault();
          const row = (e.target as HTMLElement).closest<HTMLElement>(
            ".pane-row",
          );
          const index = Number(row?.id.replace("pane-row-", ""));
          if (row !== null && Number.isInteger(index)) {
            onRowMenu(index, e.clientX, e.clientY);
          } else {
            onPaneMenu(e.clientX, e.clientY);
          }
        }}
      >
        <div
          className="pane-list-space"
          style={
            {
              height: rows * rowHeight,
              "--pane-zoom": zoom / 100,
              "--pane-icon": `${iconCss}px`,
            } as CSSProperties
          }
        >
          {rowsToRender(first, count, cursor, rows).map((i) => (
            <DetailsRow
              key={i}
              index={i}
              row={rowAt(i)}
              isCursor={i === cursor}
              isSelected={
                isFollowing ? i === cursor : rowAt(i)?.selected === true
              }
              nowMs={nowMs}
              folder={folder}
              iconSize={iconSize}
              rowHeight={rowHeight}
              thumbs={thumbs}
              pictureSize={iconCss}
              columns={columns}
              onPress={(index, how, x, y) => {
                const isChosenRow =
                  !isFollowing && rowAt(index)?.selected === true;
                const isDeferred = how === "plain" && isChosenRow;
                press.current = { x, y, index, isDeferred };
                if (!isDeferred) onPick(index, how);
              }}
              onOpen={onOpen}
              renaming={renaming?.index === i ? renaming : null}
              onRenameDone={onRenameDone}
            />
          ))}
        </div>
      </div>
    </div>
  );
}
