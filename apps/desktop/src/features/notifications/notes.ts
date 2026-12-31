// Notifications (DESIGN FR-20, Part II "Window and system"): notes in the bell, newest
// first, each popping up for `[window] notice_seconds`. Live notes ("Waiting for
// Windows…") stay until they end; "Clear finished notifications" keeps only those.

import { useSyncExternalStore } from "react";
import type { NotesControls } from "../../commands/notes-commands";
import { setOverlay } from "../../overlay";

export interface Note {
  id: number;
  text: string;
  /** When it came, in ms since the epoch. */
  at: number;
  /** Still going, as "Waiting for Windows…" is. */
  isLive: boolean;
}

let notes: readonly Note[] = [];
/** The note popping up now, if any. */
let popped: Note | null = null;
let lastId = 0;
let popTimer: ReturnType<typeof setTimeout> | undefined;
let noticeMs = 4000;
const listeners = new Set<() => void>();

function changed(): void {
  for (const listener of listeners) listener();
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

/** `[window] notice_seconds`: how long a note pops up (4 when unset). */
export function setNoticeSeconds(seconds: number | null | undefined): void {
  noticeMs = Math.round((seconds ?? 4) * 1000);
}

function pop(note: Note): void {
  popped = note;
  clearTimeout(popTimer);
  popTimer = setTimeout(() => {
    popped = null;
    changed();
  }, noticeMs);
}

/** Adds a note and pops it up: its id. */
export function notify(text: string, isLive = false, now = Date.now()): number {
  lastId += 1;
  const note: Note = { id: lastId, text, at: now, isLive };
  notes = [note, ...notes];
  pop(note);
  changed();
  return note.id;
}

/** A live note ends, saying `text` now when given; it pops up again with it. */
export function endNote(id: number, text?: string): void {
  notes = notes.map((n) =>
    n.id === id ? { ...n, text: text ?? n.text, isLive: false } : n,
  );
  const ended = notes.find((n) => n.id === id);
  if (ended !== undefined && text !== undefined) pop(ended);
  changed();
}

/** Clear finished notifications: only live ones stay. */
export function clearFinished(): void {
  notes = notes.filter((n) => n.isLive);
  if (popped !== null && !popped.isLive) popped = null;
  changed();
}

export function notesNow(): readonly Note[] {
  return notes;
}

export function useNotes(): readonly Note[] {
  // The same snapshot when rendered to markup (the accessibility test).
  return useSyncExternalStore(
    subscribe,
    () => notes,
    () => notes,
  );
}

export function usePoppedNote(): Note | null {
  // The same snapshot when rendered to markup (the window corner's test).
  return useSyncExternalStore(
    subscribe,
    () => popped,
    () => popped,
  );
}

export function resetNotesForTests(): void {
  notes = [];
  popped = null;
  clearTimeout(popTimer);
}

export const notesControls: NotesControls = {
  show: () => setOverlay("notes"),
  clearFinished,
  hasFinished: () => notes.some((n) => !n.isLive),
};
