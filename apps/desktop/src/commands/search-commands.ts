import { registerCommand } from "./registry";

/** What the search commands ask of the window. */
export interface SearchControls {
  /** The active pane shows a search's results. */
  isResults(): boolean;
  /** Those results come from a search of the text inside files. */
  isContents(): boolean;
  /** Those results are still coming. */
  isSearching(): boolean;
  /** The results' search, as it was asked; null outside results. */
  matchCase(): boolean | null;
  regex(): boolean | null;
  /** `search.by_folder`. */
  byFolder(): boolean;
  /** The results' search read every folder because Everything is stopped. */
  canStartEverything(): boolean;
  startEverything(): void;
  /** `Ctrl+F` and `Ctrl+E`: the search box over the active pane. */
  open(what: "names" | "contents"): void;
  /** Widens the results' search to the whole PC. */
  everywhere(): void;
  /** Runs the results' search again with an option flipped. */
  toggle(option: "matchCase" | "regex"): void;
  toggleByFolder(): void;
  stop(): void;
  /** The cursor's result shown in its folder, in this pane. */
  goToFolder(): void;
  /** The cursor's result shown in its folder, in the other pane. */
  showInOtherPane(): void;
}

/**
 * Search (DESIGN Part II "Search"): `Ctrl+F` searches names and `Ctrl+E` the text inside
 * files; a results pane's menu widens a name search, flips Match case and Regular
 * expression, groups by folder, stops it, and goes to a result's folder
 * (`Ctrl+Shift+Enter`) here or in the other pane (`Alt+O`). The Search button sits at
 * slot 900.
 */
export function registerSearchCommands(controls: SearchControls): void {
  const results = () => controls.isResults();
  const pane = (order: number) => [
    { area: "pane" as const, group: "search", order },
  ];
  registerCommand({
    id: "search.names",
    on: "tab",
    areas: ["main"],
    title: "Search names",
    keys: ["Ctrl+F"],
    // Between Undo rename (140) and the window's zoom (160), as Part II's menu has it.
    menus: [{ area: "main", group: "search", order: 150 }],
    bar: 900,
    barKept: true,
    icon: "search",
    run: () => controls.open("names"),
  });
  registerCommand({
    id: "search.contents",
    on: "tab",
    areas: ["main"],
    title: "Search contents",
    keys: ["Ctrl+E"],
    menus: [{ area: "main", group: "search", order: 151 }],
    run: () => controls.open("contents"),
  });
  registerCommand({
    id: "search.everywhere",
    on: "tab",
    areas: ["main"],
    title: "Search everywhere",
    menus: pane(10),
    // Reading every file on the PC would take hours: contents stay in their folder.
    when: () => results() && !controls.isContents(),
    run: () => controls.everywhere(),
  });
  registerCommand({
    id: "search.match-case",
    on: "tab",
    areas: ["main"],
    title: "Match case",
    menus: pane(20),
    when: results,
    lit: () => controls.matchCase() === true,
    run: () => controls.toggle("matchCase"),
  });
  registerCommand({
    id: "search.regex",
    on: "tab",
    areas: ["main"],
    title: "Regular expression",
    menus: pane(21),
    when: results,
    lit: () => controls.regex() === true,
    run: () => controls.toggle("regex"),
  });
  registerCommand({
    id: "search.by-folder",
    on: "window",
    areas: ["main"],
    title: "Group the results by folder",
    menus: pane(30),
    when: results,
    lit: () => controls.byFolder(),
    run: () => controls.toggleByFolder(),
  });
  registerCommand({
    id: "search.stop",
    on: "tab",
    areas: ["main"],
    title: "Stop the search",
    menus: pane(40),
    when: () => controls.isSearching(),
    run: () => controls.stop(),
  });
  registerCommand({
    id: "search.start-everything",
    on: "window",
    areas: ["main"],
    title: "Start Everything",
    menus: pane(41),
    when: () => results() && controls.canStartEverything(),
    run: () => controls.startEverything(),
  });
  registerCommand({
    id: "search.go-to-folder",
    on: "tab",
    areas: ["main"],
    title: "Go to the result's folder",
    keys: ["Ctrl+Shift+Enter"],
    menus: pane(50),
    when: results,
    run: () => controls.goToFolder(),
  });
  registerCommand({
    id: "search.show-in-other-pane",
    on: "tab",
    areas: ["main"],
    title: "Show in other pane",
    keys: ["Alt+O"],
    menus: pane(51),
    when: results,
    run: () => controls.showInOtherPane(),
  });
}
