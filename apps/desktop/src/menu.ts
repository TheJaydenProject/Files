// The open context menu, if any. It lives outside React, like the overlay, so a tab
// strip or a crumb row can open a menu that the app draws.

import type { MenuArea } from "./commands/registry";

export interface MenuRequest {
  area: MenuArea;
  /** Where it opens, in viewport pixels. */
  x: number;
  y: number;
  /** Given to the command that runs, such as the tab that was right-clicked. */
  args?: unknown;
  /** Gets the keyboard focus back when the menu closes, if it is still on the page. */
  returnFocus: HTMLElement | null;
}

/** An open menu; `id` tells two menus opened at the same spot apart. */
export type OpenMenu = MenuRequest & { id: number };

let current: OpenMenu | null = null;
let opened = 0;
const listeners = new Set<() => void>();

export function getMenu(): OpenMenu | null {
  return current;
}

export function openMenu(request: MenuRequest): void {
  opened += 1;
  current = { ...request, id: opened };
  for (const listener of listeners) listener();
}

export function closeMenu(): void {
  if (current === null) return;
  const back = current.returnFocus;
  current = null;
  for (const listener of listeners) listener();
  if (back?.isConnected) back.focus();
}

export function subscribeMenu(listener: () => void): () => void {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}
