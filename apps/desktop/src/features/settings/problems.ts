import type { SettingsProblem } from "../../bindings";

/** "config.toml, line 2, column 9: message", or without the position when there is none. */
export function describeProblem(p: SettingsProblem): string {
  const name = p.file.split(/[\\/]/).pop() ?? p.file;
  const where = p.line > 0 ? `, line ${p.line}, column ${p.column}` : "";
  return `${name}${where}: ${p.message}`;
}
