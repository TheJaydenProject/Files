// The editor's folder pane (Alt+E, Part II "Text editor"): a folder's tree, with open
// folders' entries shown under them.

export interface FolderEntry {
  name: string;
  isDir: boolean;
}

export interface TreeRow {
  path: string;
  name: string;
  isDir: boolean;
  depth: number;
}

/** The header's title (Part II): the folder's name in capitals, `MY-PROJECT`. */
export function paneTitle(root: string): string {
  const parts = root.split("\\").filter((p) => p !== "");
  return (parts.at(-1) ?? root).toUpperCase();
}

/** A child's full path: its folder's and its name, `C:\` keeping its one backslash. */
export function childPath(folder: string, name: string): string {
  return folder.endsWith("\\") ? `${folder}${name}` : `${folder}\\${name}`;
}

/**
 * The rows the pane shows: the root's entries, and under each open folder (`open`, by
 * full path) its entries one level deeper, as far as they have been read (`entries`).
 */
export function flattenTree(
  root: string,
  open: ReadonlySet<string>,
  entries: ReadonlyMap<string, readonly FolderEntry[]>,
): TreeRow[] {
  const rows: TreeRow[] = [];
  const add = (folder: string, depth: number) => {
    for (const entry of entries.get(folder) ?? []) {
      const path = childPath(folder, entry.name);
      rows.push({ path, name: entry.name, isDir: entry.isDir, depth });
      if (entry.isDir && open.has(path)) add(path, depth + 1);
    }
  };
  add(root, 0);
  return rows;
}

/** Left: the row of the folder holding row `at`; -1 for a row at the top level. */
export function parentRow(rows: readonly TreeRow[], at: number): number {
  const depth = rows[at]?.depth ?? 0;
  for (let i = at - 1; i >= 0; i--) {
    if ((rows[i]?.depth ?? 0) < depth) return i;
  }
  return -1;
}

/** Ctrl+Shift+F's count, under the box: how many files hold the text. */
export function searchCount(count: number, limit: number): string {
  if (count === 0) return "No file holds it.";
  if (count >= limit) return `The first ${limit} files that hold it.`;
  return count === 1 ? "1 file holds it." : `${count} files hold it.`;
}

/** Up and Down: the next row within the list; -1 when there is none. */
export function stepRow(at: number, count: number, step: number): number {
  if (count === 0) return -1;
  return Math.min(count - 1, Math.max(0, at + step));
}
