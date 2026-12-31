import { commands } from "../../bindings";
import { setOverlay } from "../../overlay";
import { askToConfirm, tellProblem } from "../ops/confirm";
import type { LinkActions } from "./link-actions";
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

/** What the main window's Link commands do, for real. */
export const linkActions: LinkActions = {
  ask: askToConfirm,
  setServe: async (on) => {
    const result = await commands.settingsSet({
      key: "link.serve",
      value: { kind: "bool", value: on },
    });
    if (result.status === "error") await tellProblem(result.error.message);
  },
  disconnect: async () => {
    await commands.linkDisconnect();
  },
  openSettings: () => setOverlay("linkSettings"),
};
