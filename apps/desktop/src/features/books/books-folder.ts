// Books folder... (DESIGN `books.folder`): the folder typed, and the one "Use the folder
// shown" offers.

/**
 * A folder as typed: trimmed, without the quotes Explorer's "Copy as path" puts round it
 * (final review B-15); null for nothing, which is Files' own folder.
 */
export function typedFolder(text: string): string | null {
  let folder = text.trim();
  if (folder.length >= 2 && folder.startsWith('"') && folder.endsWith('"')) {
    folder = folder.slice(1, -1).trim();
  }
  return folder === "" ? null : folder;
}

/** A folder a pane showed, and when it last did (the recent folders' list). */
export interface ShownFolder {
  folder: string;
  lastMs: number;
}

/**
 * What "Use the folder shown" offers, worked out as Books folder... opens: the shelf fills
 * the active pane, so the other pane's folder when it's a local one, else the local folder
 * shown last; "" when there's none (final review B-I2: it was always greyed).
 */
// SIMPLIFICATION: "shown last" is the recent folders' list, every pane's; the active
// pane's own history isn't kept apart. Upgrade: a per-pane history, if one is kept later.
export function folderToOffer(
  other: string | null,
  recents: readonly ShownFolder[],
  isLocal: (address: string) => boolean,
): string {
  if (other !== null && isLocal(other)) return other;
  const local = recents
    .filter((r) => isLocal(r.folder))
    .sort((a, b) => b.lastMs - a.lastMs);
  return local[0]?.folder ?? "";
}
