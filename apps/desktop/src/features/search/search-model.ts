// What the panes need to know of a search's results (DESIGN Part II "Search").

const SEARCH_SCHEME = "search://";

/** A search's results, the place `search://<id>` (DESIGN 7.7). */
export function isSearchAddress(address: string): boolean {
  return address.toLowerCase().startsWith(SEARCH_SCHEME);
}

/** Where a row's entry is: in the pane's folder, or a search result in its own. */
export function rowPath(
  address: string,
  row: { name: string; folder: string | null },
): string {
  const folder = row.folder ?? address;
  return folder.endsWith("\\")
    ? `${folder}${row.name}`
    : `${folder}\\${row.name}`;
}

/**
 * A result's full path as the folder it is in and its name, to show it there; a drive's
 * root keeps its backslash ("C:\"). Null for a root itself.
 */
export function splitPath(
  path: string,
): { folder: string; name: string } | null {
  const at = path.lastIndexOf("\\");
  const name = path.slice(at + 1);
  if (at < 0 || name === "") return null;
  const folder = path.slice(0, at);
  return { folder: folder.endsWith(":") ? `${folder}\\` : folder, name };
}
