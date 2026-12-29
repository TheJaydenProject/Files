import type { JSX } from "react";
import { type Command, listCommands, titleOf } from "../../commands/registry";
import { AdminPill } from "../ops/admin-pill";

const CTX = { area: "main" } as const;
/** Slots from here on make the right cluster (Search 900, the Admin pill 950). */
const RIGHT_CLUSTER = 900;

const bySlot = (a: Command, b: Command) => (a.bar ?? 0) - (b.bar ?? 0);

/**
 * The main toolbar's left cluster, in slot order (DESIGN Part II "Toolbars"). With the
 * File buttons off (`[window] buttons`), only the ones marked `barKept` stay.
 */
export function toolbarItems(
  commands: readonly Command[],
  showsFileButtons: boolean,
): Command[] {
  return commands
    .filter(
      (c) =>
        c.bar !== undefined &&
        c.bar < RIGHT_CLUSTER &&
        // The viewer's buttons have slots of their own, in its own toolbar.
        c.areas.includes("main") &&
        (showsFileButtons || c.barKept === true),
    )
    .sort(bySlot);
}

/** The right cluster, in slot order: pills with their own looks, whatever the File buttons. */
export function toolbarPills(commands: readonly Command[]): Command[] {
  return commands
    .filter((c) => c.bar !== undefined && c.bar >= RIGHT_CLUSTER)
    .sort(bySlot);
}

/** How each right-cluster command draws itself. */
const PILLS: Record<string, () => JSX.Element | null> = {
  "admin.toggle": AdminPill,
};

/** Segoe Fluent Icons for the toolbar's commands. */
const GLYPHS: Record<string, string> = {
  copy: "\uE8C8",
  move: "\uE8DE",
  rename: "\uE8AC",
  newFolder: "\uE8F4",
  delete: "\uE74D",
  properties: "\uE946",
  search: "\uE721",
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
  const pills = toolbarPills(listCommands());
  if (items.length === 0 && pills.length === 0) return null;
  return (
    <div className="toolbar" role="toolbar" aria-label="File buttons">
      {items.map((command) => (
        <ToolbarButton
          key={command.id}
          command={command}
          keys={keysFor(command.id)}
        />
      ))}
      {pills.map((command) => {
        // A right-cluster command without looks of its own is a plain button (Search).
        const Pill = PILLS[command.id];
        return Pill === undefined ? (
          <ToolbarButton
            key={command.id}
            command={command}
            keys={keysFor(command.id)}
          />
        ) : (
          <Pill key={command.id} />
        );
      })}
    </div>
  );
}

/** One command's icon button, saying its command and first key. */
function ToolbarButton({
  command,
  keys,
}: {
  command: Command;
  keys: readonly string[];
}) {
  const title = titleOf(command, CTX);
  return (
    <button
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
}
