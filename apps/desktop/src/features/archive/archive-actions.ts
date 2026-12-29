// What the archive commands and panes do (DESIGN Part II "Archives" and "Dialogs"): ask
// for a password and hand it to Rust, extract and compress as jobs.
import {
  type ArchiveCompressRequest_Deserialize as CompressRequest,
  commands,
  type ExtractWhere,
  type Items_Deserialize as Items,
} from "../../bindings";
import type { ArchiveControls } from "../../commands/archive-commands";
import { setOverlay } from "../../overlay";
import { frameControls } from "../frame/active-frame";
import { startJobWith } from "../ops/jobs";
import { canMakeIn, isLocalFolder } from "../ops/ops-actions";
import { activePane } from "../panes/active-pane";
import {
  archiveFolder,
  archiveParts,
  compressName,
  isArchiveAddress,
  isArchiveName,
} from "./archive-model";
import { askForAll, askPassword } from "./password-queue";

/**
 * Asks for the password of the archive at `file` (saying the last one was wrong when
 * `wasWrong`) and keeps it for what Files reads from it next; false when the person
 * gives up.
 */
export async function givePassword(
  file: string,
  wasWrong: boolean,
): Promise<boolean> {
  const password = await askPassword(file, wasWrong);
  if (password === null) return false;
  await commands.archivePasswordSet({ file, password });
  return true;
}

/**
 * Starts extracting `items` to `where`: when archives need passwords first, asks for all
 * of them together (so "Use for the others" answers every one), again after a wrong one,
 * and starts again, until it runs or the person gives up. True once it runs; a refusal's
 * words go to `onRefused`.
 */
export async function runExtract(
  items: Items,
  where: ExtractWhere,
  onRefused: (message: string) => void,
): Promise<boolean> {
  while (true) {
    const asked: { now: { file: string; wasWrong: boolean }[] } = { now: [] };
    const job = await startJobWith(
      "Extract",
      async (channel) => {
        const result = await commands.archiveExtract(
          { items, to: where },
          channel,
        );
        if (result.status === "error") return result;
        if (result.data.kind === "needsPassword") {
          asked.now = result.data.asks;
          return { status: "ok", data: null };
        }
        return { status: "ok", data: result.data.job };
      },
      onRefused,
    );
    if (job !== null) return true;
    if (asked.now.length === 0) return false;
    const given = await askForAll(asked.now);
    if (given === null) return false;
    await Promise.all(
      asked.now.map((ask, at) =>
        commands.archivePasswordSet({
          file: ask.file,
          password: given[at] ?? "",
        }),
      ),
    );
  }
}

/** Starts making the archive `request` asks for; true once it runs. */
export async function runCompress(
  request: CompressRequest,
  onRefused: (message: string) => void,
): Promise<boolean> {
  const job = await startJobWith(
    "Compress",
    (channel) => commands.archiveCompress(request, channel),
    onRefused,
  );
  return job !== null;
}

/** What Extract to… asks about: the items chosen when it opened, and where it starts. */
export interface ExtractToAsk {
  items: Items;
  /** How many there are; null when Rust couldn't say. */
  count: number | null;
  /** The folder the box starts with. */
  folder: string;
}

/** What Compress to zip or 7z… asks about: the items, a name, and the two folders. */
export interface CompressAsk {
  items: Items;
  count: number | null;
  /** The name it starts with: the cursor's item, without its extension. */
  name: string;
  /** This pane's folder. */
  here: string;
  /** The other pane's folder, when it shows one on the local disk. */
  other: string | null;
}

let extractToAsk: ExtractToAsk | null = null;
let compressAsk: CompressAsk | null = null;

export function extractToAskNow(): ExtractToAsk | null {
  return extractToAsk;
}

export function compressAskNow(): CompressAsk | null {
  return compressAsk;
}

/** The other pane's folder, when it can take what is extracted or made. */
function otherFolder(isLocalOnly: boolean): string | null {
  const other = frameControls.otherPlace();
  if (other === null) return null;
  return (isLocalOnly ? isLocalFolder(other) : canMakeIn(other)) ? other : null;
}

/** What is chosen in the active pane, once every selection change has reached Rust. */
async function chosenNow(): Promise<{
  items: Items;
  count: number | null;
} | null> {
  const pane = activePane();
  if (pane === null) return null;
  await pane.whenSelected();
  const items = pane.chosenItems();
  if (items === null) return null;
  const counted = await commands.archiveCount({ items });
  return { items, count: counted.status === "ok" ? counted.data : null };
}

async function extractChosen(
  to: "here" | "ownFolder" | "otherPane",
): Promise<void> {
  const pane = activePane();
  if (pane === null || !archiveControls.canExtract()) return;
  let where: ExtractWhere = { kind: to === "here" ? "here" : "ownFolder" };
  if (to === "otherPane") {
    const other = otherFolder(false);
    if (other === null) {
      pane.notice("The other pane shows no folder to extract into.");
      return;
    }
    where = { kind: "folder", path: other };
  }
  await pane.whenSelected();
  const items = pane.chosenItems();
  if (items === null) return;
  await runExtract(items, where, pane.notice);
}

async function openExtractTo(): Promise<void> {
  const pane = activePane();
  if (pane === null || !archiveControls.canExtract()) return;
  const chosen = await chosenNow();
  if (chosen === null) return;
  extractToAsk = {
    ...chosen,
    folder: otherFolder(false) ?? archiveFolder(pane.address()),
  };
  setOverlay("extractTo");
}

async function openCompress(): Promise<void> {
  const pane = activePane();
  const name = archiveControls.compressName();
  if (pane === null || name === null || !archiveControls.canCompress()) {
    pane?.notice("Archives are made of items in a folder on the local disk.");
    return;
  }
  const chosen = await chosenNow();
  if (chosen === null) return;
  compressAsk = {
    ...chosen,
    name,
    here: pane.address(),
    other: otherFolder(true),
  };
  setOverlay("compress");
}

async function compressChosen(format: "zip" | "sevenZ"): Promise<void> {
  const pane = activePane();
  const name = archiveControls.compressName();
  if (pane === null || name === null || !archiveControls.canCompress()) return;
  await pane.whenSelected();
  const items = pane.chosenItems();
  if (items === null) return;
  await runCompress(
    { items, folder: pane.address(), name, format },
    pane.notice,
  );
}

export const archiveControls: ArchiveControls = {
  isInside: () => isArchiveAddress(activePane()?.address() ?? ""),
  askPassword: () => {
    const pane = activePane();
    const archive = archiveParts(pane?.address() ?? "");
    if (pane === null || archive === null) return;
    void givePassword(archive.file, false).then((given) => {
      if (given) pane.refresh();
    });
  },
  // Inside an archive any row; elsewhere an archive file under the cursor (a search's
  // results included: each goes beside its own archive).
  canExtract: () => {
    const pane = activePane();
    const name = pane?.cursorName() ?? null;
    if (pane === null || name === null) return false;
    if (isArchiveAddress(pane.address())) return true;
    return (
      pane.cursorPath() !== null &&
      !pane.cursorIsFolder() &&
      isArchiveName(name)
    );
  },
  extract: (to) => void extractChosen(to),
  extractTo: () => void openExtractTo(),
  // Archives are made only on the local disk (Part II), of items in a folder there.
  canCompress: () => {
    const pane = activePane();
    return (
      pane !== null &&
      pane.cursorName() !== null &&
      isLocalFolder(pane.address())
    );
  },
  compressAsk: () => void openCompress(),
  compress: (format) => void compressChosen(format),
  compressName: () => {
    const pane = activePane();
    const name = pane?.cursorName() ?? null;
    if (pane === null || name === null) return null;
    return compressName(name, pane.cursorIsFolder());
  },
};
