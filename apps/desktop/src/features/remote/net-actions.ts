// What the remote commands and dialogs do: saved connections from config.toml, and
// connecting to a remote place and opening it in the active pane.
import {
  commands,
  type NetConnectionsDto,
  type SavedConnectionDto,
} from "../../bindings";
import type { RemoteControls } from "../../commands/remote-commands";
import { setOverlay } from "../../overlay";
import { notify } from "../notifications/notes";
import { activePane, paneControls } from "../panes/active-pane";
import * as edit from "./edit-actions";
import { remoteChild } from "./edit-model";
import { showKeyChange } from "./key-changed-dialog";
import {
  type ConnectTarget,
  type ConnKind,
  connectAddress,
  hostKeyChange,
  isRemoteAddress,
} from "./net-model";
import * as smb from "./smb-actions";

const NONE: NetConnectionsDto = { connections: [], problems: [] };

/** The saved connections, and what config.toml holds that Files left out. */
export async function listConnections(): Promise<NetConnectionsDto> {
  const result = await commands.netConnectionsList();
  if (result.status === "ok") return result.data;
  console.error(`Connections didn't load: ${result.error.message}`);
  return NONE;
}

/** Keeps a connection in config.toml; the reason it can't, or null once kept. */
export async function saveConnection(
  target: ConnectTarget & { name: string },
): Promise<string | null> {
  const result = await commands.netConnectionSave({
    kind: target.kind,
    name: target.name,
    host: target.host,
    user: target.user,
    port: target.port ?? null,
  });
  return result.status === "ok" ? null : result.error.message;
}

/** Removes a saved connection and its kept password; the reason it can't, or null. */
export async function removeConnection(id: string): Promise<string | null> {
  const result = await commands.netConnectionRemove({ id });
  return result.status === "ok" ? null : result.error.message;
}

/**
 * Connects to a remote place, answering what the server asks through the question
 * queue, then opens it in the active pane at the folder the server names. Nothing
 * connects any other way: a pane that finds its server gone shows the cached listing.
 */
export async function connectRemote(address: string): Promise<void> {
  // SMB shares open as Windows folders; SSH and WebDAV places connect first.
  if (!isRemoteAddress(address)) {
    openRemote(address);
    return;
  }
  // What the server asks arrives in this window's question queue meanwhile.
  const result = await commands.netConnect({ address });
  // A changed host key is blocked; the window shows both keys and the deliberate step.
  const change = result.status === "error" ? hostKeyChange(result.error) : null;
  if (change !== null && result.status === "error") {
    showKeyChange(
      { address, message: result.error.message, ...change },
      connectRemote,
    );
    return;
  }
  if (result.status === "error") {
    if (result.error.code !== "cancelled") notify(result.error.message);
    return;
  }
  for (const note of result.data.notes) notify(note);
  openRemote(result.data.address);
}

/** Reconnect: the pane's server is disconnected, then connected again, asking anew. */
async function reconnectPane(): Promise<void> {
  const address = activePane()?.address() ?? "";
  if (!isRemoteAddress(address)) return;
  await commands.netDisconnect({ server: address });
  await connectRemote(address);
}

/** Connects to a typed place and opens it in the active pane. */
export async function connectTyped(target: ConnectTarget): Promise<void> {
  await connectRemote(connectAddress(target));
}

/** Opens a saved connection in the active pane, at its folder when it names one. */
export async function connectSaved(c: SavedConnectionDto): Promise<void> {
  const kind =
    c.kind === "webdav" || c.kind === "smb" || c.kind === "link"
      ? c.kind
      : "ssh";
  const address = connectAddress({
    kind,
    host: c.host,
    user: c.user,
    port: c.port,
  });
  const path = c.path ?? "";
  await connectRemote(
    path === "" || kind === "webdav" || kind === "smb"
      ? address
      : `${address.replace(/\/$/, "")}/${path.replace(/^\/+/, "")}`,
  );
}

export interface LiveConnection {
  server: string;
  sinceMs: number;
}

/** The connections Files holds now. */
export async function liveConnections(): Promise<LiveConnection[]> {
  const result = await commands.netLive();
  return result.status === "ok" ? result.data : [];
}

/** Ends a live connection; its panes show their cached listings. */
export async function disconnect(server: string): Promise<void> {
  await commands.netDisconnect({ server });
}

function openRemote(address: string): void {
  const pane = activePane();
  pane?.openPlace(address);
  pane?.focusList();
}

/** Check now: the folder's next read asks the server. */
export async function checkNow(address: string): Promise<void> {
  await commands.netCheckNow({ address });
}

/** The remote file under the active pane's cursor, by its address. */
function cursorAddress(): string | null {
  const pane = activePane();
  const name = pane?.cursorName() ?? null;
  const at = pane?.address() ?? "";
  if (name === null || !isRemoteAddress(at)) return null;
  // Encoded as Rust shows names, so % and \ in it reach the same file (F12).
  return remoteChild(at, name);
}

/** The active pane's folder, when it is a remote one; says so otherwise. */
function remoteFolder(): string | null {
  const at = activePane()?.address() ?? "";
  if (isRemoteAddress(at)) return at;
  notify("That works in a remote folder.");
  return null;
}

async function clearFromCache(
  address: string,
  scope: "file" | "folder" | "folderDeep" | "all",
): Promise<void> {
  const result = await commands.netCacheClear({ address, scope });
  if (result.status === "error") notify(result.error.message);
}

async function refreshFromServer(deep: boolean): Promise<void> {
  const folder = remoteFolder();
  if (folder === null) return;
  if (deep) await clearFromCache(folder, "folderDeep");
  await checkNow(folder);
  paneControls.refresh();
}

/** Where the Connect… open now starts: a kind, with its first field typed. */
let connectStart: { kind: ConnKind; host: string } | null = null;

/** Opens Connect… at `kind` with `host` typed: Link for a files.link: link or the
 * tray's "Add a remote PC…". */
export function openConnectAt(kind: ConnKind, host: string): void {
  connectStart = { kind, host };
  setOverlay("connect");
}

export function connectStartNow(): { kind: ConnKind; host: string } | null {
  return connectStart;
}

export const remoteControls: RemoteControls = {
  connect: () => {
    connectStart = null;
    setOverlay("connect");
  },
  connections: () => setOverlay("connections"),
  cache: () => setOverlay("cache"),
  clearFile: () => {
    const file = cursorAddress();
    if (file === null) notify("That works on a file in a remote folder.");
    else void clearFromCache(file, "file");
  },
  clearFolder: () => {
    const folder = remoteFolder();
    if (folder !== null) void clearFromCache(folder, "folder");
  },
  clearAll: () => void clearFromCache("", "all"),
  refreshFromServer: (deep) => void refreshFromServer(deep),
  cleanUp: () =>
    void commands.netCacheCleanup().then((result) => {
      if (result.status === "error") notify(result.error.message);
    }),
  canMap: (place) => smb.canMap(place),
  canDisconnect: (place) => smb.canDisconnect(place),
  mapDrive: (place) => smb.mapDrive(place),
  disconnectDrive: (place) => void smb.disconnectDrive(place),
  signIn: () => smb.signIn(),
  canEdit: () => edit.canEditHere(),
  edit: () => void edit.editAtCursor(),
  isRemotePane: () => edit.isRemotePane(),
  reconnect: () => void reconnectPane(),
  canCopyToOther: () => edit.canCopyToOther(),
  copyToOther: () => void edit.copyToOther(),
};
