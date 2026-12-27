import { type Command, listCommands, titleOf } from "../../commands/registry";

const CTX = { area: "main" } as const;

/**
 * The main toolbar's commands, in slot order (DESIGN Part II "Toolbars"). With the
 * File buttons off (`[window] buttons`), only the ones marked `barKept` stay.
 */
export function toolbarItems(
  commands: readonly Command[],
  showsFileButtons: boolean,
): Command[] {
  return commands
    .filter(
      (c) => c.bar !== undefined && (showsFileButtons || c.barKept === true),
    )
    .sort((a, b) => (a.bar ?? 0) - (b.bar ?? 0));
}

/** Segoe Fluent Icons for the toolbar's commands. */
const GLYPHS: Record<string, string> = {
  copy: "\uE8C8",
  move: "\uE8DE",
  rename: "\uE8AC",
  newFolder: "\uE8F4",
  delete: "\uE74D",
  properties: "\uE946",
};

/**
 * The icon row right of the window tabs: Copy Files, Move, Rename, New Folder, Delete
 * and Properties when the File buttons are on. Each says its command and key; the keys
 * and the palette reach every one, so the buttons stay out of the Tab order.
 */
export function Toolbar({
  showsFileButtons,
  keysFor,
}: {
  showsFileButtons: boolean;
  keysFor(id: string): readonly string[];
}) {
  const items = toolbarItems(listCommands(), showsFileButtons);
  if (items.length === 0) return null;
  return (
    <div className="toolbar" role="toolbar" aria-label="File buttons">
      {items.map((command) => {
        const title = titleOf(command, CTX);
        const keys = keysFor(command.id);
        return (
          <button
            key={command.id}
            type="button"
            className="toolbar-button"
            title={keys.length > 0 ? `${title} (${keys[0]})` : title}
            aria-label={title}
            aria-keyshortcuts={keys.length > 0 ? keys.join(" ") : undefined}
            tabIndex={-1}
            // The list keeps the keyboard focus, as with the column titles.
            onMouseDown={(e) => e.preventDefault()}
            onClick={() => void command.run(CTX)}
          >
            {GLYPHS[command.icon ?? ""] ?? title}
          </button>
        );
      })}
    </div>
  );
}
