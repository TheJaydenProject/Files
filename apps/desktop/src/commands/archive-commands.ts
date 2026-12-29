import { registerCommand } from "./registry";

/** What the archive commands ask of the window. */
export interface ArchiveControls {
  /** The active pane shows a folder inside an archive. */
  isInside(): boolean;
  /** archive.password for that archive, then its folder read again. */
  askPassword(): void;
  /** Extract has something to act on: an archive under the cursor, or a row inside one. */
  canExtract(): boolean;
  /** Extracts what is chosen here, beside the archive, into a folder of its name, or into the other pane's folder. */
  extract(to: "here" | "ownFolder" | "otherPane"): void;
  /** Extract to… (archive.extractTo): asks which folder, then extracts there. */
  extractTo(): void;
  /** Compressing has something to act on: a row in a folder on the local disk. */
  canCompress(): boolean;
  /** Compress to zip or 7z… (archive.compress): asks the name, format and folder. */
  compressAsk(): void;
  /** One click: an archive named for the cursor's item, in this pane's folder. */
  compress(format: "zip" | "sevenZ"): void;
  /** The name a one-click archive takes, before its ending; null without a row. */
  compressName(): string | null;
}

/** A place in a menu's archive group. */
const at = (area: "archive" | "pane" | "row", order: number) => ({
  area,
  group: "archive",
  order,
});

/**
 * Archives as folders (DESIGN Part II "Archives", B-18): inside one, its password can be
 * given again (archive.password), as after giving up when it was asked for. Extract here,
 * to a folder of its name (Alt+F9), to… and to the other pane; Compress to zip or 7z…
 * (Alt+P) and its one-click twins, named for the item ("menuText": the real name).
 */
export function registerArchiveCommands(controls: ArchiveControls): void {
  registerCommand({
    id: "archive.password",
    on: "tab",
    areas: ["main"],
    title: "Archive password…",
    menus: [{ area: "pane", group: "archive", order: 10 }],
    when: () => controls.isInside(),
    run: () => controls.askPassword(),
  });
  const extracting = () => controls.canExtract();
  registerCommand({
    id: "archive.extract-here",
    on: "tab",
    areas: ["main"],
    title: "Extract here",
    menus: [at("archive", 20), at("pane", 20), at("row", 20)],
    when: extracting,
    run: () => controls.extract("here"),
  });
  registerCommand({
    id: "archive.extract-folder",
    on: "tab",
    areas: ["main"],
    title: "Extract to a folder of its name",
    keys: ["Alt+F9"],
    menus: [at("archive", 10), at("pane", 21), at("row", 21)],
    when: extracting,
    run: () => controls.extract("ownFolder"),
  });
  registerCommand({
    id: "archive.extract-to",
    on: "tab",
    areas: ["main"],
    title: "Extract to…",
    menus: [at("archive", 30), at("pane", 22), at("row", 22)],
    when: extracting,
    run: () => controls.extractTo(),
  });
  registerCommand({
    id: "archive.extract-other",
    on: "tab",
    areas: ["main"],
    title: "Extract to the other pane",
    menus: [at("pane", 23), at("row", 23)],
    when: extracting,
    run: () => controls.extract("otherPane"),
  });
  const compressing = () => controls.canCompress();
  const named = (ending: string) =>
    `Compress to "${controls.compressName() ?? "archive"}${ending}"`;
  registerCommand({
    id: "archive.compress",
    on: "tab",
    areas: ["main"],
    title: "Compress to zip or 7z…",
    keys: ["Alt+P"],
    menus: [at("pane", 30), at("row", 30)],
    when: compressing,
    run: () => controls.compressAsk(),
  });
  registerCommand({
    id: "archive.compress-zip",
    on: "tab",
    areas: ["main"],
    title: "Compress to a zip of its name",
    menus: [at("archive", 40), at("row", 31)],
    menuText: () => named(".zip"),
    when: compressing,
    run: () => controls.compress("zip"),
  });
  registerCommand({
    id: "archive.compress-7z",
    on: "tab",
    areas: ["main"],
    title: "Compress to a 7z of its name",
    menus: [at("archive", 41), at("row", 32)],
    menuText: () => named(".7z"),
    when: compressing,
    run: () => controls.compress("sevenZ"),
  });
}
