// What the capture commands do (DESIGN FR-16): ask the resident helper, which takes the
// capture and says how it ended (the CaptureEnded event, shown as a note).
import { commands } from "../../bindings";
import type { CaptureControls } from "../../commands/capture-commands";
import { notify } from "../notifications/notes";

export const captureControls: CaptureControls = {
  start: (kind) =>
    void commands.captureStart({ kind }).then((result) => {
      if (result.status === "error") notify(result.error.message);
    }),
};
