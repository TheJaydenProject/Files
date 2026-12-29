// The archive.password dialog's queue (DESIGN Part II "Dialogs"): each archive that needs
// a password waits its turn; "Use for the others" answers every one waiting, and giving up
// answers them all as tried (null).
import { useSyncExternalStore } from "react";

interface Ask {
  file: string;
  /** The last password given for it was refused. */
  wasWrong: boolean;
  /** Everyone waiting on this archive: its listing, and each file opened from it. */
  resolvers: ((password: string | null) => void)[];
}

let asks: Ask[] = [];
let shown: { file: string; wasWrong: boolean } | null = null;
const listeners = new Set<() => void>();

function changed(): void {
  const first = asks[0];
  shown =
    first === undefined ? null : { file: first.file, wasWrong: first.wasWrong };
  for (const listener of listeners) listener();
}

/**
 * Waits for a password for the archive at `file`; null when the person gives up. An
 * archive already waiting is asked about once: this joins that ask.
 */
export function askPassword(
  file: string,
  wasWrong = false,
): Promise<string | null> {
  return new Promise((resolve) => {
    const same = asks.find((a) => a.file.toLowerCase() === file.toLowerCase());
    asks =
      same === undefined
        ? [...asks, { file, wasWrong, resolvers: [resolve] }]
        : asks.map((a) =>
            a === same
              ? {
                  ...a,
                  wasWrong: a.wasWrong || wasWrong,
                  resolvers: [...a.resolvers, resolve],
                }
              : a,
          );
    changed();
  });
}

/**
 * Waits for a password for each of `asks` (one extraction's archives) at once, so "Use
 * for the others" answers them all; null when the person gives up on any.
 */
export async function askForAll(
  asks: readonly { file: string; wasWrong: boolean }[],
): Promise<string[] | null> {
  const given = await Promise.all(
    asks.map((ask) => askPassword(ask.file, ask.wasWrong)),
  );
  return given.every((password): password is string => password !== null)
    ? given
    : null;
}

/** The archive the dialog asks about now; null when none waits. */
export function currentAsk(): { file: string; wasWrong: boolean } | null {
  return shown;
}

export function useCurrentAsk(): { file: string; wasWrong: boolean } | null {
  return useSyncExternalStore(
    (listener) => {
      listeners.add(listener);
      return () => {
        listeners.delete(listener);
      };
    },
    () => shown,
  );
}

/** The password typed: for the archive asked about, or with `forOthers` every one waiting. */
export function answerPassword(password: string, forOthers: boolean): void {
  const answered = forOthers ? asks : asks.slice(0, 1);
  asks = forOthers ? [] : asks.slice(1);
  for (const ask of answered) {
    for (const resolve of ask.resolvers) resolve(password);
  }
  changed();
}

/** Cancel: every archive waiting is answered as tried. */
export function giveUpPasswords(): void {
  const waiting = asks;
  asks = [];
  for (const ask of waiting) {
    for (const resolve of ask.resolvers) resolve(null);
  }
  changed();
}

export function resetPasswordsForTests(): void {
  asks = [];
  changed();
}
