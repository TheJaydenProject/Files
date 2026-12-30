import { type KeyboardEvent, useEffect, useLayoutEffect, useRef } from "react";
import { isReachable, type MenuEntry, runsWhenChosen } from "../commands/menus";
import { KeysHint } from "./keys-hint";
import "./context-menu.css";

interface ContextMenuProps {
  entries: readonly MenuEntry[];
  /** Where it opens, in viewport pixels; it moves to stay on screen. */
  x: number;
  y: number;
  label: string;
  onRun(id: string): void;
  onClose(): void;
}

/**
 * A right-click menu (DESIGN Part II, "Menus, area by area"): arrow keys move between
 * items, Enter runs one, Esc or a click elsewhere closes it. It sits in the top layer,
 * above everything else on the page.
 */
export function ContextMenu({
  entries,
  x,
  y,
  label,
  onRun,
  onClose,
}: ContextMenuProps) {
  const menuRef = useRef<HTMLDivElement>(null);

  useLayoutEffect(() => {
    const menu = menuRef.current;
    if (menu === null) return;
    menu.showPopover();
    const r = menu.getBoundingClientRect();
    const left = Math.max(4, Math.min(x, window.innerWidth - r.width - 4));
    const top =
      y + r.height > window.innerHeight - 4 ? Math.max(4, y - r.height) : y;
    menu.style.left = `${left}px`;
    menu.style.top = `${top}px`;
    menu
      .querySelector<HTMLButtonElement>("button:not([aria-disabled=true])")
      ?.focus();
    return () => {
      if (menu.matches(":popover-open")) menu.hidePopover();
    };
  }, [x, y]);

  useEffect(() => {
    const onPointerDown = (e: PointerEvent) => {
      if (!(e.target instanceof Node) || !menuRef.current?.contains(e.target)) {
        onClose();
      }
    };
    const onBlur = () => onClose();
    window.addEventListener("pointerdown", onPointerDown, true);
    window.addEventListener("blur", onBlur);
    return () => {
      window.removeEventListener("pointerdown", onPointerDown, true);
      window.removeEventListener("blur", onBlur);
    };
  }, [onClose]);

  const onKeyDown = (e: KeyboardEvent<HTMLDivElement>) => {
    // The arrows stop on greyed items that say why, so their reason is heard too.
    const items = [
      ...(menuRef.current?.querySelectorAll<HTMLButtonElement>(
        'button[data-reachable="true"]',
      ) ?? []),
    ];
    const focused = document.activeElement;
    const at =
      focused instanceof HTMLButtonElement ? items.indexOf(focused) : -1;
    const go = (index: number) =>
      items[(index + items.length) % items.length]?.focus();
    switch (e.key) {
      case "ArrowDown":
        go(at + 1);
        break;
      case "ArrowUp":
        go(at < 0 ? -1 : at - 1);
        break;
      case "Home":
        go(0);
        break;
      case "End":
        go(-1);
        break;
      case "Enter":
      case " ": {
        // Run here rather than waiting for the button's own click, which comes from a
        // later keypress; cancelling this key stops that click from running it twice.
        const id =
          focused instanceof HTMLElement ? focused.dataset.id : undefined;
        const chosen = entries.find(
          (entry) => entry.kind === "item" && entry.id === id,
        );
        if (
          id !== undefined &&
          at >= 0 &&
          chosen?.kind === "item" &&
          runsWhenChosen(chosen)
        ) {
          onRun(id);
        }
        break;
      }
      case "Escape":
      case "Tab":
        onClose();
        break;
      default:
        return;
    }
    // Inside the menu these keys are the menu's, not the window's commands.
    e.preventDefault();
    e.stopPropagation();
  };

  return (
    <div
      ref={menuRef}
      className="context-menu"
      role="menu"
      aria-label={label}
      popover="manual"
      onKeyDown={onKeyDown}
    >
      {entries.map((entry, index) =>
        entry.kind === "separator" ? (
          // biome-ignore lint/suspicious/noArrayIndexKey: separators have no identity of their own; they never move within one open menu.
          <hr key={`separator-${index}`} className="context-menu-separator" />
        ) : (
          // biome-ignore lint/a11y/useAriaPropsSupportedByRole: aria-checked is set only with role menuitemcheckbox, which supports it; the check can't follow the role chosen here.
          <button
            key={entry.id}
            type="button"
            role={entry.isOn === null ? "menuitem" : "menuitemcheckbox"}
            aria-haspopup={entry.submenu === null ? undefined : "menu"}
            aria-checked={entry.isOn ?? undefined}
            className="context-menu-item"
            data-id={entry.id}
            data-reachable={isReachable(entry)}
            tabIndex={-1}
            aria-disabled={!entry.isEnabled}
            title={entry.why ?? undefined}
            onClick={() => {
              if (runsWhenChosen(entry)) onRun(entry.id);
            }}
            onPointerMove={(e) => {
              if (entry.isEnabled) e.currentTarget.focus();
            }}
          >
            {entry.isOn !== null && (
              <span className="context-menu-check" aria-hidden="true">
                {entry.isOn ? "✓" : ""}
              </span>
            )}
            <span className="context-menu-title">
              {entry.title}
              {/* A greyed item says why under its title, to everyone. */}
              {entry.why !== null && (
                <span className="context-menu-why">{entry.why}</span>
              )}
            </span>
            {entry.keys.length > 0 && <KeysHint keys={entry.keys} />}
            {entry.submenu !== null && (
              <span className="context-menu-more" aria-hidden="true">
                ›
              </span>
            )}
          </button>
        ),
      )}
    </div>
  );
}
