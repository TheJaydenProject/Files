import { COLUMNS } from "../bindings";
import { registerCommand } from "./registry";

/** The active pane's columns, which these commands read and change. */
export interface ColumnsControls {
  /** The tab's columns (Part II's ids, "name" first); null while no pane is active. */
  columns(): readonly string[] | null;
  setColumns(columns: string[]): void;
  /** This PC, whose drive columns are fixed. */
  isPc(): boolean;
  /** Sizes a column to fit what it shows; null sizes them all. */
  fit(column: string | null): void;
  /** Moves the keyboard focus to the column titles. */
  focusHeader(): void;
}

/** The Columns menu's groups, in Part II's order; the general columns come first. */
const SUBJECTS: readonly string[] = [
  "general",
  "nameAndPath",
  "dateAndTime",
  "picture",
  "checksums",
];

/**
 * The column titles' menu (DESIGN Part II "Columns, sorting, grouping"): a Columns
 * submenu with a toggle per folder column grouped by subject, Size column to fit, and
 * Size all columns to fit (Ctrl++, the numpad's plus); Go to the column header from the
 * palette.
 */
export function registerColumnsCommands(columns: ColumnsControls): void {
  registerCommand({
    id: "columns.menu",
    on: "tab",
    areas: ["main"],
    title: "Columns",
    submenu: "columns",
    menus: [{ area: "header", group: "columns", order: 10 }],
    when: () => !columns.isPc(),
    palette: false,
    run: () => {},
  });
  registerCommand({
    id: "columns.fit",
    on: "tab",
    areas: ["main"],
    title: "Size column to fit",
    menus: [{ area: "header", group: "fit", order: 40 }],
    // It needs the column the menu was opened on; the palette has Size all columns.
    palette: false,
    run: (_ctx, args) => columns.fit(columnOf(args)),
  });
  registerCommand({
    id: "columns.fit-all",
    on: "tab",
    areas: ["main"],
    title: "Size all columns to fit",
    keys: ["Ctrl++"],
    menus: [{ area: "header", group: "fit", order: 41 }],
    run: () => columns.fit(null),
  });
  registerCommand({
    id: "columns.go-to-header",
    on: "tab",
    areas: ["main"],
    title: "Go to the column header",
    run: () => columns.focusHeader(),
  });
  for (const column of COLUMNS) {
    const subject = SUBJECTS.indexOf(column.subject);
    const isFolderColumn =
      column.places === "folders" || column.places === "foldersAndPc";
    if (subject < 0 || !isFolderColumn) continue;
    registerCommand({
      id: `columns.show.${column.id}`,
      on: "tab",
      areas: ["main"],
      title: column.title,
      menus: [
        {
          area: "columns",
          group: column.subject,
          order: subject * 100 + column.place,
        },
      ],
      when: () => !columns.isPc(),
      lit: () => columns.columns()?.includes(column.id) === true,
      palette: false,
      run: () => {
        const now = columns.columns();
        if (now === null) return;
        columns.setColumns(
          now.includes(column.id)
            ? now.filter((id) => id !== column.id)
            : [...now, column.id],
        );
      },
    });
  }
}

/** The column a header menu was opened on; null for the name, or none. */
function columnOf(args: unknown): string | null {
  const column = (args as { column?: unknown } | undefined)?.column;
  return typeof column === "string" && column !== "name" ? column : null;
}
