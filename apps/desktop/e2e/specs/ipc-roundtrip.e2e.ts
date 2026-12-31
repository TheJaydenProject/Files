// E-1 (DESIGN §12): the IPC round trip for a window of 80 rows, measured in the page.
// Runs after the big-folder spec, and times its listing: the tab with a 99,991st row.
import type { Session } from "../webdriver";

export async function ipcRoundTrip(s: Session): Promise<void> {
  await s.setScriptTimeout(120_000);
  const times = await s.executeAsync<number[] | string>(`
    const done = arguments[arguments.length - 1];
    (async () => {
      const invoke = window.__TAURI_INTERNALS__.invoke;
      let tab = null;
      for (let t = 0; t < 64 && tab === null; t++) {
        try {
          const window = await invoke("listing_window", {
            request: { tab: t, firstRow: 99990, count: 1 },
          });
          if (window.rows.length === 1) tab = t;
        } catch {
          // No such tab.
        }
      }
      if (tab === null) throw "no tab holds 100,000 rows";
      const out = [];
      for (let i = 0; i < 1000; i++) {
        const started = performance.now();
        await invoke("listing_window", {
          request: { tab, firstRow: i * 80, count: 80 },
        });
        out.push(performance.now() - started);
      }
      return out;
    })().then(done, (e) => done(JSON.stringify(e)));
  `);
  if (!Array.isArray(times)) throw new Error(`listing_window failed: ${times}`);
  times.sort((a, b) => a - b);
  const at = (q: number) =>
    times[Math.floor(q * (times.length - 1))] ?? Number.NaN;
  console.log(
    `      E-1 listing_window x${times.length}: p50 ${at(0.5).toFixed(2)} ms, p95 ${at(0.95).toFixed(2)} ms`,
  );
}
