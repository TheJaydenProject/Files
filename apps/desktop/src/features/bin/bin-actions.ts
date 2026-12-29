// What the Recycle Bin's commands do (B-17): Restore puts what is chosen there back where
// it was, then the bin reads again so what went back leaves the list.
import { commands } from "../../bindings";
import type { BinControls } from "../../commands/bin-commands";
import { activePane } from "../panes/active-pane";
import { BIN_ADDRESS } from "../panes/crumbs";
import { restoredWords } from "./bin-model";

export const binControls: BinControls = {
  isBin: () => activePane()?.address() === BIN_ADDRESS,
  restore: () => {
    const pane = activePane();
    const items = pane?.chosenItems() ?? null;
    if (pane === null || items === null) return;
    void commands.binRestore({ items }).then((result) => {
      if (result.status === "error") {
        pane.notice(result.error.message);
        return;
      }
      pane.refresh();
      pane.notice(restoredWords(result.data.restored, result.data.problems));
    });
  },
};
