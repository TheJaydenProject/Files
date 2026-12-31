// The performance marks the end-to-end timings read (apps/desktop/e2e): listing:open
// when a pane starts listing a folder, then listing:first-rows and listing:sorted once
// each, from that pane alone. With two panes, the other one's renders would mark too.
import type { TabId } from "../../bindings";

let markingTab: TabId | null = null;

/** `tab` starts listing a folder: the marks of the last listing go. */
export function markListingOpen(tab: TabId): void {
  markingTab = tab;
  performance.clearMarks();
  performance.mark("listing:open");
}

/** `name`, once per listing, from the tab that opened it. */
export function markListing(
  tab: TabId,
  name: "listing:first-rows" | "listing:sorted",
): void {
  if (tab !== markingTab || performance.getEntriesByName(name).length > 0) {
    return;
  }
  performance.mark(name);
}
