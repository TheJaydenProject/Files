import type { BooksControls } from "../../commands/books-commands";
import { setOverlay } from "../../overlay";
import { activePane } from "../panes/active-pane";
import { BOOKS_ADDRESS } from "../panes/crumbs";

/** What the Books shelf's commands act on: the active pane and the overlays. */
export const booksControls: BooksControls = {
  goToBooks: () => {
    const pane = activePane();
    pane?.openPlace(BOOKS_ADDRESS);
    pane?.focusList();
  },
  chooseFolder: () => setOverlay("booksFolder"),
  isShelf: () => activePane()?.address() === BOOKS_ADDRESS,
};
