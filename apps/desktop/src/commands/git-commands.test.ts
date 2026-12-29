import { beforeEach, expect, test } from "bun:test";
import { type GitControls, registerGitCommands } from "./git-commands";
import { menuEntries } from "./menus";
import { getCommand, listCommands, resetRegistryForTests } from "./registry";

const CTX = { area: "main" as const };
let shows = true;
const calls: string[] = [];
const controls: GitControls = {
  shows: () => shows,
  toggleShows: () => calls.push("toggle"),
};

beforeEach(() => {
  resetRegistryForTests();
  shows = true;
  calls.length = 0;
  registerGitCommands(controls);
});

const viewItems = () =>
  menuEntries(listCommands(), "view", CTX, () => []).flatMap((e) =>
    e.kind === "item" ? [e.isOn ? `[x] ${e.title}` : e.title] : [],
  );

test("Show git state opens the View menu, ticked while git state shows", async () => {
  expect(viewItems()).toEqual(["[x] Show git state"]);
  shows = false;
  expect(viewItems()).toEqual(["Show git state"]);
  await getCommand("git.show")?.run(CTX);
  expect(calls).toEqual(["toggle"]);
});
