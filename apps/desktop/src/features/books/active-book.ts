import type { BookControls } from "./book-commands";

let active: BookControls | null = null;

/** The books reader's own controls while it's mounted; other windows have none. */
export function setActiveBook(controls: BookControls | null): void {
  active = controls;
}

/** Forwards to the reader mounted in this window, so the commands can be registered at start-up. */
export const bookControls: BookControls = {
  previous: () => active?.previous(),
  next: () => active?.next(),
  left: () => active?.left(),
  right: () => active?.right(),
  start: () => active?.start(),
  end: () => active?.end(),
  textSize: (way) => active?.textSize(way),
  zoom: () => active?.zoom(),
  contentsShown: () => active?.contentsShown() ?? false,
  toggleContents: () => active?.toggleContents(),
  back: () => active?.back(),
  forward: () => active?.forward(),
  columns: () => active?.columns() ?? 1,
  setColumns: (columns) => active?.setColumns(columns),
  isScrolled: () => active?.isScrolled() ?? false,
  toggleScrolled: () => active?.toggleScrolled(),
  settingsShown: () => active?.settingsShown() ?? false,
  toggleSettings: () => active?.toggleSettings(),
  isReadingAloud: () => active?.isReadingAloud() ?? false,
  readAloud: () => active?.readAloud(),
  stopReading: () => active?.stopReading(),
  isFullScreen: () => active?.isFullScreen() ?? false,
  toggleFullScreen: () => active?.toggleFullScreen(),
  leave: () => active?.leave(),
  isMarked: () => active?.isMarked() ?? false,
  toggleMark: () => active?.toggleMark(),
  rename: () => active?.rename(),
  delete: (permanently) => active?.delete(permanently),
  copyPath: () => active?.copyPath(),
  copy: () => active?.copy(),
  isLinked: () => active?.isLinked() ?? false,
  toggleLink: () => active?.toggleLink(),
};
