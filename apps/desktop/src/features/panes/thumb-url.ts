/**
 * A row's thumbnail (the files-thumb protocol, DESIGN 7.2), named by window, tab, listing
 * (its generation) and entry, never by path; `m` changes the URL when the file changes.
 */
export function thumbUrl(
  window: string,
  tab: number,
  generation: number,
  entry: number,
  px: number,
  modifiedMs: number,
): string {
  return `http://files-thumb.localhost/${encodeURIComponent(window)}/${tab}/${generation}/${entry}?size=${px}&m=${modifiedMs}`;
}
