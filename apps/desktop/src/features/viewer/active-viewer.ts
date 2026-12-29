import type { ViewerControls } from "./viewer-commands";

let active: ViewerControls | null = null;

/** The viewer window's own controls while it's mounted; main windows have none. */
export function setActiveViewer(controls: ViewerControls | null): void {
  active = controls;
}

/** Forwards to the viewer mounted in this window, so the commands can be registered at start-up. */
export const viewerControls: ViewerControls = {
  go: (to) => active?.go(to),
  zoom: (way) => active?.zoom(way),
  isAnimated: () => active?.isAnimated() ?? false,
  isPlaying: () => active?.isPlaying() ?? false,
  togglePlay: () => active?.togglePlay(),
  stepFrame: (way) => active?.stepFrame(way),
  firstFrame: () => active?.firstFrame(),
  speed: () => active?.speed() ?? 1,
  cycleSpeed: () => active?.cycleSpeed(),
  stepSpeed: (way) => active?.stepSpeed(way),
  timelineShown: () => active?.timelineShown() ?? false,
  toggleTimeline: () => active?.toggleTimeline(),
  isFullScreen: () => active?.isFullScreen() ?? false,
  toggleFullScreen: () => active?.toggleFullScreen(),
  stripShown: () => active?.stripShown() ?? false,
  toggleStrip: () => active?.toggleStrip(),
  keepsZoom: () => active?.keepsZoom() ?? false,
  toggleKeepZoom: () => active?.toggleKeepZoom(),
  isMarked: () => active?.isMarked() ?? false,
  toggleMark: () => active?.toggleMark(),
  rename: () => active?.rename(),
  delete: (permanently) => active?.delete(permanently),
  copyPath: () => active?.copyPath(),
  copyPicture: () => active?.copyPicture(),
  isLinked: () => active?.isLinked() ?? false,
  toggleLink: () => active?.toggleLink(),
  leave: () => active?.leave(),
  open: () => active?.open(),
};
