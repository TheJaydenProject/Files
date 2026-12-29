import { ROW_WORDS, type SectionProps } from "../settings-catalog";
import { SwitchRow } from "./switch-row";

/** Git: badges on what a repository holds, and its branch in the status line. */
export function GitSection({ config, isShown, save, saveError }: SectionProps) {
  return (
    <section className="settings-section" aria-labelledby="settings-git">
      <h3 id="settings-git">Git</h3>
      {isShown(ROW_WORDS.gitShow) && (
        <SwitchRow
          settingKey="git.show"
          label="Show git state"
          help="Badges on files and folders in a repository, the Git column's state, and the branch in the status line."
          isOn={config.git.show}
          save={save}
          saveError={saveError}
        />
      )}
      {isShown(ROW_WORDS.gitClean) && (
        <SwitchRow
          settingKey="git.clean"
          label="Also mark clean files and folders"
          help="A green tick on what git tracks with nothing changed. Otherwise only changes are marked."
          isOn={config.git.clean}
          save={save}
          saveError={saveError}
        />
      )}
    </section>
  );
}
