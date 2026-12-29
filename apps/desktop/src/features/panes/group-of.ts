import type { GroupBy } from "../../bindings";

/** The groupings state.toml may name (DESIGN 8.3 `group`). */
const GROUPINGS: readonly GroupBy[] = [
  "none",
  "name",
  "type",
  "size",
  "modified",
  "created",
  "accessed",
  "sha256",
  "md5",
  "sha1",
  "crc32",
  "blake3",
  "sha512",
  "git",
];

/** A tab's `group` from state.toml; anything else (a hand edit) shows no groups. */
export function groupOf(value: string): GroupBy {
  return GROUPINGS.find((by) => by === value) ?? "none";
}
