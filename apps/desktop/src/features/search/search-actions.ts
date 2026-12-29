// What the search commands do (DESIGN Part II "Search"): Rust runs each search as the
// listing of a search://<id> place; this keeps what each was asked, so a results pane's
// menu can run it again widened or with an option flipped.
import { useSyncExternalStore } from "react";
import { commands, type SearchConfig_Serialize } from "../../bindings";
import type { SearchControls } from "../../commands/search-commands";
import { setOverlay } from "../../overlay";
import { frameControls } from "../frame/active-frame";
import { canMakeIn } from "../ops/ops-actions";
import { type ActivePane, activePane } from "../panes/active-pane";
import { isSearchAddress, splitPath } from "./search-model";

/** A name search as it was asked. */
export interface SearchAsk {
  /** The folder searched: the tab's when it began. */
  folder: string;
  text: string;
  matchCase: boolean;
  regex: boolean;
  /** The whole PC rather than the folder. */
  everywhere: boolean;
}

/** What Files knows of a search it ran, by its results' address (lower case). */
interface Ran {
  ask: SearchAsk;
  canStartEverything: boolean;
}

const ran = new Map<string, Ran>();
/** `[search]` as config.toml has it now. */
let config: SearchConfig_Serialize = {
  everything: true,
  follow: false,
  by_folder: false,
};
const listeners = new Set<() => void>();
/** Where the search box starts: the active pane's search, or its folder. */
let start: SearchAsk = blankAsk("");

function blankAsk(folder: string): SearchAsk {
  // Nowhere to walk from This PC: it searches everywhere.
  return {
    folder,
    text: "",
    matchCase: false,
    regex: false,
    everywhere: !canMakeIn(folder),
  };
}

export function setSearchConfig(next: SearchConfig_Serialize): void {
  config = next;
  for (const listener of listeners) listener();
}

/** `[search]` for a component, which renders again when it changes. */
export function useSearchConfig(): SearchConfig_Serialize {
  return useSyncExternalStore(
    (listener) => {
      listeners.add(listener);
      return () => {
        listeners.delete(listener);
      };
    },
    () => config,
  );
}

/** What the search box starts with. */
export function searchStartNow(): SearchAsk {
  return start;
}

/** The folder a results place searched, which a tab keeps for the next start. */
export function searchFolderOf(address: string): string | null {
  return ran.get(address.toLowerCase())?.ask.folder ?? null;
}

/**
 * Runs `ask` and shows its results in `pane`; a note says why a whole-PC search reads
 * every folder (Everything stopped, missing or indexing). Resolves with why it was
 * refused (no words, a pattern that doesn't read), or null once it runs.
 */
export async function runSearch(
  pane: ActivePane,
  ask: SearchAsk,
): Promise<string | null> {
  const result = await commands.searchNamesStart(ask);
  if (result.status === "error") return result.error.message;
  ran.set(result.data.address.toLowerCase(), {
    ask,
    canStartEverything: result.data.canStartEverything,
  });
  pane.openPlace(result.data.address);
  if (result.data.note !== null) pane.notice(result.data.note);
  return null;
}

/** What the active pane's results came from. */
function ranHere(): Ran | null {
  const pane = activePane();
  if (pane === null) return null;
  return ran.get(pane.address().toLowerCase()) ?? null;
}

/** The cursor's result shown in its folder, in this pane or the other. */
function showResult(pane: ActivePane, where: "here" | "otherPane"): void {
  const path = pane.cursorPath();
  const parts = path === null ? null : splitPath(path);
  if (parts === null) return;
  if (where === "here") pane.showFile(parts.folder, parts.name);
  else frameControls.showFileInOtherPane(parts.folder, parts.name);
}

/** The active pane's search again, changed; a refusal shows under the list. */
function rerun(change: (ask: SearchAsk) => SearchAsk): void {
  const pane = activePane();
  const here = ranHere();
  if (pane === null || here === null) return;
  void runSearch(pane, change(here.ask)).then((refusal) => {
    if (refusal !== null) pane.notice(refusal);
  });
}

export const searchControls: SearchControls = {
  isResults: () => isSearchAddress(activePane()?.address() ?? ""),
  isSearching: () => {
    const pane = activePane();
    return pane !== null && isSearchAddress(pane.address()) && pane.isReading();
  },
  matchCase: () => ranHere()?.ask.matchCase ?? null,
  regex: () => ranHere()?.ask.regex ?? null,
  byFolder: () => config.by_folder,
  canStartEverything: () => ranHere()?.canStartEverything ?? false,
  startEverything: () => {
    const pane = activePane();
    void commands.searchStartEverything().then((result) => {
      pane?.notice(
        result.status === "error"
          ? result.error.message
          : "Everything is starting. Press F5 to search again once it has loaded.",
      );
    });
  },
  open: () => {
    const pane = activePane();
    if (pane === null) return;
    start = ranHere()?.ask ?? blankAsk(pane.address());
    setOverlay("search");
  },
  everywhere: () => rerun((ask) => ({ ...ask, everywhere: true })),
  toggle: (option) => rerun((ask) => ({ ...ask, [option]: !ask[option] })),
  toggleByFolder: () =>
    void commands.settingsSet({
      key: "search.by_folder",
      value: { kind: "bool", value: !config.by_folder },
    }),
  stop: () => {
    const pane = activePane();
    if (pane !== null) void commands.searchStop({ address: pane.address() });
  },
  goToFolder: () => {
    const pane = activePane();
    if (pane !== null) showResult(pane, "here");
  },
  showInOtherPane: () => {
    const pane = activePane();
    if (pane !== null) showResult(pane, "otherPane");
  },
};
