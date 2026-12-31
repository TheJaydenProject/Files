import type { GitBadge } from "../../bindings";

/**
 * Each git state's mark and words (DESIGN Part II "Git overlays"): a green tick for
 * clean, a blue ? for untracked; changed, staged and in conflict get letters of their
 * own.
 */
const LOOKS: Readonly<Record<GitBadge, { mark: string; words: string }>> = {
  clean: { mark: "✓", words: "Clean" },
  untracked: { mark: "?", words: "Untracked" },
  modified: { mark: "M", words: "Changed" },
  staged: { mark: "S", words: "Staged" },
  conflict: { mark: "!", words: "In conflict" },
};

export function gitLook(state: GitBadge): { mark: string; words: string } {
  return LOOKS[state];
}

/**
 * A git state's badge: `small` over a list's icon, `big` (a circle) over tiles and large
 * icons, `cell` in the Git column (the letter; clean as an outline). `isHidden`: its
 * words are read elsewhere (after the row's name), so screen readers skip the badge.
 */
export function GitMark({
  state,
  look,
  isHidden,
}: {
  state: GitBadge;
  look: "small" | "big" | "cell";
  isHidden?: boolean;
}) {
  const { mark, words } = LOOKS[state];
  const shown = look === "cell" && state === "clean" ? null : mark;
  if (isHidden === true) {
    return (
      <span
        className={`git-mark git-mark-${look}`}
        data-git={state}
        aria-hidden="true"
        title={words}
      >
        {shown}
      </span>
    );
  }
  return (
    <span
      className={`git-mark git-mark-${look}`}
      data-git={state}
      role="img"
      aria-label={words}
      title={words}
    >
      {shown}
    </span>
  );
}
