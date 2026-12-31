import { type Command, registerCommand } from "../../commands/registry";

/** What the Link window's commands ask of it. */
export interface LinkControls {
  toggleFullScreen(): void;
  isFullScreen(): boolean;
  toggleDetails(): void;
  detailsShown(): boolean;
  fit(): void;
  realPixels(): void;
  fits(): boolean;
}

/** What the Link window shows now, as its own state has it. */
export interface LinkView {
  fits: boolean;
  isFullScreen: boolean;
  showsDetails: boolean;
}

/** Whether toolbar button `id` shows pressed: read from the window's state while it
 * renders, never from outside it (K16). */
export function toolbarPressed(id: string, view: LinkView): boolean {
  switch (id) {
    case "link.full-screen":
      return view.isFullScreen;
    case "link.details":
      return view.showsDetails;
    case "link.fit":
      return view.fits;
    case "link.real-pixels":
      return !view.fits;
    default:
      return false;
  }
}

/**
 * The Link window's commands (DESIGN Part II "Link window"): F11 full screen,
 * Ctrl+Shift+D delay details, and the zoom commands Fit to window and Real pixels. Every
 * other key goes to the remote PC, so these are all the window keeps.
 */
export function registerLinkCommands(controls: LinkControls): void {
  const add = (
    command: Omit<Command, "on" | "areas"> & { on?: Command["on"] },
  ) =>
    registerCommand({
      on: "window",
      areas: ["link"],
      // Only a Link window can run these: the main window's palette doesn't offer them.
      palette: false,
      ...command,
    });
  add({
    id: "link.full-screen",
    title: "Full screen",
    keys: ["F11"],
    bar: 10,
    lit: () => controls.isFullScreen(),
    run: () => controls.toggleFullScreen(),
  });
  add({
    id: "link.details",
    title: "Delay details",
    keys: ["Ctrl+Shift+D"],
    bar: 20,
    lit: () => controls.detailsShown(),
    run: () => controls.toggleDetails(),
  });
  add({
    id: "link.fit",
    title: "Fit to window",
    bar: 30,
    lit: () => controls.fits(),
    run: () => controls.fit(),
  });
  add({
    id: "link.real-pixels",
    title: "Real pixels",
    bar: 40,
    lit: () => !controls.fits(),
    run: () => controls.realPixels(),
  });
}
