// Hooks for the end-to-end specs (apps/desktop/e2e); main.tsx installs them only in a
// build made with VITE_E2E=1, and every other build leaves this file out.

export interface FilesTestHooks {
  /** Every performance mark, by name: listing:open, listing:first-rows, listing:sorted. */
  marks(): Record<string, number>;
  /**
   * Sends a keydown every `intervalMs` for `ms`, as a held key repeats, and returns
   * the time between the frames drawn meanwhile.
   */
  holdKey(key: string, ms: number, intervalMs: number): Promise<number[]>;
}

declare global {
  interface Window {
    __filesTest?: FilesTestHooks;
  }
}

export function installTestHooks(): void {
  window.__filesTest = {
    marks: () =>
      Object.fromEntries(
        performance.getEntriesByType("mark").map((m) => [m.name, m.startTime]),
      ),
    holdKey: (key, ms, intervalMs) =>
      new Promise((resolve) => {
        const gaps: number[] = [];
        let last = performance.now();
        let isHolding = true;
        const onFrame = (now: number) => {
          gaps.push(now - last);
          last = now;
          if (isHolding) requestAnimationFrame(onFrame);
        };
        requestAnimationFrame(onFrame);
        const repeat = setInterval(() => {
          window.dispatchEvent(
            new KeyboardEvent("keydown", { key, code: key, bubbles: true }),
          );
        }, intervalMs);
        setTimeout(() => {
          clearInterval(repeat);
          isHolding = false;
          // The first gap runs from the call, not from a frame.
          resolve(gaps.slice(1));
        }, ms);
      }),
  };
}
