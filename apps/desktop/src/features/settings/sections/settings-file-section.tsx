/** Settings file: the rule for hand edits, where the file is, and a way there. */
export function SettingsFileSection({
  file,
  onOpenFolder,
}: {
  /** config.toml's full path. */
  file: string;
  onOpenFolder(): void;
}) {
  return (
    <section className="settings-section" aria-labelledby="settings-file">
      <h3 id="settings-file">Settings file</h3>
      {/* Files reads config.toml live (DESIGN B-5), so a hand edit needs no restart. */}
      <p className="settings-text">
        A setting edited in the file by hand is used as soon as the file is
        saved; keys Files does not know are kept, and so are your comments.
      </p>
      <p className="settings-path">{file}</p>
      <button type="button" className="button" onClick={onOpenFolder}>
        Open the settings folder
      </button>
    </section>
  );
}
