import type { GroupHeader } from "../../bindings";

/**
 * A group's header row in the details views (DESIGN 8.6): the same height as a row, so
 * scrolling stays one multiplication. It takes the cursor but stands for no file, so it
 * is never chosen.
 */
export function GroupHeaderRow({
  index,
  group,
  isCursor,
  rowHeight,
  onPress,
}: {
  index: number;
  group: GroupHeader;
  isCursor: boolean;
  rowHeight: number;
  onPress(index: number, x: number, y: number): void;
}) {
  const items = `${group.count} ${group.count === 1 ? "item" : "items"}`;
  return (
    // biome-ignore lint/a11y/useFocusableInteractive: focus stays on the grid (aria-activedescendant).
    // biome-ignore lint/a11y/useSemanticElements: virtualised rows are absolutely positioned; <tr> can't be.
    <div
      id={`pane-row-${index}`}
      role="row"
      aria-rowindex={index + 2}
      aria-selected={false}
      aria-label={`${group.title}, ${items}`}
      data-cursor={isCursor}
      className="pane-row pane-group"
      style={{
        height: rowHeight,
        transform: `translateY(${index * rowHeight}px)`,
      }}
      onMouseDown={(e) => {
        if (e.button === 0) onPress(index, e.clientX, e.clientY);
      }}
    >
      {/* biome-ignore lint/a11y/useFocusableInteractive: focus stays on the grid. */}
      {/* biome-ignore lint/a11y/useSemanticElements: a cell of a virtualised div grid. */}
      <span role="gridcell" className="pane-cell pane-group-title">
        {group.title}
        <span className="pane-group-count">{items}</span>
      </span>
    </div>
  );
}
