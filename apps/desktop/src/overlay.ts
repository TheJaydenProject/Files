// Which overlay covers the main window. It lives outside React so the commands,
// registered once at startup, can open it.

export type Overlay = "palette" | "settings" | "goto" | "recent" | null;

let current: Overlay = null;
const listeners = new Set<() => void>();

export function getOverlay(): Overlay {
  return current;
}

/** Opening one overlay closes the other. */
export function setOverlay(next: Overlay): void {
  if (next === current) return;
  current = next;
  for (const listener of listeners) listener();
}

export function subscribeOverlay(listener: () => void): () => void {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}
