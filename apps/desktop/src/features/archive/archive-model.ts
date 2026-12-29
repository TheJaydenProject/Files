// What the panes need to know of a place inside an archive (DESIGN 7.7:
// zip://C:\path\file.ext|inner\path, for every format).

const ARCHIVE_SCHEME = "zip://";

/** The archive's path and the folder inside it ("" at its top); null for other places. */
export function archiveParts(
  address: string,
): { file: string; inner: string } | null {
  if (!address.toLowerCase().startsWith(ARCHIVE_SCHEME)) return null;
  const rest = address.slice(ARCHIVE_SCHEME.length);
  const bar = rest.indexOf("|");
  return bar < 0
    ? { file: rest, inner: "" }
    : { file: rest.slice(0, bar), inner: rest.slice(bar + 1) };
}

export function isArchiveAddress(address: string): boolean {
  return archiveParts(address) !== null;
}
