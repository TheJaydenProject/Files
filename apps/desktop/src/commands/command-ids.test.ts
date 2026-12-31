import { expect, test } from "bun:test";
import { runnableIds } from "./command-ids";
import { type AllControls, registerAllCommands } from "./register-all";
import { type Command, listCommands, resetRegistryForTests } from "./registry";

/** Controls that do nothing: building the registry only needs them to exist. */
const inert: unknown = new Proxy(() => null, {
  get: () => inert,
  apply: () => null,
});

const command = (over: Partial<Command>): Command => ({
  id: "x.y",
  on: "window",
  areas: ["main"],
  title: "X",
  run: () => {},
  ...over,
});

test("--run reaches the main window's palette commands, sorted", () => {
  const ids = runnableIds([
    command({ id: "b.second" }),
    command({ id: "a.first" }),
    // Keys and menus only: the palette doesn't offer it, so --run doesn't either.
    command({ id: "nav.cursor-up", palette: false }),
    // Another window's command, unless it is offered from any window.
    command({ id: "editor.save", areas: ["editor"] }),
    command({ id: "app.settings", areas: ["editor"], everywhere: true }),
  ]);
  expect(ids).toEqual(["a.first", "app.settings", "b.second"]);
});

test("command-ids.json lists every command --run can reach", async () => {
  // Rust reads this file to refuse an unknown id before Files is reached (B-37).
  // FILES_WRITE_COMMAND_IDS=1 bun test command-ids writes it again after a change.
  resetRegistryForTests();
  registerAllCommands(inert as AllControls);
  const ids = runnableIds(listCommands());
  const file = new URL("./command-ids.json", import.meta.url);
  if (process.env.FILES_WRITE_COMMAND_IDS === "1") {
    await Bun.write(file, `${JSON.stringify(ids, null, 2)}\n`);
  }
  const written: unknown = JSON.parse(await Bun.file(file).text());
  expect(written).toEqual(ids);
  expect(ids).toContain("frame.view.tiles");
});
