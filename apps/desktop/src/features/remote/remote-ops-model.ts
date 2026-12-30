// Remote panes behave like folders (review F8): which job F7 and F8 start, and the words
// for commands that only work on this PC's files.
import { isRemoteAddress } from "./net-model";

/** What a command for files on this PC says in a server's folder (Rust says the same). */
export const LOCAL_ONLY_WORDS =
  "That works on files on this PC. In a server's folder, F7 copies and F8 moves to the other pane, F2 renames, Del deletes and Shift+F4 edits.";

/** Why Del in a server's folder deletes for good, in its question. */
export const REMOTE_NO_BIN = "a server has no recycle bin";

export type OtherPaneRoute =
  | { kind: "local" }
  | { kind: "download" }
  | { kind: "upload" }
  | { kind: "refused"; words: string };

/** A folder on a drive or a share. */
function isFolderHere(address: string): boolean {
  return /^[A-Za-z]:\\/.test(address) || address.startsWith("\\\\");
}

/** F7 (copy) and F8 (move) from the pane at `from` into the other pane's `to`. */
export function otherPaneRoute(
  from: string,
  to: string | null,
  mode: "copy" | "move",
): OtherPaneRoute {
  const isFromServer = isRemoteAddress(from);
  if (to !== null && isRemoteAddress(to)) {
    if (isFromServer) {
      return {
        kind: "refused",
        words: `F7 and F8 work between a server and this PC. To ${mode} from one server to another, ${mode} to a folder on this PC first.`,
      };
    }
    return { kind: "upload" };
  }
  if (to === null || !isFolderHere(to)) {
    return {
      kind: "refused",
      words: `The other pane shows no folder to ${mode} into.`,
    };
  }
  return isFromServer ? { kind: "download" } : { kind: "local" };
}
