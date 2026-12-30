// The remote edit round trip's words (DESIGN 9.4 and Part II "Remote folders").

/** An edited copy's state, as the Cache dialog lists it. */
export function editStateWords(state: string, tries: number): string {
  if (state === "clean") return "Uploaded";
  if (state === "uploading") return "Uploading…";
  if (state === "failed") return `Upload failed (try ${tries})`;
  return "Changed here, not uploaded";
}

/** Delete here on a copy whose changes haven't gone up asks first (Part II). */
export function discardQuestion(state: string): string | null {
  return state === "clean"
    ? null
    : "Its changes are lost. Delete it here anyway?";
}

/** A button repeated on every row ("Remove") with its row's name, so a screen reader
 * tells them apart: "Remove Home box". */
export function rowLabel(verb: string, name: string): string {
  return `${verb} ${name}`;
}

/** A row's address in a remote folder. Its name goes in as an address shows names (Rust's
 * Address::display): %, \ and control characters as %xx, so Rust reads back the same name. */
export function remoteChild(folder: string, name: string): string {
  const shown = [...name]
    .map((c) =>
      c === "%" || c === "\\" || /\p{Cc}/u.test(c)
        ? [...new TextEncoder().encode(c)]
            .map((b) => `%${b.toString(16).toUpperCase().padStart(2, "0")}`)
            .join("")
        : c,
    )
    .join("");
  return `${folder.replace(/\/+$/, "")}/${shown}`;
}
