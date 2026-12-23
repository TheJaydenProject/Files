import { formatSequence, KeyParseError, parseSequence } from "./keys";
import type { Area, Command } from "./registry";

/** The `[keys]` table of config.toml, in file order (DESIGN 7.6). */
export type UserKeys = Readonly<Record<string, string | readonly string[]>>;

/** Two commands claimed one key in one area; only the winner gets it. */
export interface Conflict {
  area: Area;
  keys: string;
  winner: string;
  loser: string;
}

/** A `[keys]` line that doesn't follow the key grammar; it binds nothing. */
export interface InvalidKey {
  id: string;
  keys: string;
  message: string;
}

export interface Keymap {
  lookup(area: Area, sequence: string): string | undefined;
  /** True when `sequence` is the start of a longer bound sequence in `area`. */
  isPrefix(area: Area, sequence: string): boolean;
  /** The keys that really run the command, defaults before additions. */
  keysFor(id: string): string[];
  /** Whether the command also fires while typing in a text box. */
  inFields(id: string): boolean;
  readonly conflicts: readonly Conflict[];
  readonly invalid: readonly InvalidKey[];
}

interface Binding {
  id: string;
  keys: string;
}

/**
 * Rules (DESIGN 7.6): a user string adds beside the defaults, a user array replaces
 * them and `[]` unbinds. In one area a user key beats a default key, and between two
 * user keys the first in the file wins. A sequence beats a single chord it starts
 * with. Every loser is recorded as a conflict.
 */
export function buildKeymap(
  commands: readonly Command[],
  userKeys: UserKeys,
): Keymap {
  const byId = new Map(commands.map((c) => [c.id, c]));
  const invalid: InvalidKey[] = [];
  const normalize = (id: string, keys: readonly string[]): string[] => {
    const out: string[] = [];
    for (const k of keys) {
      try {
        const text = formatSequence(parseSequence(k));
        if (!out.includes(text)) out.push(text);
      } catch (e) {
        if (!(e instanceof KeyParseError)) throw e;
        invalid.push({ id, keys: k, message: e.message });
      }
    }
    return out;
  };

  const defaults = new Map<string, string[]>();
  for (const c of commands) defaults.set(c.id, normalize(c.id, c.keys ?? []));
  // A command's keys in display order: defaults, then what the user added.
  const configured = new Map(defaults);
  const replaced = new Set<string>();
  // User lines claim keys first, in file order, so they beat every default.
  const claims: Binding[] = [];
  for (const [id, value] of Object.entries(userKeys)) {
    // Lines for commands this window doesn't have (another window, a newer version) wait.
    const own = defaults.get(id);
    if (own === undefined) continue;
    const added = normalize(id, typeof value === "string" ? [value] : value);
    if (typeof value === "string") {
      configured.set(id, [...own, ...added.filter((k) => !own.includes(k))]);
    } else {
      replaced.add(id);
      configured.set(id, added);
    }
    for (const k of added) claims.push({ id, keys: k });
  }
  for (const c of commands) {
    if (replaced.has(c.id)) continue;
    for (const k of defaults.get(c.id) ?? [])
      claims.push({ id: c.id, keys: k });
  }

  const conflicts: Conflict[] = [];
  const tables = new Map<Area, Map<string, string>>();
  for (const claim of claims) {
    for (const area of byId.get(claim.id)?.areas ?? []) {
      let table = tables.get(area);
      if (table === undefined) {
        table = new Map();
        tables.set(area, table);
      }
      const holder = table.get(claim.keys);
      if (holder === undefined) {
        table.set(claim.keys, claim.id);
      } else if (holder !== claim.id) {
        conflicts.push({
          area,
          keys: claim.keys,
          winner: holder,
          loser: claim.id,
        });
      }
    }
  }

  const prefixes = new Map<Area, Set<string>>();
  for (const [area, table] of tables) {
    const starts = new Set<string>();
    for (const [keys, id] of [...table]) {
      const chords = keys.split(" ");
      for (let n = 1; n < chords.length; n++) {
        const prefix = chords.slice(0, n).join(" ");
        starts.add(prefix);
        const single = table.get(prefix);
        if (single !== undefined) {
          table.delete(prefix);
          conflicts.push({ area, keys: prefix, winner: id, loser: single });
        }
      }
    }
    prefixes.set(area, starts);
  }

  return {
    lookup: (area, sequence) => tables.get(area)?.get(sequence),
    isPrefix: (area, sequence) => prefixes.get(area)?.has(sequence) ?? false,
    keysFor: (id) => {
      const areas = byId.get(id)?.areas ?? [];
      return (configured.get(id) ?? []).filter((k) =>
        areas.some((area) => tables.get(area)?.get(k) === id),
      );
    },
    inFields: (id) => byId.get(id)?.inFields === true,
    conflicts,
    invalid,
  };
}
