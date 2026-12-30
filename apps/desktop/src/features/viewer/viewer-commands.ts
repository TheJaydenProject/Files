import { type Command, registerCommand } from "../../commands/registry";
import { speedLabel } from "./animation";

/** What the viewer's commands ask of the viewer window. */
export interface ViewerControls {
  go(to: "previous" | "next" | "first" | "last"): void;
  zoom(way: "in" | "out" | "fit" | "actual"): void;
  isAnimated(): boolean;
  isPlaying(): boolean;
  togglePlay(): void;
  stepFrame(way: "back" | "forward"): void;
  firstFrame(): void;
  speed(): number;
  cycleSpeed(): void;
  stepSpeed(way: "slower" | "faster"): void;
  timelineShown(): boolean;
  toggleTimeline(): void;
  isFullScreen(): boolean;
  toggleFullScreen(): void;
  stripShown(): boolean;
  toggleStrip(): void;
  keepsZoom(): boolean;
  toggleKeepZoom(): void;
  isMarked(): boolean;
  toggleMark(): void;
  rename(): void;
  delete(permanently: boolean): void;
  copyPath(): void;
  copyPicture(): void;
  isLinked(): boolean;
  toggleLink(): void;
  leave(): void;
  open(): void;
}

/**
 * The image viewer's commands (DESIGN Part II "Image viewer"), in the viewer's own key
 * area. Toolbar slots follow Part II's order: Previous, Next, Zoom in, Zoom out, Fit,
 * 1:1, then for animated stills Play/pause, One frame back, One frame forward, First
 * frame, Speed, Timeline, then Full screen, Strip, Keep zoom, Mark, Rename, Delete,
 * Copy path, Copy, Link to pane.
 */
export function registerViewerCommands(controls: ViewerControls): void {
  // Every window registers every command; only a viewer window can run these, so the
  // main window's palette doesn't offer them.
  const add = (
    command: Omit<Command, "on" | "areas"> & { on?: Command["on"] },
  ) =>
    registerCommand({
      on: "window",
      areas: ["viewer"],
      palette: false,
      ...command,
    });
  const animated = () => controls.isAnimated();

  add({
    id: "viewer.previous",
    title: "Previous",
    keys: ["Left", "Up", "PageUp"],
    bar: 10,
    run: () => controls.go("previous"),
  });
  add({
    id: "viewer.next",
    title: "Next",
    keys: ["Right", "Down", "PageDown"],
    bar: 20,
    run: () => controls.go("next"),
  });
  add({
    id: "viewer.first",
    title: "First picture",
    keys: ["Home"],
    run: () => controls.go("first"),
  });
  add({
    id: "viewer.last",
    title: "Last picture",
    keys: ["End"],
    run: () => controls.go("last"),
  });
  add({
    id: "viewer.zoom-in",
    title: "Zoom in",
    keys: ["=", "+", "Ctrl+=", "Ctrl++"],
    bar: 30,
    run: () => controls.zoom("in"),
  });
  add({
    id: "viewer.zoom-out",
    title: "Zoom out",
    keys: ["-", "Ctrl+-"],
    bar: 40,
    run: () => controls.zoom("out"),
  });
  add({
    id: "viewer.fit",
    title: "Fit",
    keys: ["0", "F", "Ctrl+0", "Ctrl+F"],
    bar: 50,
    run: () => controls.zoom("fit"),
  });
  add({
    id: "viewer.actual",
    title: "Actual pixels",
    short: "1:1",
    keys: ["1", "Ctrl+1"],
    bar: 60,
    run: () => controls.zoom("actual"),
  });
  add({
    id: "viewer.play",
    title: "Play or pause",
    short: "Play/pause",
    keys: ["P"],
    bar: 61,
    when: animated,
    lit: () => controls.isPlaying(),
    run: () => controls.togglePlay(),
  });
  add({
    id: "viewer.frame-back",
    title: "One frame back",
    keys: [","],
    bar: 62,
    when: animated,
    run: () => controls.stepFrame("back"),
  });
  add({
    id: "viewer.frame-forward",
    title: "One frame forward",
    keys: ["."],
    bar: 63,
    when: animated,
    run: () => controls.stepFrame("forward"),
  });
  add({
    id: "viewer.first-frame",
    title: "First frame",
    keys: ["R"],
    bar: 64,
    when: animated,
    run: () => controls.firstFrame(),
  });
  add({
    id: "viewer.speed",
    // The button reads the speed it plays at, and moves to the next one.
    title: () => speedLabel(controls.speed()),
    bar: 65,
    when: animated,
    run: () => controls.cycleSpeed(),
  });
  add({
    id: "viewer.slower",
    title: "Slower",
    keys: ["["],
    when: animated,
    run: () => controls.stepSpeed("slower"),
  });
  add({
    id: "viewer.faster",
    title: "Faster",
    keys: ["]"],
    when: animated,
    run: () => controls.stepSpeed("faster"),
  });
  add({
    id: "viewer.timeline",
    title: "Timeline",
    keys: ["G"],
    bar: 66,
    when: animated,
    lit: () => controls.timelineShown(),
    run: () => controls.toggleTimeline(),
  });
  add({
    id: "viewer.full-screen",
    title: "Full screen",
    keys: ["F11"],
    bar: 70,
    lit: () => controls.isFullScreen(),
    run: () => controls.toggleFullScreen(),
  });
  add({
    id: "viewer.strip",
    title: "Thumbnail strip",
    short: "Strip",
    keys: ["T"],
    bar: 71,
    lit: () => controls.stripShown(),
    run: () => controls.toggleStrip(),
  });
  add({
    id: "viewer.keep-zoom",
    title: "Keep zoom and position",
    short: "Keep zoom",
    keys: ["K"],
    bar: 72,
    lit: () => controls.keepsZoom(),
    run: () => controls.toggleKeepZoom(),
  });
  add({
    id: "viewer.mark",
    title: "Mark",
    keys: ["Space"],
    bar: 73,
    lit: () => controls.isMarked(),
    run: () => controls.toggleMark(),
  });
  add({
    id: "viewer.rename",
    title: "Rename",
    keys: ["F2"],
    bar: 74,
    run: () => controls.rename(),
  });
  add({
    id: "viewer.delete",
    title: "Delete",
    keys: ["Del"],
    bar: 75,
    run: () => controls.delete(false),
  });
  add({
    id: "viewer.delete-permanently",
    title: "Delete permanently",
    keys: ["Shift+Del"],
    run: () => controls.delete(true),
  });
  add({
    id: "viewer.copy-path",
    title: "Copy path",
    keys: ["Ctrl+Shift+C"],
    bar: 76,
    run: () => controls.copyPath(),
  });
  add({
    id: "viewer.copy",
    title: "Copy the picture",
    short: "Copy",
    keys: ["Ctrl+C"],
    bar: 77,
    run: () => controls.copyPicture(),
  });
  add({
    id: "viewer.link",
    title: "Link to pane",
    keys: ["L"],
    bar: 78,
    lit: () => controls.isLinked(),
    run: () => controls.toggleLink(),
  });
  add({
    id: "viewer.leave",
    title: "Leave the picture",
    keys: ["Esc"],
    run: () => controls.leave(),
  });
  add({
    id: "viewer.open",
    title: "Open…",
    keys: ["Ctrl+O"],
    run: () => controls.open(),
  });
}

/**
 * The viewer's toolbar: its commands with a slot, in slot order; the ones shown only
 * for animated stills (those with a `when`) as `isAnimated` says. The window passes
 * its own state: the controls the commands read are set after each render.
 */
export function viewerToolbar(
  commands: readonly Command[],
  isAnimated: boolean,
): Command[] {
  return commands
    .filter(
      (c) =>
        c.bar !== undefined &&
        c.areas.includes("viewer") &&
        (c.when === undefined || isAnimated),
    )
    .sort((a, b) => (a.bar ?? 0) - (b.bar ?? 0));
}
