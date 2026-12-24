/**
 * The quick filter (DESIGN Part II, "Main window: navigating"): typing a character
 * filters the pane, Space is left for selecting, Backspace deletes a character or goes
 * up when the filter is empty, and Esc clears it. `key` is `KeyboardEvent.key`, or the
 * key grammar's name ("Esc").
 */
export function applyFilterKey(
  filter: string,
  key: string,
): { filter: string; action: "none" | "up" | "clear" } {
  if (key === "Backspace") {
    if (filter === "") return { filter, action: "up" };
    // By code point, so an emoji goes in one press.
    return { filter: [...filter].slice(0, -1).join(""), action: "none" };
  }
  if (key === "Esc" || key === "Escape") {
    return filter === ""
      ? { filter, action: "none" }
      : { filter: "", action: "clear" };
  }
  if (key !== " " && [...key].length === 1) {
    return { filter: filter + key, action: "none" };
  }
  return { filter, action: "none" };
}
