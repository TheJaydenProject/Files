import type { Favourite } from "../../bindings";
import "./favourites-bar.css";

/**
 * The favourites bar (`[window] favourites`): one button per favourite, opening it in
 * the source pane. A favourite whose folder is gone opens like any place, and the pane
 * says it doesn't exist.
 */
export function FavouritesBar({
  favourites,
  onOpen,
}: {
  favourites: readonly Favourite[];
  onOpen(place: string): void;
}) {
  if (favourites.length === 0) return null;
  return (
    <nav className="favourites-bar" aria-label="Favourites">
      {favourites.map((f) => (
        <button
          key={f.place}
          type="button"
          className="favourites-bar-item"
          title={f.place}
          onMouseDown={(e) => e.preventDefault()}
          onClick={() => onOpen(f.place)}
        >
          {f.name}
        </button>
      ))}
    </nav>
  );
}
