import { type Command, titleOf } from "../../commands/registry";
import { fuzzyMatch } from "../../lib/fuzzy";

/** One row of the command palette. `lit` is a toggle's state or live status text. */
export interface PaletteItem {
  id: string;
  title: string;
  keys: string;
  lit?: boolean | string;
  /** False for a greyed command: it shows, says why where it can, and doesn't run. */
  isEnabled?: boolean;
  /** Why a greyed command can't act, where it says; null otherwise. */
  why?: string | null;
}

const CTX = { area: "main" } as const;

/** The palette's rows: every command it offers whose `when` holds now. */
export function paletteItems(
  commands: readonly Command[],
  keysFor: (id: string) => readonly string[],
): PaletteItem[] {
  return commands
    .filter((c) => c.palette !== false && (c.when?.(CTX) ?? true))
    .map((c) => {
      const isEnabled = c.enabled?.(CTX) ?? true;
      return {
        id: c.id,
        title: titleOf(c, CTX),
        keys: keysFor(c.id).join(", "),
        lit: c.lit?.(CTX),
        isEnabled,
        why: isEnabled ? null : (c.why?.(CTX) ?? null),
      };
    });
}

const byTitle = (a: PaletteItem, b: PaletteItem) =>
  a.title.localeCompare(b.title);

/**
 * An empty query lists the recent commands first, most recent first, then the rest
 * A to Z. Otherwise only matches are kept, best score first, ties by title.
 */
export function rankCommands(
  query: string,
  items: readonly PaletteItem[],
  recent: readonly string[],
): PaletteItem[] {
  const q = query.trim();
  if (q === "") {
    const first = recent.flatMap((id) => items.filter((i) => i.id === id));
    const rest = items.filter((i) => !recent.includes(i.id)).sort(byTitle);
    return [...first, ...rest];
  }
  return items
    .flatMap((item) => {
      const match = fuzzyMatch(q, item.title);
      return match === null ? [] : [{ item, score: match.score }];
    })
    .sort((a, b) => b.score - a.score || byTitle(a.item, b.item))
    .map((r) => r.item);
}
