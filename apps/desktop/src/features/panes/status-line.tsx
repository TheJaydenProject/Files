import type {
  DriveDto,
  GitLine_Serialize,
  ListingDelta_Serialize,
  SelectedCounts,
} from "../../bindings";
import { formatSize } from "../../lib/format-size";
import { ZOOM_MAX, ZOOM_MIN, ZOOM_STEP } from "./zoom";

const grouped = new Intl.NumberFormat("en-US");

function counted(n: number, one: string, many: string): string {
  return `${grouped.format(n)} ${n === 1 ? one : many}`;
}

/**
 * "0 / 3 folders  1 / 23 files  3.96 KB / 205 KB": selected over total, two spaces
 * between the parts (DESIGN Part II).
 */
export function statusText(
  total: Pick<ListingDelta_Serialize, "folders" | "files" | "bytes">,
  selected: SelectedCounts,
): string {
  const of = (chosen: number, all: number, one: string, many: string) =>
    `${grouped.format(chosen)} / ${counted(all, one, many)}`;
  const folders = of(selected.folders, total.folders, "folder", "folders");
  const files = of(selected.files, total.files, "file", "files");
  const bytes = `${formatSize(selected.bytes, 1024)} / ${formatSize(total.bytes, 1024)}`;
  return `${folders}  ${files}  ${bytes}`;
}

/** This PC's line: its rows are drives, not folders. */
export function pcStatusText(drives: number): string {
  return counted(drives, "drive", "drives");
}

/** The drive bar's words: the drive and its free space, "C: 146 GB" (DESIGN Part II). */
export function driveBarText(drive: Pick<DriveDto, "letter" | "free">): string {
  return `${drive.letter}: ${formatSize(drive.free, 1024)}`;
}

/**
 * The git words (DESIGN Part II "Git overlays"): the branch, a green tick and "clean"
 * when nothing changed, then how the branch stands against its upstream and the
 * conflicts; a repository that couldn't be read says so, with why on hover.
 */
export function gitWords(line: GitLine_Serialize): {
  branch: string;
  isClean: boolean;
  rest: string;
  title: string;
} {
  if (line.note !== null) {
    return {
      branch: "Couldn't read the git state",
      isClean: false,
      rest: "",
      title: line.note,
    };
  }
  const after = [line.tracking, line.conflicts].filter(
    (words): words is string => words !== null,
  );
  const lead = line.clean ? `${line.branch}: clean` : line.branch;
  return {
    branch: line.branch,
    isClean: line.clean,
    rest: after.join("  "),
    title: [lead, ...after].join(". "),
  };
}

/** The zoom widget's value: the picture size in icon views ("128", Part II), else the percent. */
export function zoomLabel(zoom: number, iconSize: number | null): string {
  return iconSize === null ? `${zoom}%` : String(iconSize);
}

export function StatusLine({
  delta,
  selected,
  filter,
  isPc,
  drive,
  noBin,
  zoom,
  iconSize,
  onZoom,
}: {
  delta: ListingDelta_Serialize | null;
  /** What is selected: the cursor's row, or the rows chosen. */
  selected: SelectedCounts;
  filter: string;
  isPc: boolean;
  /** The drive of a local folder, for the drive bar; null elsewhere. */
  drive: DriveDto | null;
  /** Why nothing here can go to the recycle bin; null when it can. */
  noBin: string | null;
  /** The pane's zoom in percent, for its widget (DESIGN Part II). */
  zoom: number;
  /** In icon views, the pictures' size in pixels, which the widget shows instead. */
  iconSize: number | null;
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
            : statusText(delta, selected)}
        {delta !== null && filter !== "" && (
          <span className="pane-status-filter">
            {`  Filter: ${filter} (${grouped.format(delta.rowsInView)} shown)`}
          </span>
        )}
        {delta !== null && !delta.done && (
          <span className="pane-status-busy">{"  "}Reading…</span>
        )}
      </span>
      {delta?.git != null && <GitPart line={delta.git} />}
      {/* The same steps as Ctrl+= and Ctrl+-. */}
      <span className="pane-zoom">
        <span className="pane-zoom-icon" aria-hidden="true">
          {"\uE71E"}
        </span>
        <span className="pane-zoom-value">{zoomLabel(zoom, iconSize)}</span>
        <input
          type="range"
          className="pane-zoom-slider"
          aria-label="Pane zoom"
          aria-valuetext={
            iconSize === null ? `${zoom}%` : `${iconSize} pixel pictures`
          }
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
      {noBin !== null && (
        <span className="pane-status-chip" title={noBin}>
          No recycle bin
        </span>
      )}
    </footer>
  );
}

/** The repository's branch and state, after the counts. */
function GitPart({ line }: { line: GitLine_Serialize }) {
  const words = gitWords(line);
  return (
    <span className="pane-git" title={words.title}>
      <span className="pane-git-branch">{words.branch}</span>
      {words.isClean && (
        <>
          <span className="pane-git-tick" aria-hidden="true">
            {"\uE73E"}
          </span>
          clean
        </>
      )}
      {words.rest !== "" && <span className="pane-git-rest">{words.rest}</span>}
    </span>
  );
}
