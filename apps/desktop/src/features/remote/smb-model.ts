// SMB shares' words and addresses (DESIGN Part II "Dialogs > Remotes": smb.signin,
// smb.map, smb.ask).

/** `\\server\share\…` split into its parts; null for a path that isn't a share's. */
function uncParts(address: string): string[] | null {
  if (!address.startsWith("\\\\")) return null;
  return address
    .slice(2)
    .split("\\")
    .filter((p) => p !== "");
}

const DAV = /^https?:\/\/(?:[^@/]*@)?(\[[^\]]+\]|[^:/]+)(?::\d+)?(\/.*)?$/i;

/** smb.map's first line: "<share> is on <server>." A WebDAV place names its folder. */
export function shareLine(place: string): string {
  const dav = DAV.exec(place);
  if (dav !== null) {
    const folder = (dav[2] ?? "/")
      .split("/")
      .filter((p) => p !== "")
      .at(-1);
    return `${folder ?? "/"} is on ${dav[1]}.`;
  }
  const parts = uncParts(place);
  if (parts === null || parts.length < 2) return "";
  return `${parts[1]} is on ${parts[0]}.`;
}

/** Map to a drive letter works on shares and, through Windows' WebClient, WebDAV places. */
export function isMappable(address: string): boolean {
  return isUncAddress(address) || DAV.test(address);
}

/** smb.ask: "Disconnect M: anyway?", warning of unsaved changes when files are open. */
export function askDisconnect(letter: string, hasOpenFiles: boolean): string {
  return hasOpenFiles
    ? `Disconnect ${letter} anyway? Unsaved changes in its open files are lost.`
    : `Disconnect ${letter} anyway?`;
}

/** The drive a pane's address is on ("M:"); null for a share's path. */
export function driveLetterOf(address: string): string | null {
  const match = /^([a-z]):/i.exec(address);
  return match === null ? null : `${match[1]?.toUpperCase()}:`;
}

export function isUncAddress(address: string): boolean {
  return uncParts(address) !== null;
}

/** The server of a share's path; null for any other path. */
export function serverOf(address: string): string | null {
  return uncParts(address)?.[0] ?? null;
}
