import { commands, type GitConfig_Serialize } from "../../bindings";
import type { GitControls } from "../../commands/git-commands";

/** `[git]` as config.toml has it now; config.toml's defaults until the settings load. */
let git: GitConfig_Serialize = { show: true, clean: false };

export function setGitConfig(next: GitConfig_Serialize): void {
  git = next;
}

/** "Show git state" flips `git.show`, which every window hears of. */
export const gitControls: GitControls = {
  shows: () => git.show,
  toggleShows: () =>
    void commands.settingsSet({
      key: "git.show",
      value: { kind: "bool", value: !git.show },
    }),
};
