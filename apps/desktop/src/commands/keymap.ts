import { formatSequence, KeyParseError, parseSequence } from "./keys";
import type { Area, Command } from "./registry";

/** The `[keys]` table of config.toml, in file order (DESIGN 7.6). */
export type UserKeys = Readonly<Record<string, string | readonly string[]>>;

/** Two commands claimed one key in one area; only the winner gets it. */
export interface Conflict {
  area: Area;
  /** The loser's keys, which stay in its list but do nothing. */
  keys: string;
  winner: string;
  /** What the winner holds: the same keys, or one that starts or extends them. */
  winnerKeys: string;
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
  /** The command's keys in display order, also the ones another command holds. */
  listedKeys(id: string): string[];
  /** Whether the command also fires while typing in a text box. */
  inFields(id: string): boolean;
  readonly conflicts: readonly Conflict[];
  readonly invalid: readonly InvalidKey[];
}

interface Binding {
  id: string;
  keys: string;
  /** A line from [keys] rather than a built-in key. */
  isUser: boolean;
  /** Claim order: your lines in file order, then built-in keys in registry order. */
  rank: number;
}

/**
 * Rules (DESIGN 7.6): a user string adds beside the defaults, a user array replaces
 * them and `[]` unbinds. In one area a key you set beats a built-in key, also when one
 * starts the other (`Ctrl+K` against `Ctrl+K V`), and between two of your own the first
 * in the file wins. Between two built-in keys, a sequence beats a single chord it starts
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
    // A list whose every key was unreadable is a typo, reported above, not "no keys":
    // only an empty list unbinds (Review Focus 4: a bad line is ignored).
    if (typeof value !== "string" && value.length > 0 && added.length === 0) {
      continue;
    }
    if (typeof value === "string") {
      configured.set(id, [...own, ...added.filter((k) => !own.includes(k))]);
    } else {
      replaced.add(id);
      configured.set(id, added);
    }
    for (const k of added) {
      claims.push({ id, keys: k, isUser: true, rank: claims.length });
    }
  }
  for (const c of commands) {
    if (replaced.has(c.id)) continue;
    for (const k of defaults.get(c.id) ?? []) {
      claims.push({ id: c.id, keys: k, isUser: false, rank: claims.length });
    }
  }

  const conflicts: Conflict[] = [];
  const tables = new Map<Area, Map<string, Binding>>();
  for (const claim of claims) {
    for (const area of byId.get(claim.id)?.areas ?? []) {
      let table = tables.get(area);
      if (table === undefined) {
        table = new Map();
        tables.set(area, table);
      }
      const holder = table.get(claim.keys);
      if (holder === undefined) {
        table.set(claim.keys, claim);
      } else if (holder.id !== claim.id) {
        conflicts.push({
          area,
          keys: claim.keys,
          winner: holder.id,
          winnerKeys: holder.keys,
          loser: claim.id,
        });
      }
    }
  }

  // A key that starts another (`Ctrl+K` and `Ctrl+K V`) can't both work: the first would
  // fire before the second chord arrives. Keep them in winning order and drop the rest.
  // SIMPLIFICATION: compares every pair in an area, O(n^2); a few hundred keys take well
  // under a millisecond and only when settings change. Upgrade: sort the key texts, so
  // a prefix sits right before the sequences it starts, and compare neighbours.
  const prefixes = new Map<Area, Set<string>>();
  for (const [area, table] of tables) {
    const kept: Binding[] = [];
    for (const binding of [...table.values()].sort(winsFirst)) {
      const rival = kept.find(
        (k) =>
          startsWith(k.keys, binding.keys) || startsWith(binding.keys, k.keys),
      );
      if (rival === undefined) {
        kept.push(binding);
        continue;
      }
      table.delete(binding.keys);
      conflicts.push({
        area,
        keys: binding.keys,
        winner: rival.id,
        winnerKeys: rival.keys,
        loser: binding.id,
      });
    }
    const starts = new Set<string>();
    for (const binding of kept) {
      const chords = binding.keys.split(" ");
      for (let n = 1; n < chords.length; n++) {
        starts.add(chords.slice(0, n).join(" "));
      }
    }
    prefixes.set(area, starts);
  }

  return {
    lookup: (area, sequence) => tables.get(area)?.get(sequence)?.id,
    isPrefix: (area, sequence) => prefixes.get(area)?.has(sequence) ?? false,
    keysFor: (id) => {
      const areas = byId.get(id)?.areas ?? [];
      return (configured.get(id) ?? []).filter((k) =>
        areas.some((area) => tables.get(area)?.get(k)?.id === id),
      );
    },
    listedKeys: (id) => [...(configured.get(id) ?? [])],
    inFields: (id) => byId.get(id)?.inFields === true,
    conflicts,
    invalid,
  };
}

/** Your keys first, in file order; then built-in keys, longer sequences first. */
function winsFirst(a: Binding, b: Binding): number {
  if (a.isUser !== b.isUser) return a.isUser ? -1 : 1;
  if (a.isUser) return a.rank - b.rank;
  return chordCount(b) - chordCount(a) || a.rank - b.rank;
}

function chordCount(binding: Binding): number {
  return binding.keys.split(" ").length;
}

/** Whether `sequence` begins with all of `start`'s chords and has more after them. */
function startsWith(sequence: string, start: string): boolean {
  return sequence.startsWith(`${start} `);
}
