import { type PointerEvent, useRef, useState } from "react";
import {
  createClickGuard,
  type DropTarget,
  dropTarget,
  type Point,
  type TabStripRect,
} from "./tab-drag";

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

/** `strips` and their tabs where they are on screen now; a strip's `data-pane` names it. */
export function measureStrips(strips: readonly HTMLElement[]): TabStripRect[] {
  return strips.map((strip) => {
    const r = strip.getBoundingClientRect();
    return {
      pane: Number(strip.dataset.pane ?? 0),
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
 * A pressed tab that may become a drag (DESIGN B-13): past 5 px it is dragged, a ghost
 * follows the pointer, a line marks where it would land, and letting go calls `onDrop`.
 * `measure` gives the strips it may land on, found from the pressed tab.
 */
export function useTabDrag({
  measure,
  onDrop,
}: {
  measure(pressed: HTMLElement): TabStripRect[];
  /** A tab was dragged and let go; `screen` is where, in CSS screen pixels. */
  onDrop(index: number, target: DropTarget, screen: Point): void;
}) {
  const [drag, setDrag] = useState<Drag | null>(null);
  /** The same, at once: the release can come before the last move has rendered. */
  const dragRef = useRef<Drag | null>(null);
  const [clickGuard] = useState(() => createClickGuard());

  const onPointerDown = (index: number, e: PointerEvent<HTMLElement>) => {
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

  const onPointerMove = (e: PointerEvent<HTMLElement>) => {
    const current = dragRef.current;
    if (current === null) return;
    const at = { x: e.clientX, y: e.clientY };
    const moved = Math.hypot(at.x - current.start.x, at.y - current.start.y);
    if (!current.isDragging && moved < DRAG_THRESHOLD) return;
    const strips = current.isDragging
      ? current.strips
      : measure(e.currentTarget);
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

  const onPointerUp = (e: PointerEvent<HTMLElement>) => {
    const current = dragRef.current;
    dragRef.current = null;
    setDrag(null);
    if (current?.isDragging !== true || current.target === null) return;
    clickGuard.arm();
    onDrop(current.index, current.target, { x: e.screenX, y: e.screenY });
  };

  const onPointerCancel = () => {
    if (dragRef.current === null) return;
    dragRef.current = null;
    setDrag(null);
  };

  return {
    /** The dragged tab, while a drag is on. */
    dragged: drag?.isDragging === true ? drag.index : null,
    /** Where the ghost goes: the pointer, in the page. */
    pointer: drag?.at ?? null,
    isTearOff: drag?.target === "tear-off",
    marker: drag === null ? null : markerAt(drag.target, drag.strips),
    /** The pointer handlers for the tab at `index`. */
    handlers: (index: number) => ({
      onPointerDown: (e: PointerEvent<HTMLElement>) => onPointerDown(index, e),
      onPointerMove,
      onPointerUp,
      onPointerCancel,
    }),
    /** True for the click a drag ended with, which must not activate the tab. */
    isDragClick: () => clickGuard.takes(),
  };
}
