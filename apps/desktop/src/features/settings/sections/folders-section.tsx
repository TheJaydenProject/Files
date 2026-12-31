import { ROW_WORDS, type SectionProps } from "../settings-catalog";
import { NumberRow } from "./number-row";
import { SwitchRow } from "./switch-row";

/** Folders: what the panes list. */
export function FoldersSection({
  config,
  isShown,
  save,
  saveError,
}: SectionProps) {
  return (
    <section className="settings-section" aria-labelledby="settings-folders">
      <h3 id="settings-folders">Folders</h3>
      {isShown(ROW_WORDS.hidden) && (
        <SwitchRow
          settingKey="folders.hidden"
          label="Show hidden files"
          help="Names that start with a dot, and files Windows marks hidden. Ctrl+H shows or hides them together with system files."
          isOn={config.folders.hidden}
          save={save}
          saveError={saveError}
        />
      )}
      {isShown(ROW_WORDS.system) && (
        <SwitchRow
          settingKey="folders.system"
          label="Show system files"
          help="Files Windows marks as its own, such as desktop.ini."
          isOn={config.folders.system}
          save={save}
          saveError={saveError}
        />
      )}
      {isShown(ROW_WORDS.previewHandlers) && (
        <SwitchRow
          settingKey="folders.preview_handlers"
          label="Preview other kinds with Windows' preview handlers"
          help="Office documents, fonts and other kinds Files can't read show in the preview through the programs Windows has for them, run in Windows' own preview process."
          isOn={config.folders.preview_handlers}
          save={save}
          saveError={saveError}
        />
      )}
      {isShown(ROW_WORDS.sizesDepth) && (
        <NumberRow
          settingKey="sizes.max_depth"
          label="Folder sizes read this many levels deep"
          unit="levels"
          help="Deeper folders aren't counted, and the size says so."
          value={config.sizes.max_depth}
          save={save}
          saveError={saveError}
        />
      )}
      {isShown(ROW_WORDS.sizesEntries) && (
        <NumberRow
          settingKey="sizes.max_entries"
          label="Folder sizes stop after this many entries"
          unit="entries"
          help="A bigger folder shows the size counted so far, and says it stopped. Each entry counted takes memory: 5,000,000 is about 1 GB."
          value={config.sizes.max_entries}
          save={save}
          saveError={saveError}
        />
      )}
    </section>
  );
}
