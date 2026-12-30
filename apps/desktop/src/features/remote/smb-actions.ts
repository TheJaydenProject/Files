// What the SMB commands do: which drives Files mapped, and the dialog each one opens
// (smb.map, smb.signin, smb.ask), through the "smb" overlay.
import { commands } from "../../bindings";
import { setOverlay } from "../../overlay";
import { notify } from "../notifications/notes";
import { activePane, paneControls } from "../panes/active-pane";
import { askDisconnect, driveLetterOf, isUncAddress } from "./smb-model";

export type SmbAsk =
  | { kind: "map"; place: string }
  | { kind: "signIn"; place: string }
  | { kind: "disconnect"; letter: string; question: string };

let ask: SmbAsk | null = null;
/** The letters Files mapped this run ("M:"), for the Disconnect drive item. */
let mapped = new Set<string>();

export function smbAskNow(): SmbAsk | null {
  return ask;
}

function open(next: SmbAsk): void {
  ask = next;
  setOverlay("smb");
}

/** Asks Rust again which drives Files mapped. */
export async function refreshMapped(): Promise<void> {
  const result = await commands.smbMapped();
  if (result.status === "ok") mapped = new Set(result.data);
}

function target(place: string | undefined): string {
  return place ?? activePane()?.address() ?? "";
}

export function canMap(place: string | undefined): boolean {
  return isUncAddress(target(place));
}

export function canDisconnect(place: string | undefined): boolean {
  const letter = driveLetterOf(target(place));
  return letter !== null && mapped.has(letter);
}

export function mapDrive(place: string | undefined): void {
  const at = target(place);
  if (!isUncAddress(at)) {
    notify(
      "Map to a drive letter works on a share, such as \\\\server\\share.",
    );
    return;
  }
  open({ kind: "map", place: at });
}

/** Disconnects a drive Files mapped; with files open, smb.ask asks first. */
export async function disconnectDrive(
  place: string | undefined,
  force = false,
): Promise<void> {
  const letter = driveLetterOf(target(place));
  if (letter === null) {
    notify("Disconnect drive works on a mapped drive, such as M:.");
    return;
  }
  const result = await commands.smbDisconnect({ letter, force });
  if (result.status === "ok") {
    setOverlay(null);
    await refreshMapped();
    notify(`${letter} is disconnected.`);
    return;
  }
  if (result.error.code === "needs_answer" && !force) {
    open({
      kind: "disconnect",
      letter,
      question: askDisconnect(letter, true),
    });
    return;
  }
  notify(result.error.message);
}

export function signIn(place?: string): void {
  open({ kind: "signIn", place: target(place) });
}

/** After a sign-in or a mapping, the pane reads its folder again. */
export function refreshPane(): void {
  paneControls.refresh();
}
