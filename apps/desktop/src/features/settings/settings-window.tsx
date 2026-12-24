import { useRef, useState } from "react";
import {
  commands,
  type SettingsDto_Serialize,
  type Theme,
} from "../../bindings";
import type { InvalidKey } from "../../commands/keymap";
import { useModalDialog } from "../../components/use-modal-dialog";
import { describeProblem } from "./problems";
import "./settings-window.css";

interface SettingsWindowProps {
  settings: SettingsDto_Serialize | null;
  invalidKeys: readonly InvalidKey[];
  /** Keys that lost to another command, already in words (DESIGN B-7). */
  conflicts: readonly string[];
  onSaved(next: SettingsDto_Serialize): void;
  onClose(): void;
}

const THEMES: readonly { value: Theme; label: string }[] = [
  { value: "dark", label: "Dark" },
  { value: "light", label: "Light" },
  { value: "system", label: "Follow Windows" },
];

/** Words that find the Theme row: its label, its key, its choices. */
const THEME_WORDS = [
  "Theme",
  "look.theme",
  "Look",
  ...THEMES.map((t) => t.label),
];

/** The settings overlay (DESIGN Part II, "The Settings window"). */
export function SettingsWindow({
  settings,
  invalidKeys,
  conflicts,
  onSaved,
  onClose,
}: SettingsWindowProps) {
  const dialogRef = useRef<HTMLDialogElement>(null);
  const findRef = useRef<HTMLInputElement>(null);
  const [filter, setFilter] = useState("");
  const [saveError, setSaveError] = useState<string | null>(null);

  useModalDialog(dialogRef, findRef);

  const theme = settings?.config.look.theme ?? "dark";
  const chooseTheme = async (value: Theme) => {
    setSaveError(null);
    const result = await commands.settingsSet({
      key: "look.theme",
      value: { kind: "str", value },
    });
    if (result.status === "ok") onSaved(result.data);
    else setSaveError(result.error.message);
  };

  const q = filter.trim().toLowerCase();
  const showTheme =
    q === "" || THEME_WORDS.some((w) => w.toLowerCase().includes(q));
  const problems = settings?.problems ?? [];
  const notes = settings?.notes ?? [];

  return (
    // biome-ignore lint/a11y/useKeyWithClickEvents: the click is on the backdrop; keyboard users close with Esc or the Close button.
    <dialog
      ref={dialogRef}
      className="settings"
      aria-labelledby="settings-title"
      onCancel={(e) => {
        e.preventDefault();
        onClose();
      }}
      onClick={(e) => {
        if (e.target === dialogRef.current) onClose();
      }}
    >
      <header className="settings-header">
        <h2 id="settings-title">Settings</h2>
        <button type="button" className="button" onClick={onClose}>
          Close
        </button>
      </header>
      <label className="settings-find">
        <span>Find a setting</span>
        <input
          ref={findRef}
          type="search"
          value={filter}
          onChange={(e) => setFilter(e.target.value)}
          spellCheck={false}
          autoComplete="off"
        />
      </label>
      {(problems.length > 0 ||
        invalidKeys.length > 0 ||
        conflicts.length > 0) && (
        <div className="settings-problems" role="alert">
          {problems.map((p) => (
            <p key={`${p.file}:${p.line}:${p.column}`}>
              {describeProblem(p)}. Files keeps the last good settings until the
              file is fixed.
            </p>
          ))}
          {invalidKeys.map((k) => (
            <p key={`${k.id}:${k.keys}`}>
              In [keys], "{k.keys}" for {k.id} does nothing: {k.message}
            </p>
          ))}
          {conflicts.map((text) => (
            <p key={text}>{text}</p>
          ))}
        </div>
      )}
      {notes.length > 0 && (
        <div className="settings-notes" role="status">
          {notes.map((n) => (
            <p key={`${n.line}:${n.column}:${n.message}`}>
              {describeProblem(n)}.
            </p>
          ))}
        </div>
      )}
      {showTheme ? (
        <section className="settings-section" aria-labelledby="settings-look">
          <h3 id="settings-look">Look</h3>
          <fieldset className="settings-row">
            <legend>Theme</legend>
            <div className="settings-choices">
              {THEMES.map((t) => (
                <label key={t.value} className="settings-choice">
                  <input
                    type="radio"
                    name="look.theme"
                    value={t.value}
                    checked={theme === t.value}
                    onChange={() => void chooseTheme(t.value)}
                  />
                  {t.label}
                </label>
              ))}
            </div>
            <p className="settings-help">
              Follow Windows switches with Windows' own dark or light setting.
            </p>
            {saveError !== null && (
              <p className="settings-error" role="alert">
                The theme didn't change: {saveError}
              </p>
            )}
          </fieldset>
        </section>
      ) : (
        <p className="settings-empty" role="status">
          No setting matches "{filter.trim()}".
        </p>
      )}
    </dialog>
  );
}
