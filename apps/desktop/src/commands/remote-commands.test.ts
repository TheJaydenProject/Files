import { beforeEach, expect, test } from "bun:test";
import { buildKeymap } from "./keymap";
import { formatSequence, parseSequence } from "./keys";
import { menuEntries } from "./menus";
import { getCommand, listCommands, resetRegistryForTests } from "./registry";
import { type RemoteControls, registerRemoteCommands } from "./remote-commands";

const CTX = { area: "main" as const };
const ran: string[] = [];
const controls: RemoteControls = {
  connect: () => ran.push("connect"),
  connections: () => ran.push("connections"),
  cache: () => ran.push("cache"),
  clearFile: () => ran.push("clearFile"),
  clearFolder: () => ran.push("clearFolder"),
  clearAll: () => ran.push("clearAll"),
  refreshFromServer: (deep) => ran.push(deep ? "refreshDeep" : "refresh"),
  cleanUp: () => ran.push("cleanUp"),
  canMap: (place) => place?.startsWith("\\\\") ?? true,
  canDisconnect: () => true,
  mapDrive: (place) => ran.push(`map ${place ?? "pane"}`),
  disconnectDrive: (place) => ran.push(`disconnect ${place ?? "pane"}`),
  signIn: () => ran.push("signIn"),
  canEdit: () => true,
  edit: () => ran.push("edit"),
  isRemotePane: () => true,
  reconnect: () => ran.push("reconnect"),
  canCopyToOther: () => true,
  copyToOther: () => ran.push("copyToOther"),
};

beforeEach(() => {
  resetRegistryForTests();
  ran.length = 0;
  registerRemoteCommands(controls);
});

const mainMenu = () =>
  menuEntries(listCommands(), "main", CTX, () => []).flatMap((e) =>
    e.kind === "item" ? [e.title] : [],
  );

test("Connect… is Ctrl+Shift+S and sits with Connections… and Cache… in the main menu", async () => {
  const keymap = buildKeymap(listCommands(), {});
  expect(
    keymap.lookup("main", formatSequence(parseSequence("Ctrl+Shift+S"))),
  ).toBe("net.connect");
  expect(mainMenu()).toEqual(["Connect…", "Connections…", "Cache…"]);
  await getCommand("net.connect")?.run(CTX);
  await getCommand("net.connections")?.run(CTX);
  await getCommand("net.cache")?.run(CTX);
  expect(ran).toEqual(["connect", "connections", "cache"]);
});

test("Edit is Shift+F4 and the row menu's Edit and upload, both on a remote file", async () => {
  const edit = getCommand("net.edit");
  expect(edit?.title).toBe("Edit");
  expect(edit?.keys).toEqual(["Shift+F4"]);
  await edit?.run(CTX);
  await getCommand("net.edit-and-upload")?.run(CTX);
  expect(ran.slice(-2)).toEqual(["edit", "edit"]);
});

test("a remote pane's menu has Edit, Edit and upload, Copy to other pane and Reconnect", async () => {
  const titles = menuEntries(listCommands(), "pane", CTX, () => []).flatMap(
    (e) => (e.kind === "item" ? [e.title] : []),
  );
  for (const title of [
    "Edit",
    "Edit and upload",
    "Copy to other pane",
    "Reconnect",
  ]) {
    expect(titles).toContain(title);
  }
  await getCommand("net.copy-to-other-pane")?.run(CTX);
  await getCommand("net.reconnect")?.run(CTX);
  expect(ran.slice(-2)).toEqual(["copyToOther", "reconnect"]);
});

test("SMB drives map and disconnect from the row, tab, breadcrumb and tree menus", async () => {
  const titlesIn = (area: "row" | "tab" | "crumb" | "tree") =>
    menuEntries(listCommands(), area, CTX, () => []).flatMap((e) =>
      e.kind === "item" ? [e.title] : [],
    );
  for (const area of ["tab", "crumb", "tree"] as const) {
    expect(titlesIn(area)).toEqual([
      "Map to a drive letter…",
      "Disconnect drive",
    ]);
  }
  // The row menu starts with Edit and upload (a remote file's round trip).
  expect(titlesIn("row")).toEqual([
    "Edit and upload",
    "Map to a drive letter…",
    "Disconnect drive",
  ]);
  // A breadcrumb's menu acts on its own place.
  await getCommand("smb.map")?.run(CTX, { tab: 1, place: "\\\\nas\\media" });
  await getCommand("smb.disconnect")?.run(CTX, { tab: 1, place: "M:\\" });
  await getCommand("smb.map")?.run(CTX);
  expect(ran).toEqual(["map \\\\nas\\media", "disconnect M:\\", "map pane"]);
  // smb.signin opens from its own command.
  await getCommand("smb.sign-in")?.run(CTX);
  expect(ran.at(-1)).toBe("signIn");
});

test("the Cache dialog's commands are in the palette with Part II's titles and no keys", async () => {
  const titles: Record<string, string> = {
    "net.cache-clear-file": "Clear file from cache",
    "net.cache-clear-folder": "Clear folder from cache",
    "net.cache-clear": "Clear cache",
    "net.refresh-from-server": "Refresh from server",
    "net.refresh-from-server-deep": "Refresh from server with subfolders",
    "net.cache-cleanup": "Clean up cache",
  };
  for (const [id, title] of Object.entries(titles)) {
    const command = getCommand(id);
    expect(command?.title).toBe(title);
    expect(command?.keys).toBeUndefined();
    expect(command?.palette).not.toBe(false);
    await command?.run(CTX);
  }
  expect(ran).toEqual([
    "clearFile",
    "clearFolder",
    "clearAll",
    "refresh",
    "refreshDeep",
    "cleanUp",
  ]);
});
