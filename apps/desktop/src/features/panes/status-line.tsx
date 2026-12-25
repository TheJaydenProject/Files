import type { DriveDto, ListingDelta_Serialize } from "../../bindings";
import { formatSize } from "../../lib/format-size";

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
}: {
  delta: ListingDelta_Serialize | null;
  filter: string;
  isPc: boolean;
  /** The drive of a local folder, for the drive bar; null elsewhere. */
  drive: DriveDto | null;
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
