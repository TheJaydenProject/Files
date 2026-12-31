// The words of Find duplicates… (DESIGN B-16).
import type { DuplicateSet } from "../../bindings";
import { formatSize } from "../../lib/format-size";

/** A set's heading: how many files, and the size of each. */
export function setTitle(set: DuplicateSet): string {
  return `${set.paths.length} files, ${formatSize(set.size, 1024)} each`;
}

/** A found file's path from the folder searched, as `sub\two.jpg`. */
export function shownPath(path: string, folder: string): string {
  const prefix = folder.endsWith("\\") ? folder : `${folder}\\`;
  return path.toLowerCase().startsWith(prefix.toLowerCase())
    ? path.slice(prefix.length)
    : path;
}

/** What was found: the sets, the room every copy but one of each takes, and the files
 * only in the cloud that were left out, since reading them would download them. */
export function foundText(
  sets: readonly DuplicateSet[],
  cloudOnly = 0,
  cloudFolders = 0,
): string {
  const counted = (n: number, what: string) =>
    n === 0
      ? []
      : [`${n.toLocaleString("en-US")} ${what}${n === 1 ? "" : "s"}`];
  const parts = [
    ...counted(cloudOnly, "file"),
    ...counted(cloudFolders, "folder"),
  ];
  if (parts.length === 0) return setsText(sets);
  const cloud =
    cloudOnly + cloudFolders === 1
      ? ` ${parts.join(" and ")} only in the cloud wasn't compared: reading it would download it.`
      : ` ${parts.join(" and ")} only in the cloud weren't compared: reading them would download them.`;
  return `${setsText(sets)}${cloud}`;
}

function setsText(sets: readonly DuplicateSet[]): string {
  if (sets.length === 0) return "No two files here have the same content.";
  const copies = sets.reduce((n, set) => n + set.paths.length - 1, 0);
  const bytes = sets.reduce(
    (n, set) => n + set.size * (set.paths.length - 1),
    0,
  );
  const what =
    sets.length === 1
      ? "1 set of files with the same content."
      : `${sets.length} sets of files with the same content.`;
  const room =
    copies === 1
      ? `The extra copy takes ${formatSize(bytes, 1024)}.`
      : `The extra copies take ${formatSize(bytes, 1024)}.`;
  return `${what} ${room}`;
}
