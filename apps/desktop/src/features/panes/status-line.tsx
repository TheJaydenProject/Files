import type { ListingDelta_Serialize } from "../../bindings";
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

export function StatusLine({
  delta,
  filter,
}: {
  delta: ListingDelta_Serialize | null;
  filter: string;
}) {
  return (
    <footer className="pane-status">
      {delta === null ? "" : statusText(delta)}
      {delta !== null && filter !== "" && (
        <span className="pane-status-filter">
          {`  Filter: ${filter} (${grouped.format(delta.rowsInView)} shown)`}
        </span>
      )}
      {delta !== null && !delta.done && (
        <span className="pane-status-busy">{"  "}Reading…</span>
      )}
    </footer>
  );
}
