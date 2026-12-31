// The Connect dialog's words and checks (DESIGN Part II "Dialogs > Remotes", net.dialog),
// and the cache's words (net.cache).
import { formatSize } from "../../lib/format-size";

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

/** The Link relay row (Part II net.dialog): what the relay does, and an example. */
export const LINK_RELAY_HELP =
  "A relay you run reaches PCs off this network. It connects PCs of one account. End-to-end encrypted.";
export const LINK_RELAY_PLACEHOLDER = "wss://relay.example.net";

/** Whether the kind asks for a user name: a Link PC doesn't. */
export function asksUser(kind: ConnKind): boolean {
  return kind !== "link";
}

const MINUTE_MS = 60_000;
const HOUR_MS = 60 * MINUTE_MS;
const DAY_MS = 24 * HOUR_MS;

/** The cache-age chip (Part II): "Cached 3 days ago". */
export function cacheAge(fetchedMs: number, nowMs: number): string {
  const age = Math.max(0, nowMs - fetchedMs);
  const count = (n: number, unit: string) =>
    `Cached ${n} ${unit}${n === 1 ? "" : "s"} ago`;
  if (age >= DAY_MS) return count(Math.floor(age / DAY_MS), "day");
  if (age >= HOUR_MS) return count(Math.floor(age / HOUR_MS), "hour");
  if (age >= MINUTE_MS) return count(Math.floor(age / MINUTE_MS), "minute");
  return "Cached just now";
}

/** How long ago `ms` was, after "Last": "just now", "2 minutes ago", "3 days ago". */
function ago(ms: number, nowMs: number): string {
  return cacheAge(ms, nowMs).replace(/^Cached /, "");
}

/** The Cache dialog's cleanup line (Part II): "Last …, removed … (size). Next …". */
export function cacheReport(
  last: { atMs: number; removed: number; bytes: number; nextMs: number } | null,
  nowMs: number,
): string {
  if (last === null) return "Not run yet.";
  const files = `${last.removed} file${last.removed === 1 ? "" : "s"}`;
  const wait = Math.max(0, last.nextMs - nowMs);
  const next =
    wait < MINUTE_MS
      ? "in under a minute"
      : wait < HOUR_MS
        ? `in ${Math.floor(wait / MINUTE_MS)} minute${wait < 2 * MINUTE_MS ? "" : "s"}`
        : `in ${Math.floor(wait / HOUR_MS)} hour${wait < 2 * HOUR_MS ? "" : "s"}`;
  return `Last ${ago(last.atMs, nowMs)}, removed ${files} (${formatSize(last.bytes, 1024)}). Next ${next}.`;
}

/** A place on a server Files connects to: SSH, or WebDAV's plain https:// and http://
 * addresses. SMB shares read as Windows folders of their own. */
export function isRemoteAddress(address: string): boolean {
  return /^(ssh|https?):\/\//i.test(address);
}

/** Both keys of a changed host key, from the error connecting gave (its detail holds
 * "Old key: …" and "New key: …" lines); null for any other error. */
export function hostKeyChange(error: {
  code: string;
  message: string;
  detail?: string | null;
}): { oldKey: string; newKey: string } | null {
  if (error.code !== "access_denied" || !error.detail) return null;
  const line = (label: string) =>
    error.detail
      ?.split("\n")
      .find((l) => l.startsWith(label))
      ?.slice(label.length)
      .trim();
  const oldKey = line("Old key:");
  const newKey = line("New key:");
  return oldKey && newKey ? { oldKey, newKey } : null;
}

/** The server an ssh:// address names, as Files keeps its key: host in lower case and
 * port (22 when none is written); null for any other address. */
export function sshHostPort(
  address: string,
): { host: string; port: number } | null {
  const match = /^ssh:\/\/(?:[^@/]*@)?(\[[^\]]+\]|[^:/]+)(?::(\d+))?/i.exec(
    address,
  );
  if (match === null) return null;
  const host = (match[1] ?? "").replace(/^\[|\]$/g, "").toLowerCase();
  return { host, port: match[2] === undefined ? 22 : Number(match[2]) };
}

export function duplicateNameMessage(name: string): string {
  return `A connection named "${name}" is already there.`;
}

const HTTP = /^https?:\/\//i;

/** The address a pane opens for the form: ssh://user@host:port (no folder: the home
 * folder, which the server names once connected), the WebDAV address with the user and
 * port put in, or a share's UNC path. */
export function connectAddress(target: ConnectTarget): string {
  const host = target.host.trim();
  const user = target.user.trim();
  const port = target.port == null ? "" : `:${target.port}`;
  if (target.kind === "ssh") {
    return `ssh://${user === "" ? "" : `${user}@`}${host}${port}`;
  }
  if (target.kind === "webdav") {
    const parts = /^(https?:\/\/)([^/]*)(.*)$/i.exec(host);
    if (parts === null) return host;
    const [, scheme = "", authority = "", path = ""] = parts;
    const named = authority.includes("@") || user === "" ? "" : `${user}@`;
    const withPort = port !== "" && !/:\d+$/.test(authority) ? port : "";
    return `${scheme}${named}${authority}${withPort}${path}`;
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
