import type {
  KeptCopy_Serialize as KeptCopy,
  RestoredText_Serialize as RestoredText,
} from "../../bindings";
import type { Confirmation } from "../ops/confirm";
import type { Tab } from "./editor-store";

function folderOf(path: string): string {
  return path.slice(0, Math.max(0, path.lastIndexOf("\\")));
}

function nameOf(path: string): string {
  return path.split("\\").at(-1) ?? path;
}

/** A round's time as people read it: "2026-12-31 18-02-11" is "2026-12-31 18:02". */
function shownTime(keptAt: string): string {
  const [date, time] = keptAt.split(" ");
  const [hours, minutes] = (time ?? "").split("-");
  return date !== undefined && hours !== undefined && minutes !== undefined
    ? `${date} ${hours}:${minutes}`
    : keptAt;
}

/** One copy in the question: its file, where it came from, when it was kept, and
 * whether it's gone (review W3, W7). */
function copyLine(c: KeptCopy): string {
  const origin =
    c.original === null ? "a new text never saved" : `from ${c.original}`;
  const when = c.keptAt === "" ? "" : `, kept ${shownTime(c.keptAt)}`;
  const gone = c.isGone ? ": its copy is gone" : "";
  return `${nameOf(c.copy)}, ${origin}${when}${gone}`;
}

/**
 * The question Files asks as it starts when it kept the editor's unsaved text, as Windows
 * ended a session or a crashed editor window closed (DESIGN 10): each copy kept and the
 * file it came from. Open puts them back; Leave them there stops asking; Not now asks
 * again at the next start.
 */
export function recoveryQuestion(copies: readonly KeptCopy[]): Confirmation {
  const folders = [...new Set(copies.map((c) => folderOf(c.copy)))];
  // Copies from more than one round: the recovery folder holding them all.
  const where =
    folders.length === 1 ? (folders[0] ?? "") : folderOf(folders[0] ?? "");
  const one = copies.length === 1;
  return {
    message:
      "Files kept unsaved text from its editor when Windows ended a session or an editor window closed after a problem.",
    detail: one
      ? `Files kept a copy in ${where}. Open puts it back in the editor as unsaved changes to the file it came from. Not now asks again the next time Files starts.`
      : `Files kept a copy of each in ${where}. Open puts them back in the editor as unsaved changes to the files they came from. Not now asks again the next time Files starts.`,
    items: copies.map(copyLine),
    confirm: "Open in the editor",
    other: "Leave them there",
    cancel: "Not now",
  };
}

/**
 * The tab a kept copy goes back into: its file's own tab, written the way the file was
 * when the copy was kept, so Ctrl+S saves the file through the usual checks; or a new
 * text, whose save asks where, when the file is gone or its tab can't take the text (it
 * holds changes of its own, or isn't plain text).
 */
export function restoredTab(
  restore: RestoredText,
  fileTab: Tab | undefined,
  id: number,
): Tab {
  const written = {
    encoding: restore.encoding,
    bom: restore.bom,
    eol: restore.eol,
  };
  if (
    fileTab?.isText &&
    !fileTab.isChanged &&
    !fileTab.readOnly &&
    !fileTab.bytesOn
  ) {
    // The file as the tab knew it when the copy was kept (review W4): a save after the
    // file changed since asks first.
    return { ...fileTab, ...written, stamp: restore.stamp ?? fileTab.stamp };
  }
  return {
    id,
    path: null,
    name: restore.name,
    ...written,
    readOnly: false,
    note: null,
    size: 0,
    isBinary: false,
    isText: true,
    isChanged: true,
    cursor: 0,
    totalLines: 0,
    topLine: 0,
    stamp: null,
    formatOn: false,
    bytesOn: false,
    indent: null,
  };
}
