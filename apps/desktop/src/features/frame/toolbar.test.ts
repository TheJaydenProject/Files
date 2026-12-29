import { expect, test } from "bun:test";
import {
  type AllControls,
  registerAllCommands,
} from "../../commands/register-all";
import { listCommands, resetRegistryForTests } from "../../commands/registry";
import { toolbarItems, toolbarPills } from "./toolbar";

/** Controls that do nothing, at any depth: the registry only needs them to exist. */
const inert: unknown = new Proxy(() => null, {
  get: () => inert,
  apply: () => null,
});

test("the File buttons are Part II's, in slot order; turned off, only kept ones stay", () => {
  resetRegistryForTests();
  registerAllCommands(inert as AllControls);
  expect(toolbarItems(listCommands(), true).map((c) => [c.id, c.bar])).toEqual([
    ["ops.copy-to-other", 10],
    ["ops.move-to-other", 20],
    ["ops.rename", 30],
    ["ops.new-folder", 40],
    ["ops.delete", 50],
    ["ops.properties", 60],
  ]);
  expect(toolbarItems(listCommands(), false)).toEqual([]);
  // The right cluster: Search names, then the Admin pill, whatever the File buttons.
  expect(toolbarPills(listCommands()).map((c) => [c.id, c.bar])).toEqual([
    ["search.names", 900],
    ["admin.toggle", 950],
  ]);
});
