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

/** The folder an archive is in, for a place inside it; any other place as it is. */
export function archiveFolder(address: string): string {
  const archive = archiveParts(address);
  if (archive === null) return address;
  const cut = archive.file.lastIndexOf("\\");
  // A drive's root keeps its backslash ("C:\"); a share's root has none.
  return /^[A-Za-z]:$/.test(archive.file.slice(0, cut))
    ? archive.file.slice(0, cut + 1)
    : archive.file.slice(0, cut);
}

const grouped = new Intl.NumberFormat("en-US");

/** "1 item", "3 items". */
export function itemsWord(count: number): string {
  return count === 1 ? "1 item" : `${grouped.format(count)} items`;
}

/** Extract to…'s label (Part II `archive.extractTo`): "Extract 3 items to". */
export function extractToLabel(count: number | null): string {
  return count === null ? "Extract to" : `Extract ${itemsWord(count)} to`;
}

/**
 * The endings Enter opens as a folder, as files-archive's `is_archive_name` lists them:
 * a .docx or .jar (zips too) opens in its own program, and RAR isn't read yet.
 */
const ARCHIVE_ENDINGS = [
  ".zip",
  ".7z",
  ".tar",
  ".gz",
  ".tgz",
  ".xz",
  ".txz",
  ".zst",
  ".tzst",
  ".bz2",
  ".tbz2",
  ".tbz",
];

/** Whether Extract offers itself for a file of this name: one Enter opens as a folder. */
export function isArchiveName(name: string): boolean {
  const lower = name.toLowerCase();
  return ARCHIVE_ENDINGS.some(
    (ending) => lower.length > ending.length && lower.endsWith(ending),
  );
}

/**
 * The name a one-click archive of the item `name` takes, before its ending: a file's
 * name without its last extension, a folder's whole name.
 */
export function compressName(name: string, isDir: boolean): string {
  const dot = name.lastIndexOf(".");
  return isDir || dot <= 0 ? name : name.slice(0, dot);
}
