// E-1 (DESIGN §12): the IPC round trip for a window of 80 rows, measured in the page.
// Runs after the big-folder spec, so tab 1 holds 100,100 rows.
import type { Session } from "../webdriver";

export async function ipcRoundTrip(s: Session): Promise<void> {
  await s.setScriptTimeout(120_000);
  const times = await s.executeAsync<number[]>(`
    const done = arguments[arguments.length - 1];
    (async () => {
      const out = [];
      for (let i = 0; i < 1000; i++) {
        const started = performance.now();
        await window.__TAURI_INTERNALS__.invoke("listing_window", {
          request: { tab: 1, firstRow: i * 80, count: 80 },
        });
        out.push(performance.now() - started);
      }
      return out;
    })().then(done);
  `);
  times.sort((a, b) => a - b);
  const at = (q: number) =>
    times[Math.floor(q * (times.length - 1))] ?? Number.NaN;
  console.log(
    `      E-1 listing_window x${times.length}: p50 ${at(0.5).toFixed(2)} ms, p95 ${at(0.95).toFixed(2)} ms`,
  );
}
