// Animated stills in the viewer (DESIGN Part II): play speed, frame steps, and how long
// a frame stays.

/** The play speeds, slowest first: the toolbar's Speed button cycles through them. */
export const SPEEDS: readonly number[] = [0.25, 0.5, 1, 2, 4];

/** The Speed button: the next speed, round to the slowest after the fastest. */
export function cycleSpeed(speed: number): number {
  const at = SPEEDS.indexOf(speed);
  return SPEEDS[(at + 1) % SPEEDS.length] ?? 1;
}

/** `[` and `]`: one speed slower or faster, staying at either end. */
export function stepSpeed(speed: number, way: "slower" | "faster"): number {
  const at = Math.max(0, SPEEDS.indexOf(speed));
  const next = way === "faster" ? at + 1 : at - 1;
  return SPEEDS[Math.min(Math.max(next, 0), SPEEDS.length - 1)] ?? speed;
}

/** "0.25x", "2x". */
export function speedLabel(speed: number): string {
  return `${speed}x`;
}

/** `,` and `.`: the frame before or after, round past either end. */
export function stepFrame(
  index: number,
  count: number,
  way: "back" | "forward",
): number {
  if (count <= 0) return 0;
  const step = way === "forward" ? 1 : -1;
  return (index + step + count) % count;
}

/** Frames asking for this little are drawn at 100 ms, as browsers draw GIFs. */
const FASTEST_ASKED_MS = 10;
const STAND_IN_MS = 100;

/** How long a frame of `durationMicros` (ImageDecoder's unit) stays at `speed`. */
export function frameDelayMs(durationMicros: number, speed: number): number {
  const asked = durationMicros / 1000;
  const own = asked <= FASTEST_ASKED_MS ? STAND_IN_MS : asked;
  return Math.round(own / speed);
}
