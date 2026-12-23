import type { Keymap } from "./keymap";
import { chordFromEvent, formatSequence, type KeyEventLike } from "./keys";
import type { Area } from "./registry";

/** How long the first chord of a sequence waits for the next one (DESIGN 7.6). */
export const CHORD_TIMEOUT_MS = 1500;

export interface Dispatcher {
  /** Runs the command a key press completes; true when the press was used. */
  handle(e: KeyEventLike, area: Area, inField: boolean): boolean;
}

export function createDispatcher(
  keymap: Keymap,
  run: (id: string) => void,
  now: () => number = () => performance.now(),
): Dispatcher {
  let pending: { area: Area; keys: string; at: number } | null = null;
  return {
    handle(e, area, inField) {
      const chord = chordFromEvent(e);
      // Modifier presses and IME input neither act nor cancel a pending chord.
      if (chord === null) return false;
      const time = now();
      const started =
        pending !== null &&
        pending.area === area &&
        time - pending.at <= CHORD_TIMEOUT_MS
          ? pending
          : null;
      pending = null;
      const keys = formatSequence([chord]);
      const sequence = started === null ? keys : `${started.keys} ${keys}`;
      const id = keymap.lookup(area, sequence);
      if (id !== undefined) {
        // While typing, only commands that ask for it fire; the field keeps the key.
        if (inField && !keymap.inFields(id)) return false;
        run(id);
        return true;
      }
      if (!inField && keymap.isPrefix(area, sequence)) {
        pending = { area, keys: sequence, at: time };
        return true;
      }
      // A second chord that completes nothing ends the sequence without acting alone.
      return started !== null;
    },
  };
}
