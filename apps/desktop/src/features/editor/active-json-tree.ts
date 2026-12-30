import type { JsonTreeControls } from "./json-keys";

let active: JsonTreeControls | null = null;

/** The JSON tree shown in this window, or null; its own module, so the main window's
 * registry never loads the editor's code. */
export function setActiveJsonTree(controls: JsonTreeControls | null): void {
  active = controls;
}

/** Forwards to the JSON tree shown, so its commands register at start-up. */
export const jsonTreeControls: JsonTreeControls = {
  move: (step, extend) => active?.move(step, extend),
  openValue: () => active?.openValue(),
  edit: () => active?.edit(),
  rename: () => active?.rename(),
  add: (where) => active?.add(where),
  paste: (where) => active?.paste(where),
  copy: (what) => active?.copy(what),
  shift: (step) => active?.shift(step),
  remove: () => active?.remove(),
  history: (way) => active?.history(way),
  select: (how) => active?.select(how),
  fold: (how) => active?.fold(how),
  previousValue: () => active?.previousValue(),
};

/** Whether a JSON tree is shown (Copy JSON path then copies its row's path). */
export function hasJsonTree(): boolean {
  return active !== null;
}
