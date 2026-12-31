// Budgets v1.0 measured over on the reference PC, and ruled on (DESIGN 3.3): the
// reference PC holds each to its v1 number plus 10 % and prints DESIGN's target beside it,
// so a quiet run passes and a new regression still fails (review B-6). The numbers are
// v1.0's worst runs, from DESIGN 3.3's measured paragraph.

export interface KnownMiss {
  /** DESIGN's budget. */
  target: number;
  /** v1.0's worst measured run. */
  v1: number;
  unit: string;
}

export const KNOWN_MISSES = {
  /** NFR-1: launch to the first folder painted. */
  coldStartMs: { target: 400, v1: 837, unit: "ms" },
  /** NFR-2: a window opened by a launch while Files runs, the median. */
  launchWindowMedianMs: { target: 150, v1: 171, unit: "ms" },
  /** NFR-5: WebView2's private bytes, idle with three tabs in each pane. */
  webviewMb: { target: 200, v1: 254, unit: "MB" },
} as const satisfies Record<string, KnownMiss>;

/** Whether `measured` is within v1's number plus 10 %, and how to say so. */
export function knownMiss(
  measured: number,
  budget: KnownMiss,
): { isWithin: boolean; text: string } {
  const limit = Math.round(budget.v1 * 1.1);
  return {
    isWithin: measured <= limit,
    text: `${measured} ${budget.unit} (≤ ${limit}: v1's ${budget.v1} ${budget.unit} plus 10 %; DESIGN's target is ${budget.target} ${budget.unit}, a known miss)`,
  };
}
