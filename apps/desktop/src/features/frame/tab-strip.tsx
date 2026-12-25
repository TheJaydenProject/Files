import { type PointerEvent, useRef, useState } from "react";
import {
  type DropTarget,
  dropTarget,
  type Point,
  type TabStripRect,
} from "./tab-drag";
import { type Tab, tabTitle } from "./tabs-model";

interface TabStripProps {
  pane: number;
  tabs: readonly Tab[];
  active: number;
  isSource: boolean;
  onActivate(index: number): void;
  onClose(index: number): void;
  onNew(): void;
  /** Opens the tab menu at (x, y); `invoker` gets the focus back afterwards. */
  onMenu(index: number, x: number, y: number, invoker: HTMLElement): void;
  /** A tab was dragged and let go; `screen` is where, in CSS screen pixels. */
  onDrop(index: number, target: DropTarget, screen: Point): void;
}

interface Drag {
  index: number;
  start: Point;
  at: Point;
  isDragging: boolean;
  strips: TabStripRect[];
  target: DropTarget | null;
}

/** How far a pressed tab must move before it is being dragged rather than clicked. */
const DRAG_THRESHOLD = 5;

/** Every pane's strip and tabs where they are on screen now. */
function measureStrips(): TabStripRect[] {
  return [
    ...document.querySelectorAll<HTMLElement>(".tab-strip[data-pane]"),
  ].map((strip) => {
    const r = strip.getBoundingClientRect();
    return {
      pane: Number(strip.dataset.pane),
      left: r.left,
      top: r.top,
      right: r.right,
      bottom: r.bottom,
      tabs: [...strip.querySelectorAll<HTMLElement>(".tab")].map((tab) => {
        const t = tab.getBoundingClientRect();
        return { left: t.left, right: t.right };
      }),
    };
  });
}

/** Where the insertion line goes for a drop target in a measured strip. */
function markerAt(
  target: DropTarget | null,
  strips: readonly TabStripRect[],
): { left: number; top: number; height: number } | null {
  if (target === null || target === "tear-off") return null;
  const strip = strips.find((s) => s.pane === target.pane);
  if (strip === undefined) return null;
  const left =
    strip.tabs[target.index]?.left ?? strip.tabs.at(-1)?.right ?? strip.left;
  return { left, top: strip.top + 4, height: strip.bottom - strip.top - 8 };
}

/**
 * One pane's tabs (DESIGN Part II, "Panes, tabs, views"). A middle click closes a tab;
 * right-click, the menu key or Shift+F10 opens the tab menu; dragging a tab reorders
 * it, moves it to the other pane, or tears it off into a new window (B-13).
 */
export function TabStrip({
  pane,
  tabs,
  active,
  isSource,
  onActivate,
  onClose,
  onNew,
  onMenu,
  onDrop,
}: TabStripProps) {
  const [drag, setDrag] = useState<Drag | null>(null);
  /** The same, at once: the release can come before the last move has rendered. */
  const dragRef = useRef<Drag | null>(null);
  /** A drag ends with a click on the tab it started on, which must not activate it. */
  const ignoreClickRef = useRef(false);

  const onPointerDown = (index: number, e: PointerEvent<HTMLButtonElement>) => {
    if (e.button !== 0) return;
    e.currentTarget.setPointerCapture(e.pointerId);
    const start = { x: e.clientX, y: e.clientY };
    dragRef.current = {
      index,
      start,
      at: start,
      isDragging: false,
      strips: [],
      target: null,
    };
  };

  const onPointerMove = (e: PointerEvent<HTMLButtonElement>) => {
    const current = dragRef.current;
    if (current === null) return;
    const at = { x: e.clientX, y: e.clientY };
    const moved = Math.hypot(at.x - current.start.x, at.y - current.start.y);
    if (!current.isDragging && moved < DRAG_THRESHOLD) return;
    const strips = current.isDragging ? current.strips : measureStrips();
    const next = {
      ...current,
      at,
      isDragging: true,
      strips,
      target: dropTarget(at, strips),
    };
    dragRef.current = next;
    setDrag(next);
  };

  const onPointerUp = (e: PointerEvent<HTMLButtonElement>) => {
    const current = dragRef.current;
    dragRef.current = null;
    setDrag(null);
    if (current?.isDragging !== true || current.target === null) return;
    ignoreClickRef.current = true;
    onDrop(current.index, current.target, { x: e.screenX, y: e.screenY });
  };

  const cancelDrag = () => {
    if (dragRef.current === null) return;
    dragRef.current = null;
    setDrag(null);
  };

  const dragged = drag?.isDragging === true ? tabs[drag.index] : undefined;
  const marker = drag === null ? null : markerAt(drag.target, drag.strips);

  return (
    <div className="tab-strip" data-source={isSource} data-pane={pane}>
      <div
        className="tab-strip-tabs"
        role="tablist"
        aria-label={pane === 0 ? "Left pane tabs" : "Right pane tabs"}
      >
        {tabs.map((tab, index) => {
          const title = tabTitle(tab.place) || tab.place;
          const isShown = index === active;
          return (
            <div
              key={tab.key}
              className="tab"
              data-shown={isShown}
              data-dragging={dragged === tab}
            >
              <button
                type="button"
                role="tab"
                className="tab-button"
                aria-selected={isShown}
                tabIndex={isShown ? 0 : -1}
                title={tab.place}
                onClick={() => {
                  if (ignoreClickRef.current) {
                    ignoreClickRef.current = false;
                    return;
                  }
                  onActivate(index);
                }}
                onPointerDown={(e) => onPointerDown(index, e)}
                onPointerMove={onPointerMove}
                onPointerUp={onPointerUp}
                onPointerCancel={cancelDrag}
                // The middle button would otherwise start autoscroll.
                onMouseDown={(e) => {
                  if (e.button === 1) e.preventDefault();
                }}
                onAuxClick={(e) => {
                  if (e.button === 1) onClose(index);
                }}
                onContextMenu={(e) => {
                  e.preventDefault();
                  onMenu(index, e.clientX, e.clientY, e.currentTarget);
                }}
                onKeyDown={(e) => {
                  const isMenuKey =
                    e.key === "ContextMenu" || (e.shiftKey && e.key === "F10");
                  if (!isMenuKey) return;
                  e.preventDefault();
                  e.stopPropagation();
                  const r = e.currentTarget.getBoundingClientRect();
                  onMenu(index, r.left, r.bottom, e.currentTarget);
                }}
              >
                {title}
              </button>
              {/* The pointer twin of Ctrl+W and the tab menu's "Close the tab", hidden
                  from assistive tech, which uses those: a button here would put a non-tab
                  inside the tab list. */}
              <span
                className="tab-close"
                aria-hidden="true"
                onClick={() => onClose(index)}
              >
                ×
              </span>
            </div>
          );
        })}
      </div>
      <button
        type="button"
        className="tab-new"
        aria-label="New tab"
        title="New tab (Ctrl+T)"
        onClick={onNew}
      >
        +
      </button>
      {dragged !== undefined && drag !== null && (
        <div
          className="tab-ghost"
          aria-hidden="true"
          style={{ left: drag.at.x + 14, top: drag.at.y + 14 }}
        >
          {tabTitle(dragged.place) || dragged.place}
          {drag.target === "tear-off" && (
            <span className="tab-ghost-note">New window</span>
          )}
        </div>
      )}
      {marker !== null && (
        <div
          className="tab-drop-marker"
          aria-hidden="true"
          style={{
            left: marker.left - 1,
            top: marker.top,
            height: marker.height,
          }}
        />
      )}
    </div>
  );
}
