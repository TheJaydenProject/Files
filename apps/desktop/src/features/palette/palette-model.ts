import { type Area, type Command, titleOf } from "../../commands/registry";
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

/** The text editor window's key areas: their commands do nothing in the main window. */
const EDITOR_AREAS: readonly Area[] = ["editor", "bytes", "jsontree"];

/**
 * The palette's rows: every command it offers whose `when` holds now. A window with
 * key areas of its own (the text editor) passes the area the keyboard is in, and gets
 * that area's commands only; the main window's leaves the editor's out.
 */
export function paletteItems(
  commands: readonly Command[],
  keysFor: (id: string) => readonly string[],
  area?: Area,
): PaletteItem[] {
  const ctx = { area: area ?? "main" } as const;
  const isOffered = (c: Command) =>
    area === undefined
      ? !c.areas.every((a) => EDITOR_AREAS.includes(a))
      : c.areas.includes(area);
  return commands
    .filter(
      (c) => c.palette !== false && isOffered(c) && (c.when?.(ctx) ?? true),
    )
    .map((c) => {
      const isEnabled = c.enabled?.(ctx) ?? true;
      return {
        id: c.id,
        title: titleOf(c, ctx),
        keys: keysFor(c.id).join(", "),
        lit: c.lit?.(ctx),
        isEnabled,
        why: isEnabled ? null : (c.why?.(ctx) ?? null),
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
