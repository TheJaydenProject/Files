import { beforeEach, expect, test } from "bun:test";
import { registerAppCommands } from "./app-commands";
import { buildKeymap } from "./keymap";
import { getCommand, listCommands, resetRegistryForTests } from "./registry";

beforeEach(() => resetRegistryForTests());

test("registers the window commands with their default keys", () => {
  registerAppCommands({ palette: () => {}, settings: () => {} });
  const km = buildKeymap(listCommands(), {});
  expect(km.lookup("main", "Ctrl+Shift+P")).toBe("palette.open");
  expect(km.lookup("main", "Ctrl+K")).toBe("palette.open");
  expect(km.lookup("main", "Ctrl+,")).toBe("settings.open");
  expect(km.lookup("main", "Ctrl+Shift+Q")).toBe("app.exit");
});

test("the open commands call their openers", async () => {
  const opened: string[] = [];
  registerAppCommands({
    palette: () => opened.push("palette"),
    settings: () => opened.push("settings"),
  });
  await getCommand("settings.open")?.run({ area: "main" });
  await getCommand("palette.open")?.run({ area: "main" });
  expect(opened).toEqual(["settings", "palette"]);
});
