// What the remote commands and dialogs do: saved connections from config.toml, and
// connecting to a remote place and opening it in the active pane.
import { Channel } from "@tauri-apps/api/core";
import {
  commands,
  type NetConnectionsDto,
  type NetEvent,
  type SavedConnectionDto,
} from "../../bindings";
import type { RemoteControls } from "../../commands/remote-commands";
import { setOverlay } from "../../overlay";
import { notify } from "../notifications/notes";
import { activePane } from "../panes/active-pane";
import { type ConnectTarget, connectAddress } from "./net-model";
import { dropQuestion, pushQuestion } from "./net-questions";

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
  if (!address.toLowerCase().startsWith("ssh://")) {
    openRemote(address);
    return;
  }
  const channel = new Channel<NetEvent>();
  const asked: number[] = [];
  channel.onmessage = (event) => {
    asked.push(event.id);
    pushQuestion(event);
  };
  const result = await commands.netConnect({ address }, channel);
  // A question the connection no longer waits for goes with it.
  for (const id of asked) dropQuestion(id);
  if (result.status === "error") {
    if (result.error.code !== "cancelled") notify(result.error.message);
    return;
  }
  for (const note of result.data.notes) notify(note);
  openRemote(result.data.address);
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

export const remoteControls: RemoteControls = {
  connect: () => setOverlay("connect"),
  connections: () => setOverlay("connections"),
};
