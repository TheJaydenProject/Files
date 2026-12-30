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

test("Connect… is Ctrl+Shift+S and sits with Connections… in the main menu", async () => {
  const keymap = buildKeymap(listCommands(), {});
  expect(
    keymap.lookup("main", formatSequence(parseSequence("Ctrl+Shift+S"))),
  ).toBe("net.connect");
  expect(mainMenu()).toEqual(["Connect…", "Connections…"]);
  await getCommand("net.connect")?.run(CTX);
  await getCommand("net.connections")?.run(CTX);
  expect(ran).toEqual(["connect", "connections"]);
});
