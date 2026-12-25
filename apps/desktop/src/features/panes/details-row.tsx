import type { ReactNode } from "react";
import type { Row_Serialize } from "../../bindings";
import { formatDate } from "../../lib/format-date";
import { formatSize } from "../../lib/format-size";

/** At 100% zoom (DESIGN Slice 1 constraints). */
export const ROW_HEIGHT = 24;

/** Plain glyphs until real icons arrive in Slice 2. */
function Glyph({ isDir }: { isDir: boolean }) {
  return (
    <svg className="pane-glyph" viewBox="0 0 16 16" aria-hidden="true">
      {isDir ? (
        <path d="M1.5 3.5h4.25l1.5 1.5h7.25v7.5h-13z" />
      ) : (
        <path d="M3.5 1.5h6l3 3v10h-9zM9.5 1.5v3h3" />
      )}
    </svg>
  );
}

interface DetailsRowProps {
  index: number;
  row: Row_Serialize | undefined;
  isCursor: boolean;
  nowMs: number;
  onPick(index: number): void;
  onOpen(index: number): void;
}

export function DetailsRow({
  index,
  row,
  isCursor,
  nowMs,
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
      style={{ transform: `translateY(${index * ROW_HEIGHT}px)` }}
      onMouseDown={() => onPick(index)}
      onDoubleClick={() => onOpen(index)}
    >
      {row === undefined ? (
        <Cell className="pane-cell" />
      ) : (
        <>
          <Cell className="pane-cell pane-name">
            <Glyph isDir={row.isDir} />
            <span className="pane-name-text">{row.name}</span>
          </Cell>
          <Cell className="pane-cell pane-size">
            {row.size === null ? "" : formatSize(row.size, 1024)}
          </Cell>
          <Cell className="pane-cell pane-date">
            {formatDate(row.modifiedMs, nowMs, "relative")}
          </Cell>
        </>
      )}
    </div>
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
