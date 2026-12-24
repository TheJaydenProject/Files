import type { SettingsProblem } from "../../bindings";
import type { Conflict } from "../../commands/keymap";

/** Both command names and both keys (DESIGN B-7), in the words of Part II's Keys page. */
export function describeConflict(
  c: Conflict,
  title: (id: string) => string,
): string {
  return `"${c.keys}" for ${title(c.loser)} is kept but not used: "${c.winnerKeys}" runs ${title(c.winner)}.`;
}

/** "config.toml, line 2, column 9: message", or without the position when there is none. */
export function describeProblem(p: SettingsProblem): string {
  const name = p.file.split(/[\\/]/).pop() ?? p.file;
  const where = p.line > 0 ? `, line ${p.line}, column ${p.column}` : "";
  return `${name}${where}: ${p.message}`;
}
