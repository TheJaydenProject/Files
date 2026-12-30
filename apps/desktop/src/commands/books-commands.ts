import { type Command, registerCommand } from "./registry";

/** What the Books shelf's commands ask of the main window. */
export interface BooksControls {
  /** The active pane to `books://Books`. */
  goToBooks(): void;
  /** Books folder… (`books.folder`). */
  chooseFolder(): void;
  /** The active pane shows the Books shelf. */
  isShelf(): boolean;
}

/** Part II's words for a books' server command until one is set up (Q-4). */
export const NO_BOOKS_SERVER = "Needs the books' server, not set up yet.";

/**
 * The Books shelf's commands (DESIGN Part II "PDF and books", "Menus"): Ctrl+B goes there,
 * and a books pane's menu adds Sync books, Connect the books' server, Books folder…,
 * Upload again and Delete here; all but Books folder… need the books' server, so they
 * show greyed and say so.
 */
export function registerBooksCommands(controls: BooksControls): void {
  registerCommand({
    id: "places.books",
    on: "tab",
    areas: ["main"],
    title: "Go to Books",
    keys: ["Ctrl+B"],
    run: () => controls.goToBooks(),
  });
  const shelfItem = (
    command: Omit<Command, "on" | "areas" | "menus" | "when">,
    order: number,
    isInRowMenu = false,
  ) =>
    registerCommand({
      on: "tab",
      areas: ["main"],
      menus: [
        { area: "pane", group: "books", order: 900 + order },
        // Part II's row menu: "Upload again / Delete here (books panes)".
        ...(isInRowMenu
          ? [{ area: "row" as const, group: "books", order: 900 + order }]
          : []),
      ],
      when: () => controls.isShelf(),
      ...command,
    });
  const needsServer = (
    id: string,
    title: string,
    order: number,
    isInRowMenu = false,
  ) =>
    shelfItem(
      {
        id,
        title,
        enabled: () => false,
        why: () => NO_BOOKS_SERVER,
        run: () => {},
      },
      order,
      isInRowMenu,
    );
  needsServer("books.sync", "Sync books", 1);
  needsServer("books.connect", "Connect the books' server", 2);
  shelfItem(
    {
      id: "books.folder",
      title: "Books folder…",
      run: () => controls.chooseFolder(),
    },
    3,
  );
  needsServer("books.upload-again", "Upload again", 4, true);
  needsServer("books.delete-here", "Delete here", 5, true);
}
