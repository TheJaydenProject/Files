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

/**
 * The question Files asks as it starts when Windows ended a session while the editor
 * held unsaved text (DESIGN 10): each copy kept and the file it came from. Open puts
 * them back; Leave them there stops asking; Not now asks again at the next start.
 */
export function recoveryQuestion(copies: readonly KeptCopy[]): Confirmation {
  const folders = [...new Set(copies.map((c) => folderOf(c.copy)))];
  // Copies from more than one session's end: the recovery folder holding them all.
  const where =
    folders.length === 1 ? (folders[0] ?? "") : folderOf(folders[0] ?? "");
  const one = copies.length === 1;
  return {
    message:
      "Windows ended your last session while Files' editor held unsaved text.",
    detail: one
      ? `Files kept a copy in ${where}. Open puts it back in the editor as unsaved changes to the file it came from. Not now asks again the next time Files starts.`
      : `Files kept a copy of each in ${where}. Open puts them back in the editor as unsaved changes to the files they came from. Not now asks again the next time Files starts.`,
    items: copies.map(
      (c) =>
        `${nameOf(c.copy)}, ${c.original === null ? "a new text never saved" : `from ${c.original}`}`,
    ),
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
    return { ...fileTab, ...written };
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
