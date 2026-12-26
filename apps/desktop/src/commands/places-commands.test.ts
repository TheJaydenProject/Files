import { beforeEach, expect, test } from "bun:test";
import { buildKeymap } from "./keymap";
import { menuEntries } from "./menus";
import { type PlacesControls, registerPlacesCommands } from "./places-commands";
import { getCommand, listCommands, resetRegistryForTests } from "./registry";

const CTX = { area: "main" as const };
let here: string | null = "C:\\src\\app";
const favourites = new Set<string>();
const calls: string[] = [];
const places: PlacesControls = {
  here: () => here,
  isFavourite: (place) => favourites.has(place.toLowerCase()),
  addFavourite: (name, place) => calls.push(`add ${name} ${place}`),
  removeFavourite: (place) => calls.push(`remove ${place}`),
  goTo: () => calls.push("go to"),
  recent: () => calls.push("recent"),
};

beforeEach(() => {
  resetRegistryForTests();
  here = "C:\\src\\app";
  favourites.clear();
  calls.length = 0;
  registerPlacesCommands(places);
});

const add = () => getCommand("places.add-favourite");
const remove = () => getCommand("places.remove-favourite");

test("only the one that applies is offered", () => {
  expect([add()?.when?.(CTX), remove()?.when?.(CTX)]).toEqual([true, false]);
  favourites.add("c:\\src\\app");
  expect([add()?.when?.(CTX), remove()?.when?.(CTX)]).toEqual([false, true]);
  here = null;
  expect([add()?.when?.(CTX), remove()?.when?.(CTX)]).toEqual([false, false]);
});

test("a favourite is saved under the folder's name and removed by its place", async () => {
  await add()?.run(CTX);
  here = "C:\\";
  await add()?.run(CTX);
  here = "pc://This PC";
  await add()?.run(CTX);
  await remove()?.run(CTX);
  expect(calls).toEqual([
    "add app C:\\src\\app",
    "add C: C:\\",
    "add This PC pc://This PC",
    "remove pc://This PC",
  ]);
});

test("Ctrl+G goes to a folder and Ctrl+P lists the recent ones", async () => {
  const km = buildKeymap(listCommands(), {});
  expect([km.invalid, km.conflicts]).toEqual([[], []]);
  expect(km.lookup("main", "Ctrl+G")).toBe("places.go-to");
  expect(km.lookup("main", "Ctrl+P")).toBe("places.recent");
  await getCommand("places.go-to")?.run(CTX);
  await getCommand("places.recent")?.run(CTX);
  expect(calls).toEqual(["go to", "recent"]);
});

test("both live in the pane menu, as Part II lists them", () => {
  const titles = listCommands()
    .filter((c) => c.menus?.some((m) => m.area === "pane"))
    .map((c) => c.title);
  expect(titles).toEqual([
    "Add this folder to the favourites",
    "Remove this folder from the favourites",
  ]);
});

test("Go to folder and Recent folders sit together in the main menu", () => {
  const items = menuEntries(listCommands(), "main", CTX, () => []);
  expect(items.map((e) => (e.kind === "item" ? e.title : "|"))).toEqual([
    "Go to folder…",
    "Recent folders…",
  ]);
});
