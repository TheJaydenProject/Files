// What the capture commands do (DESIGN FR-16): ask the resident helper, which takes the
// capture and says how it ended (the CaptureEnded event, shown as a note); MP4s of GIFs
// are made here ("Make an MP4 of the GIF", "As MP4 instead").
import { commands } from "../../bindings";
import type { CaptureControls } from "../../commands/capture-commands";
import { endNote, notify } from "../notifications/notes";
import { activePane } from "../panes/active-pane";

/** The last GIF recorded since this window opened, for "As MP4 instead". */
let lastGif: string | null = null;

export function isGifName(name: string): boolean {
  return name.toLowerCase().endsWith(".gif");
}

/** A capture ended (CaptureEnded): a GIF is kept for "As MP4 instead". */
export function rememberCapture(path: string | null): void {
  if (path !== null && isGifName(path)) lastGif = path;
}

function nameOf(path: string): string {
  return path.slice(
    Math.max(path.lastIndexOf("\\"), path.lastIndexOf("/")) + 1,
  );
}

async function makeMp4(): Promise<void> {
  const pane = activePane();
  if (pane === null) return;
  await pane.whenSelected();
  const items = pane.chosenItems();
  if (items === null) return;
  const note = notify("Making an MP4 of the GIF…", true);
  const result = await commands.captureGifToMp4(items);
  if (result.status === "error") {
    endNote(note, result.error.message);
    return;
  }
  const made = result.data.map(nameOf);
  endNote(
    note,
    made.length === 1 ? `Made ${made[0]}.` : `Made ${made.length} MP4s.`,
  );
}

async function asMp4Instead(): Promise<void> {
  const gif = lastGif;
  if (gif === null) return;
  const note = notify(`Making an MP4 of ${nameOf(gif)}…`, true);
  const result = await commands.captureAsMp4Instead(gif);
  if (result.status === "error") {
    endNote(note, result.error.message);
    return;
  }
  lastGif = null;
  endNote(
    note,
    `Made ${nameOf(result.data)}, and put the GIF in the Recycle Bin.`,
  );
}

export const captureControls: CaptureControls = {
  start: (kind) =>
    void commands.captureStart({ kind }).then((result) => {
      if (result.status === "error") notify(result.error.message);
    }),
  isGifHere: () => {
    const pane = activePane();
    const name = pane?.cursorName() ?? null;
    return (
      pane !== null &&
      name !== null &&
      pane.cursorPath() !== null &&
      !pane.cursorIsFolder() &&
      isGifName(name)
    );
  },
  makeMp4: () => void makeMp4(),
  hasRecordedGif: () => lastGif !== null,
  asMp4Instead: () => void asMp4Instead(),
};
