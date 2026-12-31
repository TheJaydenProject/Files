import { beforeEach, expect, test } from "bun:test";
import { getCommand, resetRegistryForTests, titleOf } from "./registry";
import { registerWorkspaceCommands } from "./workspace-commands";

const asked: string[] = [];

beforeEach(() => {
  resetRegistryForTests();
  asked.length = 0;
  registerWorkspaceCommands({ ask: (mode) => asked.push(mode) });
});

test("Save, Open and Delete workspace… open the workspace dialog", () => {
  const ctx = { area: "main" } as const;
  const rows = [
    ["frame.workspace-save", "Save workspace…", "save"],
    ["frame.workspace-open", "Open workspace…", "open"],
    ["frame.workspace-delete", "Delete workspace…", "delete"],
  ] as const;
  for (const [id, title, mode] of rows) {
    const command = getCommand(id);
    expect(command).toBeDefined();
    if (command === undefined) continue;
    expect(titleOf(command, ctx)).toBe(title);
    expect(command.areas).toEqual(["main"]);
    void command.run(ctx);
    expect(asked.at(-1)).toBe(mode);
  }
});
