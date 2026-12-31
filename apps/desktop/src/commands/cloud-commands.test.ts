import { beforeEach, expect, test } from "bun:test";
import type { CloudBadge } from "../bindings";
import { type CloudControls, registerCloudCommands } from "./cloud-commands";
import { menuEntries } from "./menus";
import {
  getCommand,
  listCommands,
  resetRegistryForTests,
  titleOf,
} from "./registry";

const CTX = { area: "main" as const };
let state: CloudBadge | null = null;
const calls: string[] = [];
const controls: CloudControls = {
  state: () => state,
  set: (keep) => calls.push(keep ? "keep" : "free"),
};

beforeEach(() => {
  resetRegistryForTests();
  state = null;
  calls.length = 0;
  registerCloudCommands(controls);
});

const rowMenu = () =>
  menuEntries(listCommands(), "row", CTX, () => []).flatMap((e) =>
    e.kind === "item" ? [`${e.title}${e.isEnabled ? "" : " (greyed)"}`] : [],
  );

test("Free up space and Always keep show on OneDrive files only (B-28)", async () => {
  expect(rowMenu()).toEqual([]);
  state = "onThisPc";
  expect(rowMenu()).toEqual(["Free up space", "Always keep on this device"]);
  await getCommand("places.cloud-free")?.run(CTX);
  await getCommand("places.cloud-keep")?.run(CTX);
  expect(calls).toEqual(["free", "keep"]);
});

test("what is so already is greyed, with why", () => {
  state = "onlineOnly";
  expect(rowMenu()).toEqual([
    "Free up space (greyed)",
    "Always keep on this device",
  ]);
  const free = getCommand("places.cloud-free");
  expect(free?.why?.(CTX)).toBe("It's online only already.");
  state = "alwaysKept";
  expect(rowMenu()).toEqual([
    "Free up space",
    "Always keep on this device (greyed)",
  ]);
  const keep = getCommand("places.cloud-keep");
  expect(keep === undefined ? "" : titleOf(keep, CTX)).toBe(
    "Always keep on this device",
  );
  expect(keep?.why?.(CTX)).toBe("It's kept on this device already.");
});
