/** A player that can be paused. */
export interface Pausable {
  paused: boolean;
  pause(): void;
}

/**
 * Pauses `media` when nobody can see it (13A fix X3): the window hid to the tray, or the
 * panel's pane tab or window tab isn't shown, which keeps it mounted but laid out at no
 * size. True when it did.
 */
export function pauseIfUnseen(
  media: Pausable,
  seen: { isWindowShown: boolean; isOnScreen: boolean },
): boolean {
  if (media.paused || (seen.isWindowShown && seen.isOnScreen)) return false;
  media.pause();
  return true;
}
