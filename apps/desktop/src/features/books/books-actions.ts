import { commands } from "../../bindings";
import type { BooksControls } from "../../commands/books-commands";
import { setOverlay } from "../../overlay";
import { frameControls } from "../frame/active-frame";
import { isLocalFolder } from "../ops/ops-actions";
import { activePane } from "../panes/active-pane";
import { BOOKS_ADDRESS } from "../panes/crumbs";
import { folderToOffer } from "./books-folder";

/** The folder Books folder... offers as "the folder shown", worked out as it opened. */
let folderOffered = "";

export function booksFolderOfferNow(): string {
  return folderOffered;
}

/** What the Books shelf's commands act on: the active pane and the overlays. */
export const booksControls: BooksControls = {
  goToBooks: () => {
    const pane = activePane();
    pane?.openPlace(BOOKS_ADDRESS);
    pane?.focusList();
  },
  chooseFolder: () => {
    void commands.recentsList().then((recents) => {
      folderOffered = folderToOffer(
        frameControls.otherPlace(),
        recents.status === "ok" ? recents.data : [],
        isLocalFolder,
      );
      setOverlay("booksFolder");
    });
  },
  isShelf: () => activePane()?.address() === BOOKS_ADDRESS,
};
