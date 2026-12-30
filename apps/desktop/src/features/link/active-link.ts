import type { LinkControls } from "./link-commands";

let active: LinkControls | null = null;

/** The Link window's own controls while it's mounted; other windows have none. */
export function setActiveLink(controls: LinkControls | null): void {
  active = controls;
}

/** Forwards to the Link window mounted here, so the commands can be registered at start. */
export const linkControls: LinkControls = {
  toggleFullScreen: () => active?.toggleFullScreen(),
  isFullScreen: () => active?.isFullScreen() ?? false,
  toggleDetails: () => active?.toggleDetails(),
  detailsShown: () => active?.detailsShown() ?? false,
  fit: () => active?.fit(),
  realPixels: () => active?.realPixels(),
  fits: () => active?.fits() ?? true,
};
