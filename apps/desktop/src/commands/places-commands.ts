import { tabTitle } from "../features/frame/tabs-model";
import { registerCommand } from "./registry";

/** What the places commands need from the window. */
export interface PlacesControls {
  /** The source pane's folder; null while no pane is active. */
  here(): string | null;
  isFavourite(place: string): boolean;
  addFavourite(name: string, place: string): void;
  removeFavourite(place: string): void;
  /** Opens the Go to folder dialog. */
  goTo(): void;
  /** Opens the Recent folders dialog. */
  recent(): void;
}

/**
 * Favourites (DESIGN Part II, "Menus": the pane menu). Each is offered only when it
 * applies, so a favourite whose folder is gone still has its Remove (Review Focus 3).
 */
export function registerPlacesCommands(places: PlacesControls): void {
  const isHereAFavourite = (): boolean | null => {
    const here = places.here();
    return here === null ? null : places.isFavourite(here);
  };
  registerCommand({
    id: "places.add-favourite",
    on: "tab",
    areas: ["main"],
    title: "Add this folder to the favourites",
    menus: [{ area: "pane", group: "favourites", order: 30 }],
    when: () => isHereAFavourite() === false,
    run: () => {
      const here = places.here();
      if (here !== null) places.addFavourite(tabTitle(here), here);
    },
  });
  registerCommand({
    id: "places.remove-favourite",
    on: "tab",
    areas: ["main"],
    title: "Remove this folder from the favourites",
    menus: [{ area: "pane", group: "favourites", order: 40 }],
    when: () => isHereAFavourite() === true,
    run: () => {
      const here = places.here();
      if (here !== null) places.removeFavourite(here);
    },
  });
  registerCommand({
    id: "places.go-to",
    on: "window",
    areas: ["main"],
    title: "Go to folder…",
    keys: ["Ctrl+G"],
    menus: [{ area: "main", group: "go", order: 30 }],
    run: () => places.goTo(),
  });
  // The breadcrumb row's clock button runs this too (Task 2.6).
  registerCommand({
    id: "places.recent",
    on: "window",
    areas: ["main"],
    title: "Recent folders…",
    keys: ["Ctrl+P"],
    menus: [{ area: "main", group: "go", order: 31 }],
    run: () => places.recent(),
  });
}
