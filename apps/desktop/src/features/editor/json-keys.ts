import { registerCommand } from "../../commands/registry";

/** What the JSON tree's keys ask of the tree. */
export interface JsonTreeControls {
  move(step: 1 | -1, extend: boolean): void;
  openValue(): void;
  edit(): void;
  rename(): void;
  add(where: "after" | "before"): void;
  paste(where: "after" | "before"): void;
  copy(what: "node" | "member" | "key" | "path"): void;
  shift(step: 1 | -1): void;
  remove(): void;
  history(way: "undo" | "redo"): void;
  select(how: "line" | "all" | "none"): void;
  fold(
    how:
      | "toggle"
      | "open"
      | "close"
      | "open-below"
      | "close-below"
      | "open-all"
      | "close-all",
  ): void;
  previousValue(): void;
}

/**
 * The JSON tree's keys (Part II "Text editor window", vim-style), in their own key
 * area: they work while the tree has the keyboard. Ctrl+Shift+C (copy the path) is the
 * editor's Copy JSON path, which works here too.
 */
export function registerJsonTreeCommands(controls: JsonTreeControls): void {
  const add = (id: string, title: string, keys: string[], run: () => void) =>
    registerCommand({
      id: `jsontree.${id}`,
      on: "window",
      areas: ["jsontree"],
      title,
      keys,
      palette: false,
      run,
    });
  add("up", "Up", ["Up"], () => controls.move(-1, false));
  add("down", "Down", ["Down"], () => controls.move(1, false));
  add("open-value", "Open the value", ["Enter"], () => controls.openValue());
  add("edit", "Edit the value", ["I"], () => controls.edit());
  add("rename", "Rename the key", ["R", "F2"], () => controls.rename());
  add("add-after", "Add after", ["O", "Insert"], () => controls.add("after"));
  add("add-before", "Add before", ["Shift+O"], () => controls.add("before"));
  add("paste", "Paste after", ["P", "Ctrl+V"], () => controls.paste("after"));
  add("paste-before", "Paste before", ["Shift+P"], () =>
    controls.paste("before"),
  );
  add("copy-node", "Copy the node", ["Y Y", "Ctrl+C"], () =>
    controls.copy("node"),
  );
  add("copy-member", "Copy the member", ["Y M"], () => controls.copy("member"));
  add("copy-key", "Copy the key", ["Y K"], () => controls.copy("key"));
  add("copy-path", "Copy the path", ["Shift+Y"], () => controls.copy("path"));
  add("move-up", "Move up", ["Shift+K", "Alt+Up"], () => controls.shift(-1));
  add("move-down", "Move down", ["Shift+J", "Alt+Down"], () =>
    controls.shift(1),
  );
  add("remove", "Remove", ["D D", "Del"], () => controls.remove());
  add("undo", "Undo", ["U", "Ctrl+Z"], () => controls.history("undo"));
  add("redo", "Redo", ["Ctrl+R", "Ctrl+Y"], () => controls.history("redo"));
  add("select-line", "Select the line", ["Shift+V"], () =>
    controls.select("line"),
  );
  add("select-all", "Select all", ["Ctrl+A"], () => controls.select("all"));
  add("extend-up", "Extend the selection up", ["Shift+Up"], () =>
    controls.move(-1, true),
  );
  add("extend-down", "Extend the selection down", ["Shift+Down"], () =>
    controls.move(1, true),
  );
  add("deselect", "Deselect", ["Esc"], () => controls.select("none"));
  add("toggle", "Open or close", ["Space", "Z A"], () =>
    controls.fold("toggle"),
  );
  add("expand", "Open", ["Z O"], () => controls.fold("open"));
  add("collapse", "Close", ["Z C"], () => controls.fold("close"));
  add(
    "expand-below",
    "Open everything below",
    ["Z Shift+O", "Shift+Right"],
    () => controls.fold("open-below"),
  );
  add(
    "collapse-below",
    "Close everything below",
    ["Z Shift+C", "Shift+Left"],
    () => controls.fold("close-below"),
  );
  add("expand-all", "Open all", ["Z Shift+R"], () => controls.fold("open-all"));
  add("collapse-all", "Close all", ["Z Shift+M"], () =>
    controls.fold("close-all"),
  );
  add("previous-value", "Previous value", ["[ V"], () =>
    controls.previousValue(),
  );
}
