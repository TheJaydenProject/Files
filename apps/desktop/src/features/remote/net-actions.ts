// What the remote commands and dialogs do: saved connections from config.toml, and
// opening a remote place in the active pane.
import {
  commands,
  type NetConnectionsDto,
  type SavedConnectionDto,
} from "../../bindings";
import type { RemoteControls } from "../../commands/remote-commands";
import { setOverlay } from "../../overlay";
import { activePane } from "../panes/active-pane";
import { type ConnectTarget, connectAddress } from "./net-model";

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

/** Opens a typed connection in the active pane. */
export async function connectTyped(target: ConnectTarget): Promise<void> {
  openRemote(connectAddress(target));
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
  openRemote(
    path === "" || kind === "webdav" || kind === "smb"
      ? address
      : `${address.replace(/\/$/, "")}/${path.replace(/^\/+/, "")}`,
  );
}

function openRemote(address: string): void {
  const pane = activePane();
  pane?.openPlace(address);
  pane?.focusList();
}

export const remoteControls: RemoteControls = {
  connect: () => setOverlay("connect"),
  connections: () => setOverlay("connections"),
};
