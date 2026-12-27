import { commands, type Favourite } from "../../bindings";
import type { PlacesControls } from "../../commands/places-commands";
import { setOverlay } from "../../overlay";
import { notify } from "../notifications/notes";
import { activePane } from "../panes/active-pane";

/** The favourites as config.toml has them now; the app sets it as settings arrive. */
let favourites: readonly Favourite[] = [];

export function setFavourites(list: readonly Favourite[]): void {
  favourites = list;
}

/** Rust saves the list and tells every window, which brings the new settings here. */
function report(action: string) {
  return (
    result: { status: "ok" } | { status: "error"; error: { message: string } },
  ) => {
    if (result.status === "error") {
      notify(`The favourite wasn't ${action}: ${result.error.message}`);
    }
  };
}

/** What the places commands act on: the source pane's folder and these favourites. */
export const placesControls: PlacesControls = {
  here: () => activePane()?.address() ?? null,
  isFavourite: (place) =>
    favourites.some((f) => f.place.toLowerCase() === place.toLowerCase()),
  addFavourite: (name, place) =>
    void commands.favouritesAdd({ name, place }).then(report("added")),
  removeFavourite: (place) =>
    void commands.favouritesRemove({ place }).then(report("removed")),
  goTo: () => setOverlay("goto"),
  recent: () => setOverlay("recent"),
};
