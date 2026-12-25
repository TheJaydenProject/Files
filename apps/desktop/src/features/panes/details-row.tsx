import type { ReactNode } from "react";
import type { DriveColumns, Row_Serialize } from "../../bindings";
import { formatDate } from "../../lib/format-date";
import { formatSize } from "../../lib/format-size";
import { iconUrl } from "./icon-url";

/** At 100% zoom (DESIGN Slice 1 constraints). */
export const ROW_HEIGHT = 24;

interface DetailsRowProps {
  index: number;
  row: Row_Serialize | undefined;
  isCursor: boolean;
  nowMs: number;
  /** The folder the rows are in, for a program's own icon. */
  folder: string;
  /** The icon's size in screen pixels; CSS sizes it with the pane's zoom. */
  iconSize: number;
  /** The row's height with the pane's zoom. */
  rowHeight: number;
  onPick(index: number): void;
  onOpen(index: number): void;
}

export function DetailsRow({
  index,
  row,
  isCursor,
  nowMs,
  folder,
  iconSize,
  rowHeight,
  onPick,
  onOpen,
}: DetailsRowProps) {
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
      aria-selected={isCursor}
      className="pane-row"
      style={{
        height: rowHeight,
        transform: `translateY(${index * rowHeight}px)`,
      }}
      onMouseDown={() => onPick(index)}
      onDoubleClick={() => onOpen(index)}
    >
      {row === undefined ? (
        <Cell className="pane-cell" />
      ) : (
        <>
          <Cell className="pane-cell pane-name">
            {/* The Type column names it, so the picture is decoration. */}
            <img
              className="pane-icon"
              src={iconUrl(row, folder, iconSize)}
              alt=""
              width={16}
              height={16}
              draggable={false}
            />
            <span className="pane-name-text">{row.name}</span>
          </Cell>
          {row.drive ? (
            <DriveCells drive={row.drive} typeName={row.typeName} />
          ) : (
            <>
              <Cell className="pane-cell pane-size">
                {row.size === null ? "" : formatSize(row.size, 1024)}
              </Cell>
              <Cell className="pane-cell pane-type">{row.typeName}</Cell>
              <Cell className="pane-cell pane-date">
                {formatDate(row.modifiedMs, nowMs, "relative")}
              </Cell>
            </>
          )}
        </>
      )}
    </div>
  );
}

/** This PC's columns: Size (the total), Type, Free Space, Percent Full, Filesystem. */
function DriveCells({
  drive,
  typeName,
}: {
  drive: DriveColumns;
  typeName: string;
}) {
  return (
    <>
      <Cell className="pane-cell pane-size">
        {formatSize(drive.total, 1024)}
      </Cell>
      <Cell className="pane-cell pane-type">{typeName}</Cell>
      <Cell className="pane-cell pane-size">
        {formatSize(drive.free, 1024)}
      </Cell>
      <Cell className="pane-cell pane-full">
        <span
          className="pane-full-bar"
          role="img"
          aria-label={`${drive.percentFull}% full`}
          title={`${drive.percentFull}% full`}
        >
          <span
            className="pane-full-fill"
            style={{ width: `${drive.percentFull}%` }}
          />
        </span>
      </Cell>
      <Cell className="pane-cell pane-type">{drive.filesystem}</Cell>
    </>
  );
}

function Cell({
  className,
  children,
}: {
  className: string;
  children?: ReactNode;
}) {
  return (
    // biome-ignore lint/a11y/useFocusableInteractive: focus stays on the grid (aria-activedescendant).
    // biome-ignore lint/a11y/useSemanticElements: cells of a virtualised div grid; <td> needs a <tr>.
    <span role="gridcell" className={className}>
      {children}
    </span>
  );
}
