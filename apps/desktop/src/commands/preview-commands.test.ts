import { beforeEach, expect, test } from "bun:test";
import { buildKeymap } from "./keymap";
import { formatSequence, parseSequence } from "./keys";
import { menuEntries } from "./menus";
import {
  type PreviewControls,
  registerPreviewCommands,
} from "./preview-commands";
import { getCommand, listCommands, resetRegistryForTests } from "./registry";

const CTX = { area: "main" as const };
let isShown = false;
const calls: string[] = [];
const controls: PreviewControls = {
  isShown: () => isShown,
  toggle: () => calls.push("toggle"),
  zoom: (way) => calls.push(`zoom ${way}`),
  fit: () => calls.push("fit"),
  actualSize: () => calls.push("actual"),
  reload: () => calls.push("reload"),
};

beforeEach(() => {
  resetRegistryForTests();
  isShown = false;
  calls.length = 0;
  registerPreviewCommands(controls);
});

test("F12 shows or hides the preview, ticked in the View menu while shown", () => {
  const keymap = buildKeymap(listCommands(), {});
  expect(keymap.lookup("main", formatSequence(parseSequence("F12")))).toBe(
    "frame.toggle-preview",
  );
  const lit = () =>
    menuEntries(listCommands(), "view", CTX, () => []).flatMap((e) =>
      e.kind === "item" && e.isOn ? [e.title] : [],
    );
  expect(lit()).toEqual([]);
  isShown = true;
  expect(lit()).toEqual(["Show or hide the preview"]);
});

test("the preview's own commands are offered only while it shows", async () => {
  const offered = () =>
    listCommands()
      .filter((c) => c.id.startsWith("preview.") && (c.when?.(CTX) ?? true))
      .map((c) => c.title);
  expect(offered()).toEqual([]);
  isShown = true;
  expect(offered()).toEqual([
    "Zoom the preview in",
    "Zoom the preview out",
    "Fit the preview",
    "Preview at actual size",
    "Show the previewed file again",
  ]);
  for (const id of [
    "frame.toggle-preview",
    "preview.zoom-in",
    "preview.zoom-out",
    "preview.fit",
    "preview.actual-size",
    "preview.reload",
  ]) {
    await getCommand(id)?.run(CTX);
  }
  expect(calls).toEqual([
    "toggle",
    "zoom in",
    "zoom out",
    "fit",
    "actual",
    "reload",
  ]);
});
