import { ROW_WORDS, type SectionProps } from "../settings-catalog";
import { SwitchRow } from "./switch-row";

/** Window: what the main window shows around the panes. */
export function WindowSection({
  config,
  isShown,
  save,
  saveError,
}: SectionProps) {
  return (
    <section className="settings-section" aria-labelledby="settings-window">
      <h3 id="settings-window">Window</h3>
      {isShown(ROW_WORDS.favourites) && (
        <SwitchRow
          settingKey="window.favourites"
          label="Favourites bar"
          help="The row of favourite places above the panes. It shows once you have a favourite."
          isOn={config.window.favourites}
          save={save}
          saveError={saveError}
        />
      )}
      {isShown(ROW_WORDS.treeFollow) && (
        <SwitchRow
          settingKey="tree.follow"
          label="The folder tree follows the active pane"
          help="The tree opens to the folder the active pane shows, as it changes."
          isOn={config.tree.follow}
          save={save}
          saveError={saveError}
        />
      )}
      {isShown(ROW_WORDS.treeWsl) && (
        <SwitchRow
          settingKey="tree.wsl"
          label="WSL distros in the folder tree"
          help="Your WSL distros show under This PC. WSL starts only when you open one."
          isOn={config.tree.wsl}
          save={save}
          saveError={saveError}
        />
      )}
    </section>
  );
}
