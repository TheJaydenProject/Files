import type { CloudBadge } from "../../bindings";

/**
 * Each OneDrive state's mark and words (B-28), as Explorer's Status column shows them: a
 * cloud for online only, an outlined tick for a file on this PC, a filled one for a file
 * always kept here.
 */
const LOOKS: Readonly<Record<CloudBadge, { mark: string; words: string }>> = {
  onlineOnly: { mark: "\u2601", words: "Online only" },
  onThisPc: { mark: "\u2713", words: "On this PC" },
  alwaysKept: { mark: "\u2714", words: "Always kept on this device" },
};

export function cloudWords(state: CloudBadge): string {
  return LOOKS[state].words;
}

/**
 * A cloud file's badge after its name. Its words are read after the row's name (as the
 * git badge's are), so screen readers skip the mark itself.
 */
export function CloudMark({ state }: { state: CloudBadge }) {
  const { mark, words } = LOOKS[state];
  return (
    <span
      className="cloud-mark"
      data-cloud={state}
      aria-hidden="true"
      title={words}
    >
      {mark}
    </span>
  );
}
