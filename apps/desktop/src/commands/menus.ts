import { type Command, type Ctx, type MenuArea, titleOf } from "./registry";

export type MenuEntry =
  | {
      kind: "item";
      id: string;
      title: string;
      keys: readonly string[];
      isEnabled: boolean;
      /** Why a greyed item can't act, where its command says; null otherwise. */
      why: string | null;
      /** A toggle's state (Folders first); null for an item that isn't a toggle. */
      isOn: boolean | null;
      /** The menu it opens in its place (View, Sort By); null for a plain item. */
      submenu: MenuArea | null;
    }
  | { kind: "separator" };

type MenuItem = Extract<MenuEntry, { kind: "item" }>;

/**
 * Whether the arrow keys stop on an item: every item that works, and a greyed one that
 * says why, so keyboard and screen-reader users hear the reason (final review B-9).
 * A greyed item without one is passed over.
 */
export function isReachable(item: MenuItem): boolean {
  return item.isEnabled || item.why !== null;
}

/** Whether choosing an item runs its command: never a greyed one's. */
export function runsWhenChosen(item: MenuItem): boolean {
  return item.isEnabled;
}

/**
 * One menu's entries (DESIGN 7.10): every command that lists `area`, by its `order`,
 * with a separator wherever the group changes. `when` hides an item, `enabled` greys it.
 */
export function menuEntries(
  commands: readonly Command[],
  area: MenuArea,
  ctx: Ctx,
  keysFor: (id: string) => readonly string[],
): MenuEntry[] {
  const placed = commands
    .flatMap((command) => {
      const place = command.menus?.find((m) => m.area === area);
      // `when` is asked only of the commands this menu holds.
      if (place === undefined || !(command.when?.(ctx) ?? true)) return [];
      return [{ command, place }];
    })
    .sort((a, b) => a.place.order - b.place.order);
  const entries: MenuEntry[] = [];
  let group: string | null = null;
  for (const { command, place } of placed) {
    if (group !== null && place.group !== group) {
      entries.push({ kind: "separator" });
    }
    group = place.group;
    const lit = command.lit?.(ctx);
    const isEnabled = command.enabled?.(ctx) ?? true;
    entries.push({
      kind: "item",
      id: command.id,
      title: command.menuText?.(ctx) ?? titleOf(command, ctx),
      keys: keysFor(command.id),
      isEnabled,
      why: isEnabled ? null : (command.why?.(ctx) ?? null),
      // `lit` text is live status, such as "3 running", not an on or off.
      isOn: typeof lit === "boolean" ? lit : null,
      submenu: command.submenu ?? null,
    });
  }
  return entries;
}
