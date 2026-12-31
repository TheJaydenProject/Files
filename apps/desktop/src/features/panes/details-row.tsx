import { type ReactNode, useEffect, useRef } from "react";
import type { ColumnValue, Row_Serialize } from "../../bindings";
import { CloudMark, cloudWords } from "./cloud-badge";
import { type ColumnDef, percentText, valueText } from "./columns";
import { GitMark, gitLook } from "./git-badge";
import { GroupHeaderRow } from "./group-header";
import { iconUrl } from "./icon-url";
import { Picture, type ThumbSource } from "./views/picture";

/** A row whose name is being edited where it is (F2). */
export interface Renaming {
  index: number;
  /** The name before the edit. */
  name: string;
  isDir: boolean;
  /** A search result's own folder; null in a folder, whose rows are all in it. */
  folder: string | null;
  /** Why the last name typed was refused. */
  error: string | null;
}

/** At 100% zoom (DESIGN Slice 1 constraints). */
export const ROW_HEIGHT = 24;

interface DetailsRowProps {
  index: number;
  row: Row_Serialize | undefined;
  isCursor: boolean;
  isSelected: boolean;
  nowMs: number;
  /** The folder the rows are in, for a program's own icon. */
  folder: string;
  /** The icon's size in screen pixels; CSS sizes it with the pane's zoom. */
  iconSize: number;
  /** The row's height with the pane's zoom. */
  rowHeight: number;
  /** Details + Thumbnails: where thumbnails come from, and their size in CSS pixels. */
  thumbs: ThumbSource | null;
  pictureSize: number;
  /** The columns after the name; the row's `values` follow them. */
  columns: readonly ColumnDef[];
  /** The main button went down on the row, at (x, y) on the page. */
  onPress(
    index: number,
    how: "plain" | "extend" | "toggle",
    x: number,
    y: number,
  ): void;
  onOpen(index: number): void;
  /** Set while this row's name is being edited. */
  renaming: Renaming | null;
  onRenameDone(text: string | null): void;
}

export function DetailsRow({
  index,
  row,
  isCursor,
  isSelected,
  nowMs,
  folder,
  iconSize,
  rowHeight,
  thumbs,
  pictureSize,
  columns,
  onPress,
  onOpen,
  renaming,
  onRenameDone,
}: DetailsRowProps) {
  if (row?.group) {
    return (
      <GroupHeaderRow
        index={index}
        group={row.group}
        isCursor={isCursor}
        rowHeight={rowHeight}
        onPress={(at, x, y) => onPress(at, "plain", x, y)}
      />
    );
  }
  // ARIA grid pattern: rows are absolutely positioned for virtualisation, which <tr>
  // can't be, and keyboard focus stays on the grid, which points at the cursor row
  // with aria-activedescendant; rows and cells take only the mouse.
  return (
    // biome-ignore lint/a11y/useFocusableInteractive: focus stays on the grid (aria-activedescendant).
    // biome-ignore lint/a11y/useSemanticElements: virtualised rows are absolutely positioned; <tr> can't be.
    <div
      id={`pane-row-${index}`}
      role="row"
      aria-rowindex={index + 2}
      aria-selected={isSelected}
      // A row not fetched yet still has a name (review B-13).
      aria-label={row === undefined ? "Not read yet" : undefined}
      data-cursor={isCursor}
      // Where a drop on the row lands: a folder row takes it (drag.ts).
      data-name={row?.name}
      data-dir={row?.isDir}
      className="pane-row"
      style={{
        height: rowHeight,
        transform: `translateY(${index * rowHeight}px)`,
      }}
      // The main button only: a right-click leaves the selection for the menu to act on.
      onMouseDown={(e) => {
        if (e.button !== 0) return;
        const how = e.shiftKey ? "extend" : e.ctrlKey ? "toggle" : "plain";
        onPress(index, how, e.clientX, e.clientY);
      }}
      onDoubleClick={() => onOpen(index)}
    >
      {row === undefined ? (
        <Cell className="pane-cell" />
      ) : (
        <>
          <Cell className="pane-cell pane-name">
            <span className="git-holder">
              {/* The Type column names it, so the picture is decoration. */}
              {thumbs === null ? (
                <img
                  className="pane-icon"
                  src={iconUrl(row, folder, iconSize)}
                  alt=""
                  width={16}
                  height={16}
                  draggable={false}
                />
              ) : (
                <Picture
                  key={`${thumbs.generation}-${row.id}`}
                  row={row}
                  folder={folder}
                  size={pictureSize}
                  thumbs={thumbs}
                />
              )}
              {row.git !== null && (
                <GitMark state={row.git} look="small" isHidden />
              )}
            </span>
            {renaming === null ? (
              <span className="pane-name-text" data-git={row.git ?? undefined}>
                {row.name}
              </span>
            ) : (
              <RenameBox renaming={renaming} onDone={onRenameDone} />
            )}
            {row.cloud !== null && <CloudMark state={row.cloud} />}
            {/* The badge sits on the icon, but reads after the name (review B-13). */}
            {row.git !== null && (
              <span className="name-map-hidden">{`, ${gitLook(row.git).words}`}</span>
            )}
            {row.cloud !== null && (
              <span className="name-map-hidden">{`, ${cloudWords(row.cloud)}`}</span>
            )}
          </Cell>
          {columns.map((column, k) => (
            <ValueCell
              key={column.id}
              column={column}
              // Rows kept on screen while the columns change wait for their cells.
              value={
                row.values.length === columns.length ? row.values[k] : undefined
              }
              nowMs={nowMs}
            />
          ))}
        </>
      )}
    </div>
  );
}

/** Each kind of cell's look: sizes right-aligned, types and dates quieter. */
const CELL_CLASS: Readonly<Record<string, string>> = {
  amount: "pane-cell pane-size",
  date: "pane-cell pane-date",
  text: "pane-cell pane-type",
  dims: "pane-cell pane-type",
  letters: "pane-cell pane-letters",
  hash: "pane-cell pane-hash",
};

/** One column's cell; a percent (This PC's Percent Full) is a bar with its words. */
function ValueCell({
  column,
  value,
  nowMs,
}: {
  column: ColumnDef;
  value: ColumnValue | undefined;
  nowMs: number;
}) {
  if (value?.kind === "badge") {
    return (
      <Cell className="pane-cell pane-git-cell">
        <GitMark state={value.badge} look="cell" />
      </Cell>
    );
  }
  if (value?.kind === "percent") {
    const words = percentText(column.id, value.percent);
    return (
      <Cell className="pane-cell pane-full">
        <span
          className="pane-full-bar"
          role="img"
          aria-label={words}
          title={words}
        >
          <span
            className="pane-full-fill"
            style={{ width: `${value.percent}%` }}
          />
        </span>
      </Cell>
    );
  }
  // A search result's folder: the end of the path tells results apart, so a long one is
  // cut at its start; the whole path shows on hover.
  if (column.id === "folder") {
    const path = valueText(value, nowMs);
    return (
      <Cell className="pane-cell pane-type pane-path" title={path}>
        <bdi dir="ltr">{path}</bdi>
      </Cell>
    );
  }
  return (
    <Cell className={CELL_CLASS[column.kind] ?? "pane-cell"}>
      {valueText(value, nowMs)}
    </Cell>
  );
}

function Cell({
  className,
  title,
  children,
}: {
  className: string;
  title?: string;
  children?: ReactNode;
}) {
  return (
    // biome-ignore lint/a11y/useFocusableInteractive: focus stays on the grid (aria-activedescendant).
    // biome-ignore lint/a11y/useSemanticElements: cells of a virtualised div grid; <td> needs a <tr>.
    <span role="gridcell" className={className} title={title}>
      {children}
    </span>
  );
}

/**
 * The name being edited: the part before the extension starts selected, as Explorer
 * selects it (a folder's whole name). Enter or leaving the box keeps the name typed; Esc
 * gives it up.
 */
export function RenameBox({
  renaming,
  onDone,
}: {
  renaming: Renaming;
  onDone(text: string | null): void;
}) {
  const inputRef = useRef<HTMLInputElement>(null);
  // The edit ends once: Enter, Esc or leaving the box, whichever comes first. Closing
  // the box blurs it, and that blur mustn't keep a name Esc gave up.
  const isDone = useRef(false);
  const { name, isDir, error } = renaming;
  const finish = (text: string | null) => {
    if (isDone.current) return;
    isDone.current = true;
    onDone(text);
  };

  // A refused name comes back as a new renaming: the box is open for another try.
  useEffect(() => {
    void renaming;
    isDone.current = false;
  }, [renaming]);

  useEffect(() => {
    const input = inputRef.current;
    if (input === null) return;
    input.focus();
    const dot = name.lastIndexOf(".");
    input.setSelectionRange(0, isDir || dot <= 0 ? name.length : dot);
  }, [name, isDir]);

  return (
    <span className="pane-rename">
      <input
        ref={inputRef}
        className="pane-rename-input"
        defaultValue={name}
        spellCheck={false}
        aria-label={`New name for ${name}`}
        aria-invalid={error !== null}
        aria-describedby={error === null ? undefined : "pane-notice"}
        // The keys are the box's while it is open, not the window's or the list's.
        onKeyDown={(e) => {
          e.stopPropagation();
          if (e.nativeEvent.isComposing) return;
          if (e.key === "Enter") {
            e.preventDefault();
            finish(e.currentTarget.value);
          } else if (e.key === "Escape") {
            e.preventDefault();
            finish(null);
          }
        }}
        onBlur={(e) => finish(e.currentTarget.value)}
        onMouseDown={(e) => e.stopPropagation()}
        onDoubleClick={(e) => e.stopPropagation()}
      />
    </span>
  );
}
