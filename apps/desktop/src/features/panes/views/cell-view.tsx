import { type CSSProperties, useEffect, useRef, useState } from "react";
import type { Row_Serialize } from "../../../bindings";
import { formatSize } from "../../../lib/format-size";
import { CloudMark, cloudWords } from "../cloud-badge";
import { RenameBox, type Renaming } from "../details-row";
import { GitMark } from "../git-badge";
import { rowsToRender } from "../virtual-window";
import {
  cellPlace,
  cellsAcross,
  computeGridWindow,
  type GridShape,
} from "./grid-window";
import { Picture, type ThumbSource } from "./picture";
import type { ViewId, ViewLayout } from "./views";

/** Whole lines (rows, or List's columns) rendered past each edge of the screen. */
const OVERSCAN = 2;

/** Pictures this big (tiles, large icons and up) carry git's big circles. */
const BIG_BADGE_FROM = 48;

/** The grid as the arrow keys and PageUp/PageDown need it. */
export interface CellShape extends GridShape {
  /** How many cells a page moves: a screen of lines less one, times the cells across. */
  perPage: number;
}

interface CellViewProps {
  view: ViewId;
  layout: ViewLayout;
  rows: number;
  cursor: number;
  /** The listing shown; a new one scrolls to the cursor and may take focus. */
  generation: number | null;
  rowAt(index: number): Row_Serialize | undefined;
  isFresh(index: number): boolean;
  fetchRows(firstRow: number, count: number): void;
  /** Nothing chosen: the cursor's cell is the selection. */
  isFollowing: boolean;
  onPick(index: number, how: "plain" | "extend" | "toggle"): void;
  onDragOut(): void;
  onOpen(index: number): void;
  /** The grid changed shape (a resize, a new size): the arrows move by it. */
  onShape(shape: CellShape): void;
  folder: string;
  /** Where thumbnails come from; null until a listing is shown. */
  thumbs: ThumbSource | null;
  onPaneMenu(x: number, y: number): void;
  onRowMenu(index: number, x: number, y: number): void;
  renaming: Renaming | null;
  onRenameDone(text: string | null): void;
}

/** A cell's name and, for a cloud file, its mark beside it: the name clips with an
 * ellipsis, the mark stays in view (13A fix X30). */
export function TileName({
  name,
  git,
  cloud,
}: {
  name: string;
  git: Row_Serialize["git"];
  cloud: Row_Serialize["cloud"];
}) {
  return (
    <span className="pane-tile-line">
      <span className="pane-tile-name" data-git={git ?? undefined}>
        {name}
      </span>
      {cloud !== null && <CloudMark state={cloud} />}
    </span>
  );
}

/**
 * The icon views (DESIGN Part II): thumbnails, tiles, large and small icons in rows of
 * cells, and List in columns that scroll sideways. Only the cells on screen are rendered
 * (DESIGN D-13); rows come from Rust as the details view asks for them.
 */
export function CellView({
  view,
  layout,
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
  onShape,
  folder,
  thumbs,
  onPaneMenu,
  onRowMenu,
  renaming,
  onRenameDone,
}: CellViewProps) {
  const scrollRef = useRef<HTMLDivElement>(null);
  const [size, setSize] = useState({ width: 0, height: 0 });
  // The scroll along the lines: down for rows of cells, sideways for List.
  const [scroll, setScroll] = useState(0);
  // As in the details view: a plain press on a chosen cell picks it only on release,
  // so the chosen cells can be dragged together.
  const press = useRef<{
    x: number;
    y: number;
    index: number;
    isDeferred: boolean;
  } | null>(null);
  const { cell, flow } = layout;
  const isColumns = flow === "columns";
  const across = isColumns
    ? cellsAcross(size.height, cell.h)
    : cellsAcross(size.width, cell.w);
  const shape: GridShape = { across, flow };
  const lines = Math.ceil(rows / across);
  const viewport = isColumns ? size.width : size.height;
  const lineSize = isColumns ? cell.w : cell.h;
  const { first, count } = computeGridWindow(
    scroll,
    viewport,
    isColumns ? { w: cell.h, h: cell.w } : cell,
    across,
    rows,
    OVERSCAN,
  );
  const perPage = Math.max(1, Math.floor(viewport / lineSize) - 1) * across;

  useEffect(() => {
    const scroller = scrollRef.current;
    if (scroller === null) return;
    const observer = new ResizeObserver(() =>
      setSize({ width: scroller.clientWidth, height: scroller.clientHeight }),
    );
    observer.observe(scroller);
    return () => observer.disconnect();
  }, []);

  useEffect(() => {
    onShape({ across, flow, perPage });
  }, [across, flow, perPage, onShape]);

  // After every render: one request covers the cells shown and as many either side.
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

  // The cursor's cell stays on screen, also when a new listing keeps its number.
  useEffect(() => {
    const scroller = scrollRef.current;
    if (scroller === null || generation === null) return;
    const start = cellPlace(cursor, { across, flow }).line * lineSize;
    const end = start + lineSize;
    if (isColumns) {
      if (start < scroller.scrollLeft) scroller.scrollLeft = start;
      else if (end > scroller.scrollLeft + scroller.clientWidth) {
        scroller.scrollLeft = end - scroller.clientWidth;
      }
    } else if (start < scroller.scrollTop) scroller.scrollTop = start;
    else if (end > scroller.scrollTop + scroller.clientHeight) {
      scroller.scrollTop = end - scroller.clientHeight;
    }
  }, [cursor, generation, lineSize, across, flow, isColumns]);

  // As the details view: a new listing takes the focus when nothing else holds it, so
  // screen readers announce the cursor's cell.
  useEffect(() => {
    const isFocusFree =
      document.activeElement === null ||
      document.activeElement === document.body;
    if (generation !== null && isFocusFree) {
      scrollRef.current?.focus({ preventScroll: true });
    }
  }, [generation]);

  const space: CSSProperties = isColumns
    ? { width: lines * cell.w, height: across * cell.h }
    : { width: across * cell.w, height: lines * cell.h };

  return (
    <div
      ref={scrollRef}
      className="pane-grid pane-cells"
      data-view={view}
      data-flow={flow}
      role="listbox"
      aria-label="Files and folders"
      aria-multiselectable="true"
      aria-activedescendant={rows > 0 ? `pane-row-${cursor}` : undefined}
      tabIndex={0}
      onScroll={(e) =>
        setScroll(
          isColumns ? e.currentTarget.scrollLeft : e.currentTarget.scrollTop,
        )
      }
      // List scrolls sideways; the wheel turns it, as in Explorer.
      onWheel={(e) => {
        if (isColumns && e.deltaX === 0 && e.deltaY !== 0) {
          e.currentTarget.scrollLeft += e.deltaY;
        }
      }}
      onMouseMove={(e) => {
        const pressed = press.current;
        if (pressed === null) return;
        if ((e.buttons & 1) === 0) {
          press.current = null;
          return;
        }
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
      onContextMenu={(e) => {
        e.preventDefault();
        const tile = (e.target as HTMLElement).closest<HTMLElement>(
          ".pane-tile",
        );
        const index = Number(tile?.id.replace("pane-row-", ""));
        if (tile !== null && Number.isInteger(index)) {
          onRowMenu(index, e.clientX, e.clientY);
        } else {
          onPaneMenu(e.clientX, e.clientY);
        }
      }}
    >
      <div
        className="pane-cells-space"
        style={{ ...space, "--pane-icon": `${layout.icon}px` } as CSSProperties}
      >
        {/* The cursor's cell too, wherever it is: aria-activedescendant names it
            (review W10, as in the details view). */}
        {rowsToRender(first, count, cursor, rows).map((i) => {
          const { line, at } = cellPlace(i, shape);
          const row = rowAt(i);
          return (
            <Tile
              key={i}
              index={i}
              row={row}
              view={view}
              layout={layout}
              left={isColumns ? line * cell.w : at * cell.w}
              top={isColumns ? at * cell.h : line * cell.h}
              isCursor={i === cursor}
              isSelected={isFollowing ? i === cursor : row?.selected === true}
              folder={folder}
              thumbs={thumbs}
              onPress={(index, how, x, y) => {
                const isChosen =
                  !isFollowing && rowAt(index)?.selected === true;
                const isDeferred = how === "plain" && isChosen;
                press.current = { x, y, index, isDeferred };
                if (!isDeferred) onPick(index, how);
              }}
              onOpen={onOpen}
              renaming={renaming?.index === i ? renaming : null}
              onRenameDone={onRenameDone}
            />
          );
        })}
      </div>
    </div>
  );
}

/** One cell: picture and name, and in Tiles the type and size beside them. */
function Tile({
  index,
  row,
  view,
  layout,
  left,
  top,
  isCursor,
  isSelected,
  folder,
  thumbs,
  onPress,
  onOpen,
  renaming,
  onRenameDone,
}: {
  index: number;
  row: Row_Serialize | undefined;
  view: ViewId;
  layout: ViewLayout;
  left: number;
  top: number;
  isCursor: boolean;
  isSelected: boolean;
  folder: string;
  thumbs: ThumbSource | null;
  onPress(
    index: number,
    how: "plain" | "extend" | "toggle",
    x: number,
    y: number,
  ): void;
  onOpen(index: number): void;
  renaming: Renaming | null;
  onRenameDone(text: string | null): void;
}) {
  return (
    // biome-ignore lint/a11y/useFocusableInteractive: focus stays on the listbox (aria-activedescendant).
    <div
      id={`pane-row-${index}`}
      role="option"
      aria-selected={isSelected}
      data-cursor={isCursor}
      // Where a drop lands: a folder's cell takes it (drag.ts).
      data-name={row?.name}
      data-dir={row?.isDir}
      className="pane-tile"
      style={{
        width: layout.cell.w,
        height: layout.cell.h,
        transform: `translate(${left}px, ${top}px)`,
      }}
      onMouseDown={(e) => {
        if (e.button !== 0) return;
        const how = e.shiftKey ? "extend" : e.ctrlKey ? "toggle" : "plain";
        onPress(index, how, e.clientX, e.clientY);
      }}
      onDoubleClick={() => onOpen(index)}
    >
      {/* A header row only arrives while the view switches; it shows nothing here. */}
      {row !== undefined && !row.group && (
        <>
          <span className="git-holder">
            <Picture
              key={`${thumbs?.generation ?? 0}-${row.id}`}
              row={row}
              folder={folder}
              size={layout.icon}
              thumbs={layout.showsThumbs ? thumbs : null}
            />
            {/* Part II: big circles over tiles and large icons. */}
            {row.git !== null && (
              <GitMark
                state={row.git}
                look={layout.icon >= BIG_BADGE_FROM ? "big" : "small"}
              />
            )}
          </span>
          <span className="pane-tile-text">
            {renaming === null ? (
              <TileName name={row.name} git={row.git} cloud={row.cloud} />
            ) : (
              <RenameBox renaming={renaming} onDone={onRenameDone} />
            )}
            {row.cloud !== null && (
              <span className="name-map-hidden">{`, ${cloudWords(row.cloud)}`}</span>
            )}
            {view === "tiles" && (
              <span className="pane-tile-detail">{row.typeName}</span>
            )}
            {view === "tiles" && row.size !== null && (
              <span className="pane-tile-detail">
                {formatSize(row.size, 1024)}
              </span>
            )}
          </span>
        </>
      )}
    </div>
  );
}
