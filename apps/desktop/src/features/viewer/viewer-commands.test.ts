import { beforeEach, expect, test } from "bun:test";
import { buildKeymap } from "../../commands/keymap";
import { formatSequence, parseSequence } from "../../commands/keys";
import {
  getCommand,
  listCommands,
  resetRegistryForTests,
  titleOf,
} from "../../commands/registry";
import { toolbarItems } from "../frame/toolbar";
import { paletteItems } from "../palette/palette-model";
import {
  registerViewerCommands,
  type ViewerControls,
  viewerToolbar,
} from "./viewer-commands";

const CTX = { area: "viewer" as const };
let isAnimated = false;
const calls: string[] = [];
const record =
  (name: string) =>
  (...args: unknown[]) => {
    calls.push([name, ...args].join(" "));
  };
const controls: ViewerControls = {
  go: record("go"),
  zoom: record("zoom"),
  isAnimated: () => isAnimated,
  isPlaying: () => false,
  togglePlay: record("play"),
  stepFrame: record("frame"),
  firstFrame: record("first-frame"),
  speed: () => 1,
  cycleSpeed: record("cycle-speed"),
  stepSpeed: record("speed"),
  timelineShown: () => false,
  toggleTimeline: record("timeline"),
  isFullScreen: () => false,
  toggleFullScreen: record("full-screen"),
  stripShown: () => false,
  toggleStrip: record("strip"),
  keepsZoom: () => false,
  toggleKeepZoom: record("keep-zoom"),
  isMarked: () => false,
  toggleMark: record("mark"),
  rename: record("rename"),
  delete: record("delete"),
  copyPath: record("copy-path"),
  copyPicture: record("copy-picture"),
  isLinked: () => false,
  toggleLink: record("link"),
  leave: record("leave"),
  open: record("open"),
};

beforeEach(() => {
  resetRegistryForTests();
  isAnimated = false;
  controls.isAnimated = () => isAnimated;
  calls.length = 0;
  registerViewerCommands(controls);
});

test("the viewer's commands stay out of the main window's palette", () => {
  expect(paletteItems(listCommands(), () => [])).toEqual([]);
});

test("Part II's viewer keys run the viewer's commands", async () => {
  const keymap = buildKeymap(listCommands(), {});
  const run = async (keys: string) => {
    const id = keymap.lookup("viewer", formatSequence(parseSequence(keys)));
    expect(id, keys).toBeDefined();
    await getCommand(id ?? "")?.run(CTX);
  };
  for (const keys of [
    "Left",
    "Up",
    "PageUp",
    "Right",
    "Down",
    "PageDown",
    "Home",
    "End",
    "=",
    "+",
    "-",
    "0",
    "F",
    "1",
    "Ctrl+=",
    "Ctrl+-",
    "Ctrl+0",
    "Space",
    "T",
    "K",
    "Esc",
    "L",
    "F2",
    "Del",
    "Shift+Del",
    "Ctrl+C",
    "Ctrl+Shift+C",
    "Ctrl+O",
    "P",
    ",",
    ".",
    "R",
    "[",
    "]",
    "G",
  ]) {
    await run(keys);
  }
  expect(calls).toEqual([
    "go previous",
    "go previous",
    "go previous",
    "go next",
    "go next",
    "go next",
    "go first",
    "go last",
    "zoom in",
    "zoom in",
    "zoom out",
    "zoom fit",
    "zoom fit",
    "zoom actual",
    "zoom in",
    "zoom out",
    "zoom fit",
    "mark",
    "strip",
    "keep-zoom",
    "leave",
    "link",
    "rename",
    "delete false",
    "delete true",
    "copy-picture",
    "copy-path",
    "open",
    "play",
    "frame back",
    "frame forward",
    "first-frame",
    "speed slower",
    "speed faster",
    "timeline",
  ]);
  expect(keymap.conflicts).toEqual([]);
});

test("the toolbar is in Part II's order; the animation buttons show for animated stills only", () => {
  // The window says whether its picture is animated: the commands' `when` reads it
  // through the viewer's controls, which a render sets only afterwards.
  const titles = () =>
    viewerToolbar(listCommands(), isAnimated).map(
      (c) => c.short ?? titleOf(c, CTX),
    );
  const stills = [
    "Previous",
    "Next",
    "Zoom in",
    "Zoom out",
    "Fit",
    "1:1",
    "Full screen",
    "Strip",
    "Keep zoom",
    "Mark",
    "Rename",
    "Delete",
    "Copy path",
    "Copy",
    "Link to pane",
  ];
  expect(titles()).toEqual(stills);
  isAnimated = true;
  // The controls still say "still" (the render before set them): the window's word wins.
  controls.isAnimated = () => false;
  expect(titles()).toEqual([
    ...stills.slice(0, 6),
    "Play/pause",
    "One frame back",
    "One frame forward",
    "First frame",
    "1x",
    "Timeline",
    ...stills.slice(6),
  ]);
  // The main window's toolbar keeps its own buttons.
  expect(toolbarItems(listCommands(), true)).toEqual([]);
});
