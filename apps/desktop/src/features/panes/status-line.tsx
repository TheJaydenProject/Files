import type { DriveDto, ListingDelta_Serialize } from "../../bindings";
import { formatSize } from "../../lib/format-size";
import { ZOOM_MAX, ZOOM_MIN, ZOOM_STEP } from "./zoom";

const grouped = new Intl.NumberFormat("en-US");

function counted(n: number, one: string, many: string): string {
  return `${grouped.format(n)} ${n === 1 ? one : many}`;
}

/** "3 folders  23 files  205 KB": two spaces between the parts (DESIGN Part II). */
export function statusText(
  d: Pick<ListingDelta_Serialize, "folders" | "files" | "bytes">,
): string {
  const folders = counted(d.folders, "folder", "folders");
  const files = counted(d.files, "file", "files");
  return `${folders}  ${files}  ${formatSize(d.bytes, 1024)}`;
}

/** This PC's line: its rows are drives, not folders. */
export function pcStatusText(drives: number): string {
  return counted(drives, "drive", "drives");
}

/** The drive bar's words: the drive and its free space, "C: 146 GB" (DESIGN Part II). */
export function driveBarText(drive: Pick<DriveDto, "letter" | "free">): string {
  return `${drive.letter}: ${formatSize(drive.free, 1024)}`;
}

export function StatusLine({
  delta,
  filter,
  isPc,
  drive,
  zoom,
  onZoom,
}: {
  delta: ListingDelta_Serialize | null;
  filter: string;
  isPc: boolean;
  /** The drive of a local folder, for the drive bar; null elsewhere. */
  drive: DriveDto | null;
  /** The pane's zoom in percent, for its widget (DESIGN Part II). */
  zoom: number;
  onZoom(zoom: number): void;
}) {
  const full =
    drive === null || drive.total === 0
      ? 0
      : Math.round(((drive.total - drive.free) / drive.total) * 100);
  return (
    <footer className="pane-status">
      <span className="pane-status-text">
        {delta === null
          ? ""
          : isPc
            ? pcStatusText(delta.total)
            : statusText(delta)}
        {delta !== null && filter !== "" && (
          <span className="pane-status-filter">
            {`  Filter: ${filter} (${grouped.format(delta.rowsInView)} shown)`}
          </span>
        )}
        {delta !== null && !delta.done && (
          <span className="pane-status-busy">{"  "}Reading…</span>
        )}
      </span>
      {/* The same steps as Ctrl+= and Ctrl+-. */}
      <span className="pane-zoom">
        <span className="pane-zoom-icon" aria-hidden="true">
          {"\uE71E"}
        </span>
        <span className="pane-zoom-value">{zoom}%</span>
        <input
          type="range"
          className="pane-zoom-slider"
          aria-label="Pane zoom"
          aria-valuetext={`${zoom}%`}
          min={ZOOM_MIN}
          max={ZOOM_MAX}
          step={ZOOM_STEP}
          value={zoom}
          onChange={(e) => onZoom(Number(e.target.value))}
        />
      </span>
      {drive !== null && drive.total > 0 && (
        <span className="pane-drive" title={`${full}% full`}>
          {driveBarText(drive)}
          <span className="pane-drive-bar" aria-hidden="true">
            <span className="pane-drive-fill" style={{ width: `${full}%` }} />
          </span>
        </span>
      )}
    </footer>
  );
}
