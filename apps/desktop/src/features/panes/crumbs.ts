import { archiveParts } from "../archive/archive-model";
import { isSearchAddress } from "../search/search-model";

/** This PC's address, as Rust writes it (files-core `Address::Pc`). */
export const PC_ADDRESS = "pc://This PC";

/** The Recycle Bin's address, as Rust writes it (files-core `Address::Bin`, B-17). */
export const BIN_ADDRESS = "bin://Recycle Bin";

/** The Captures place's address, as Rust writes it (files-core `Address::Captures`). */
export const CAPTURES_ADDRESS = "captures://Captures";

/** The Books shelf's address, as Rust writes it (files-core `Address::Books`). */
export const BOOKS_ADDRESS = "books://Books";

/** One segment of a pane's breadcrumb trail. */
export interface Crumb {
  label: string;
  /** The folder it opens: the address up to and including this segment. */
  address: string;
}

/**
 * The breadcrumb trail of an address in Rust's display form (`C:\Users\u` or
 * `\\server\share\x`): the root first, then one crumb per folder. An address of any
 * other kind is one crumb.
 */
export function crumbs(address: string): Crumb[] {
  if (address === "") return [];
  if (address === PC_ADDRESS) return [{ label: "This PC", address }];
  if (isSearchAddress(address)) return [{ label: "Search results", address }];
  if (address === BIN_ADDRESS) return [{ label: "Recycle Bin", address }];
  if (address === CAPTURES_ADDRESS) return [{ label: "Captures", address }];
  if (address === BOOKS_ADDRESS) return [{ label: "Books", address }];
  // Inside an archive: the archive's own folders, the archive, then its folders inside.
  const archive = archiveParts(address);
  if (archive !== null) {
    const top = `zip://${archive.file}|`;
    const outside = crumbs(archive.file);
    const trail: Crumb[] = [
      ...outside.slice(0, -1),
      { label: outside.at(-1)?.label ?? archive.file, address: top },
    ];
    let inner = "";
    for (const name of archive.inner.split("\\").filter((n) => n !== "")) {
      inner = inner === "" ? name : `${inner}\\${name}`;
      trail.push({ label: name, address: `${top}${inner}` });
    }
    return trail;
  }
  const drive = /^([A-Za-z]:)\\?(.*)$/.exec(address);
  const share = /^(\\\\[^\\]+\\[^\\]+)\\?(.*)$/.exec(address);
  const match = drive ?? share;
  if (match === null) return [{ label: address, address }];
  const root = match[1] ?? "";
  // A drive's root keeps its backslash ("C:\"); a share's root has none.
  const trail: Crumb[] = [
    { label: root, address: drive === null ? root : `${root}\\` },
  ];
  let path = root;
  for (const name of (match[2] ?? "").split("\\").filter((n) => n !== "")) {
    path = `${path}\\${name}`;
    trail.push({ label: name, address: path });
  }
  return trail;
}
