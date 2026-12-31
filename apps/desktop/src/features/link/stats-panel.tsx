/** The host's numbers, as its stats carry them. */
export interface HostStats {
  rttMs: number;
  fps: number;
  kbps: number;
  encodeMs: number;
}

/** This window's decoder numbers. */
export interface ViewerStats {
  decodeMs: number;
  fps: number;
}

const ms = (value: number) => `${value.toFixed(1)} ms`;

/** The delay details (`Ctrl+Shift+D`, DESIGN 7.9): round trip, frame rate, bitrate, and
 * the time each side spends on a frame. */
export function StatsPanel({
  host,
  viewer,
}: {
  host: HostStats | null;
  viewer: ViewerStats;
}) {
  return (
    <dl className="link-stats" aria-label="Delay details">
      <dt>Round trip</dt>
      <dd>{host === null ? "…" : `${host.rttMs} ms`}</dd>
      <dt>Sent</dt>
      <dd>
        {host === null
          ? "…"
          : `${host.fps} frames a second, ${host.kbps.toLocaleString("en-US")} kbit/s`}
      </dd>
      <dt>Shown</dt>
      <dd>{`${viewer.fps} frames a second`}</dd>
      <dt>Encoding</dt>
      <dd>{host === null ? "…" : ms(host.encodeMs)}</dd>
      <dt>Decoding</dt>
      <dd>{ms(viewer.decodeMs)}</dd>
    </dl>
  );
}
