import {
  type CloudBadge,
  type CloudKeepOutcome,
  commands,
} from "../../bindings";
import type { CloudControls } from "../../commands/cloud-commands";
import { notify } from "../notifications/notes";
import { activePane } from "./active-pane";

/** What OneDrive was asked, then each refusal with its reason (B-28). */
export function cloudOutcomeMessage(
  outcome: CloudKeepOutcome,
  keep: boolean,
): string {
  const files = `${outcome.done} ${outcome.done === 1 ? "file" : "files"}`;
  const asked =
    outcome.done === 0
      ? []
      : [
          keep
            ? `OneDrive keeps ${files} on this device.`
            : `OneDrive frees the space of ${files}.`,
        ];
  return [...asked, ...outcome.refused].join(" ");
}

/** OneDrive's commands on the active pane's chosen files. */
export const cloudControls: CloudControls = {
  state: (): CloudBadge | null => activePane()?.cursorCloud() ?? null,
  set: (keep) => {
    const pane = activePane();
    if (pane === null) return;
    void pane.whenSelected().then(async () => {
      const items = pane.chosenItems();
      if (items === null) return;
      const result = await commands.cloudKeep({ items, keep });
      notify(
        result.status === "ok"
          ? cloudOutcomeMessage(result.data, keep)
          : result.error.message,
      );
    });
  },
};
