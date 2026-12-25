import { useEffect, useRef } from "react";
import { crumbs } from "./crumbs";

/** Segoe Fluent Icons glyphs for the pane bar's buttons. */
export const BAR_GLYPHS = {
  back: "\uE72B",
  forward: "\uE72A",
  up: "\uE74A",
  refresh: "\uE72C",
  history: "\uE81C",
} as const;

interface BarButtonProps {
  glyph: string;
  label: string;
  /** The factory keys, shown in the tooltip. */
  keys: string;
  isDisabled?: boolean;
  onClick(): void;
}

/** A small icon button of the pane bar. It leaves the keyboard focus in the list. */
export function BarButton({
  glyph,
  label,
  keys,
  isDisabled,
  onClick,
}: BarButtonProps) {
  return (
    <button
      type="button"
      className="pane-bar-button"
      aria-label={label}
      title={`${label} (${keys})`}
      disabled={isDisabled}
      onMouseDown={(e) => e.preventDefault()}
      onClick={onClick}
    >
      {glyph}
    </button>
  );
}

interface BreadcrumbsProps {
  address: string;
  /** A crumb was clicked: open its folder in this pane. */
  onGo(address: string): void;
  /** Opens the crumb menu for `address` at (x, y). */
  onMenu(address: string, x: number, y: number): void;
  /** A click beside the crumbs: type a path instead. */
  onEdit(): void;
}

/**
 * The pane's folder as a trail of crumbs (DESIGN Part II, "Panes, tabs, views"). A click
 * opens that folder; right-click, the menu key or Shift+F10 opens the crumb menu; a
 * click beside the crumbs turns the trail into the path box, as F4 does.
 */
export function Breadcrumbs({
  address,
  onGo,
  onMenu,
  onEdit,
}: BreadcrumbsProps) {
  const listRef = useRef<HTMLOListElement>(null);
  const trail = crumbs(address);

  // A long trail shows its end, where the folder you're in is.
  useEffect(() => {
    const list = listRef.current;
    if (list !== null && address !== "") list.scrollLeft = list.scrollWidth;
  }, [address]);

  return (
    // biome-ignore lint/a11y/useKeyWithClickEvents: the blank part of the bar is a pointer shortcut; keys edit the path with F4, Ctrl+L or Alt+D.
    <nav
      className="pane-crumbs"
      aria-label="Path"
      title="Edit the path (F4)"
      onClick={(e) => {
        if (e.target === e.currentTarget || e.target === listRef.current) {
          onEdit();
        }
      }}
    >
      <ol ref={listRef} className="pane-crumb-list">
        {trail.map((crumb, i) => {
          const isLast = i === trail.length - 1;
          return (
            <li key={crumb.address} className="pane-crumb-item">
              <button
                type="button"
                className="pane-crumb"
                aria-current={isLast ? "location" : undefined}
                title={crumb.address}
                onMouseDown={(e) => e.preventDefault()}
                onClick={() => onGo(crumb.address)}
                onContextMenu={(e) => {
                  e.preventDefault();
                  onMenu(crumb.address, e.clientX, e.clientY);
                }}
                onKeyDown={(e) => {
                  const isMenuKey =
                    e.key === "ContextMenu" || (e.shiftKey && e.key === "F10");
                  if (!isMenuKey) return;
                  e.preventDefault();
                  e.stopPropagation();
                  const r = e.currentTarget.getBoundingClientRect();
                  onMenu(crumb.address, r.left, r.bottom);
                }}
              >
                {crumb.label}
              </button>
              {!isLast && (
                <span className="pane-crumb-separator" aria-hidden="true">
                  ›
                </span>
              )}
            </li>
          );
        })}
      </ol>
    </nav>
  );
}
