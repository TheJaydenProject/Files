/** Where Tauri serves the `files-icon://` protocol on Windows. */
const ICONS = "http://files-icon.localhost";

/** Files whose icon is their own, as Explorer shows; files-shell serves only these. */
const OWN_ICON = new Set([".exe", ".ico", ".lnk"]);

/** The extension as Explorer reads it: from the last dot, "" when there's none. */
function extensionOf(name: string): string {
  const dot = name.lastIndexOf(".");
  return dot < 0 || dot === name.length - 1
    ? ""
    : name.slice(dot).toLowerCase();
}

/**
 * The icon of a row in `folder`, `size` pixels square (screen pixels, so it stays sharp
 * at 150 %): its type's icon, or its own for programs, icon files and shortcuts.
 */
export function iconUrl(
  row: { name: string; isDir: boolean; drive?: { letter: string } | null },
  folder: string,
  size: number,
): string {
  if (row.drive) return `${ICONS}/drive/${row.drive.letter}?size=${size}`;
  if (row.isDir) return `${ICONS}/folder?size=${size}`;
  const ext = extensionOf(row.name);
  if (OWN_ICON.has(ext)) {
    const path = folder.endsWith("\\")
      ? `${folder}${row.name}`
      : `${folder}\\${row.name}`;
    return `${ICONS}/path/${encodeURIComponent(path)}?size=${size}`;
  }
  return `${ICONS}/ext/${encodeURIComponent(ext)}?size=${size}`;
}
