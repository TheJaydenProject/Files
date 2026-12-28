import type { TakeoverState_Serialize } from "../../bindings";

/**
 * The Windows section's status lines: what Files holds now (DESIGN FR-1, B-4). The
 * tray's hold on Win+E changes only when File Explorer restarts, since Explorer reads
 * DisabledHotkeys only as it starts.
 */
export function describeTakeover(state: TakeoverState_Serialize): string[] {
  const lines: string[] = [];
  if (state.folders && state.winE) {
    lines.push("Folders and Win+E open in Files now.");
  } else if (state.folders) {
    lines.push("Folders open in Files now.");
  } else if (state.winE) {
    lines.push("Win+E opens Files now.");
  }
  if (state.trayHoldsWinE) {
    lines.push(
      state.winEHeld
        ? "Win+E held by the tray"
        : "Restart File Explorer to let the tray hold Win+E.",
    );
  } else if (state.winEHeld) {
    lines.push("The tray holds Win+E until File Explorer restarts.");
  }
  return lines;
}
