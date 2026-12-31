import type { LinkAnswer_Serialize as LinkAnswer } from "../../bindings";
import { getCommand, titleOf } from "../../commands/registry";
import { notify } from "../notifications/notes";
import { frameControls, whenFrameMounted } from "./active-frame";

/** Said for a launch's request that came while too many already waited (Y8). */
export const TOO_MANY_WAITING =
  "Too many launches were waiting for the window: Files skipped one.";

/** What the window in front does with what a link or a later launch handed it. */
export interface LinkHandlers {
  runCommand(id: string, args: unknown): void;
  openTab(folder: string, name: string | null): void;
  connectLink(id: string): void;
  notify(message: string): void;
}

/**
 * Does what a files-app link or a later launch (`--run`, `--open-tab`, `--select`,
 * B-37) asks: a command runs as the palette would run it, so one that can't run now
 * says why instead. A window still starting (Files started by the launch) runs it,
 * and judges whether it can, once its frame mounts (13A fix X13).
 */
export function takeLinkAnswer(link: LinkAnswer, to: LinkHandlers): void {
  switch (link.kind) {
    case "command":
      if (!whenFrameMounted(() => runLinkCommand(link.id, link.args, to))) {
        to.notify(TOO_MANY_WAITING);
      }
      return;
    case "openTab":
      to.openTab(link.folder, link.name);
      return;
    case "connectLink":
      to.connectLink(link.id);
      return;
    case "notice":
      to.notify(link.message);
  }
}

function runLinkCommand(
  id: string,
  argsText: string | null,
  to: LinkHandlers,
): void {
  const command = getCommand(id);
  if (command === undefined) {
    to.notify(`Files has no command “${id}”.`);
    return;
  }
  const ctx = { area: "main" } as const;
  if (command.enabled?.(ctx) === false) {
    const why = command.why?.(ctx);
    to.notify(
      `${titleOf(command, ctx)} can't run now${why === undefined ? "." : `: ${why}`}`,
    );
    return;
  }
  if (argsText === null) {
    to.runCommand(id, undefined);
    return;
  }
  let args: unknown;
  try {
    args = JSON.parse(argsText);
  } catch {
    to.notify(`The arguments for ${id} aren't JSON.`);
    return;
  }
  to.runCommand(id, args);
}

/**
 * `folder` in a new tab beside the source pane's, the cursor on `name` when given; a
 * window still starting (Files started by the launch) opens it once its frame mounts.
 */
export function openTabAt(folder: string, name: string | null): void {
  if (!whenFrameMounted(() => frameControls.openTabAt(folder, name))) {
    notify(TOO_MANY_WAITING);
  }
}
