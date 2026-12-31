import type { KeptCopy_Serialize as KeptCopy } from "../../bindings";
import type { Confirmation } from "../ops/confirm";

/** "a", "a and b", "a, b and c". */
function listed(names: readonly string[]): string {
  if (names.length <= 1) return names.join("");
  return `${names.slice(0, -1).join(", ")} and ${names.at(-1)}`;
}

/**
 * The question Files asks as it starts when Windows ended the last session while the
 * editor held unsaved text (DESIGN 10): the copies kept, and where they are.
 */
export function recoveryQuestion(copies: readonly KeptCopy[]): Confirmation {
  const names = copies.map((c) => c.copy.split("\\").at(-1) ?? c.copy);
  const first = copies[0]?.copy ?? "";
  const folder = first.slice(0, Math.max(0, first.lastIndexOf("\\")));
  const one = copies.length === 1;
  return {
    message:
      "Windows ended your last session while Files' editor held unsaved text.",
    detail: `Files kept a copy of ${listed(names)} in ${folder}. Open ${one ? "it" : "them"} to save what you need over your ${one ? "file" : "files"}.`,
    confirm: "Open the copies",
    cancel: "Not now",
  };
}
