import { expect, test } from "bun:test";
import { pauseIfUnseen } from "./media-pause";

function player(isPaused: boolean) {
  const calls: string[] = [];
  return {
    calls,
    media: {
      paused: isPaused,
      pause: () => calls.push("pause"),
    },
  };
}

test("preview sound stops when nobody can see the player (13A fix X3)", () => {
  // The window hid to the tray, or the panel's pane tab or window tab isn't shown.
  for (const seen of [
    { isWindowShown: false, isOnScreen: true },
    { isWindowShown: true, isOnScreen: false },
    { isWindowShown: false, isOnScreen: false },
  ]) {
    const playing = player(false);
    expect(pauseIfUnseen(playing.media, seen)).toBe(true);
    expect(playing.calls).toEqual(["pause"]);
  }
  // Seen, or already paused: left alone.
  const seen = player(false);
  expect(
    pauseIfUnseen(seen.media, { isWindowShown: true, isOnScreen: true }),
  ).toBe(false);
  expect(seen.calls).toEqual([]);
  const paused = player(true);
  expect(
    pauseIfUnseen(paused.media, { isWindowShown: false, isOnScreen: false }),
  ).toBe(false);
  expect(paused.calls).toEqual([]);
});
