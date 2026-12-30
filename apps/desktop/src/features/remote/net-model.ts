// The Connect dialog's words and checks (DESIGN Part II "Dialogs > Remotes", net.dialog).

export type ConnKind = "ssh" | "smb" | "webdav" | "link";

export interface ConnectTarget {
  kind: ConnKind;
  host: string;
  user: string;
  port?: number | null;
}

export interface ConnectForm {
  kind: ConnKind;
  host: string;
  user: string;
  name: string;
}

/** The first field's label: "Host" for SSH, "Address" for WebDAV and SMB, "Id" for Link. */
export function firstFieldLabel(kind: ConnKind): string {
  if (kind === "ssh") return "Host";
  if (kind === "link") return "Id";
  return "Address";
}

export function firstFieldPlaceholder(kind: ConnKind): string {
  if (kind === "ssh") return "server.example.com";
  if (kind === "webdav") return "https://server.example.com/files";
  if (kind === "smb") return "\\\\server\\share";
  return "Pick above or type";
}

/** Connect / "Save and connect"; a Link PC opens instead. */
export function connectButtonText(kind: ConnKind, save: boolean): string {
  if (kind === "link") return save ? "Save and open" : "Open";
  return save ? "Save and connect" : "Connect";
}

export function duplicateNameMessage(name: string): string {
  return `A connection named "${name}" is already there.`;
}

const HTTP = /^https?:\/\//i;

/** The address a pane opens for the form: ssh://user@host:port (no folder: the home
 * folder, which the server names once connected), the WebDAV address as typed, or a
 * share's UNC path. */
export function connectAddress(target: ConnectTarget): string {
  const host = target.host.trim();
  if (target.kind === "ssh") {
    const user = target.user.trim();
    const port = target.port == null ? "" : `:${target.port}`;
    return `ssh://${user === "" ? "" : `${user}@`}${host}${port}`;
  }
  if (target.kind === "smb") {
    const bare = host
      .replace(/^smb:\/\//i, "")
      .replace(/\//g, "\\")
      .replace(/^\\+/, "")
      .replace(/\\+$/, "");
    return `\\\\${bare}`;
  }
  return host;
}

/** What is wrong with the form, or null when it can go: the rules config.toml keeps,
 * checked before anything connects, and a unique name when saving. */
export function checkConnectForm(
  form: ConnectForm,
  saved: readonly { name: string }[],
  save: boolean,
): string | null {
  const host = form.host.trim();
  if (host === "") {
    return form.kind === "ssh"
      ? "Type a host."
      : form.kind === "link"
        ? "Type an id."
        : "Type an address.";
  }
  if (form.kind === "ssh" && /\s/.test(host)) {
    return "A host is a name or address with no spaces.";
  }
  if (form.kind === "webdav" && !HTTP.test(host)) {
    return "A WebDAV address begins https:// or http://.";
  }
  if (save) {
    const name = form.name.trim();
    if (name === "") return "Give it a name to save it.";
    const taken = saved.some(
      (c) => c.name.trim().toLowerCase() === name.toLowerCase(),
    );
    if (taken) return duplicateNameMessage(name);
  }
  return null;
}
