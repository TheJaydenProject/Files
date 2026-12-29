import { ROW_WORDS, type SectionProps } from "../settings-catalog";
import { SwitchRow } from "./switch-row";

/** Search: how a whole-PC name search runs, and how its results show. */
export function SearchSection({
  config,
  isShown,
  save,
  saveError,
}: SectionProps) {
  return (
    <section className="settings-section" aria-labelledby="settings-search">
      <h3 id="settings-search">Search</h3>
      {isShown(ROW_WORDS.searchEverything) && (
        <SwitchRow
          settingKey="search.everything"
          label="Search the whole PC with Everything"
          help="Hands a whole-PC name search to Everything when it is running. Off, every drive is read instead, which is slower. Applies to the next search."
          isOn={config.search.everything}
          save={save}
          saveError={saveError}
        />
      )}
      {isShown(ROW_WORDS.searchFollow) && (
        <SwitchRow
          settingKey="search.follow"
          label="The other pane follows the result under the cursor"
          help="In search results, the other pane shows each result's folder as the cursor moves, as Alt+O does once."
          isOn={config.search.follow}
          save={save}
          saveError={saveError}
        />
      )}
      {isShown(ROW_WORDS.searchByFolder) && (
        <SwitchRow
          settingKey="search.by_folder"
          label="Group the results by folder"
          help="A header row for each folder results were found in."
          isOn={config.search.by_folder}
          save={save}
          saveError={saveError}
        />
      )}
    </section>
  );
}
