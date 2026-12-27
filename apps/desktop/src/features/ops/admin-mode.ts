// Admin mode (DESIGN §7.4, Part II "Toolbars"): whether the elevated helper runs, and
// until when. Rust says so whenever it changes; the first subscriber starts listening.

import { useSyncExternalStore } from "react";
import { commands, events } from "../../bindings";
import { endNote, notify } from "../notifications/notes";

let untilMs: number | null = null;
const listeners = new Set<() => void>();
let isListening = false;

function tell(next: number | null): void {
  untilMs = next;
  for (const listener of listeners) listener();
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener);
  if (!isListening) {
    isListening = true;
    void events.adminChanged.listen((e) => tell(e.payload.untilMs ?? null));
    void commands.adminStatus().then((status) => tell(status.untilMs ?? null));
  }
  return () => {
    listeners.delete(listener);
  };
}

/** When admin mode ends (ms since the epoch), or null while it's off. */
export function useAdminUntil(): number | null {
  return useSyncExternalStore(subscribe, () => untilMs);
}

export function isAdminOn(): boolean {
  return untilMs !== null;
}

/**
 * Ctrl+Shift+A: admin mode on (Windows asks first, and a live note says so) or off. A
 * failure is told in the bell.
 */
export async function toggleAdmin(): Promise<void> {
  const waiting = isAdminOn() ? null : notify("Waiting for Windows…", true);
  const result = await commands.adminToggle();
  if (result.status === "error") {
    if (waiting === null) notify(result.error.message);
    else endNote(waiting, result.error.message);
    return;
  }
  if (waiting !== null) endNote(waiting, "Admin mode is on.");
  tell(result.data.untilMs ?? null);
}

/** "Admin 4:59": the minutes and seconds left, never below 0:00. */
export function adminPillText(untilMs: number, nowMs: number): string {
  const left = Math.max(0, Math.ceil((untilMs - nowMs) / 1000));
  const seconds = String(left % 60).padStart(2, "0");
  return `Admin ${Math.floor(left / 60)}:${seconds}`;
}
