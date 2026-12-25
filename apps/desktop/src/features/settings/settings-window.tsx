import { useRef, useState } from "react";
import {
  commands,
  type Material,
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

const MATERIALS: readonly { value: Material; label: string }[] = [
  { value: "mica", label: "Mica" },
  { value: "mica-alt", label: "Mica Alt" },
  { value: "acrylic", label: "Acrylic" },
  { value: "blur", label: "Blur" },
  { value: "none", label: "None" },
];

/** Words that find each row: its label, its key, its choices. */
const THEME_WORDS = [
  "Theme",
  "look.theme",
  "Look",
  ...THEMES.map((t) => t.label),
];
const MATERIAL_WORDS = [
  "Window material",
  "look.material",
  "Look",
  "backdrop",
  "transparency",
  ...MATERIALS.map((m) => m.label),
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
  const [saveError, setSaveError] = useState<{
    key: string;
    message: string;
  } | null>(null);

  useModalDialog(dialogRef, findRef);

  const theme = settings?.config.look.theme ?? "dark";
  const material = settings?.config.look.material ?? "mica";
  const choose = async (key: string, value: string) => {
    setSaveError(null);
    const result = await commands.settingsSet({
      key,
      value: { kind: "str", value },
    });
    if (result.status === "ok") onSaved(result.data);
    else setSaveError({ key, message: result.error.message });
  };

  const q = filter.trim().toLowerCase();
  const matches = (words: readonly string[]) =>
    q === "" || words.some((w) => w.toLowerCase().includes(q));
  const showTheme = matches(THEME_WORDS);
  const showMaterial = matches(MATERIAL_WORDS);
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
      {showTheme || showMaterial ? (
        <section className="settings-section" aria-labelledby="settings-look">
          <h3 id="settings-look">Look</h3>
          {showTheme && (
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
                      onChange={() => void choose("look.theme", t.value)}
                    />
                    {t.label}
                  </label>
                ))}
              </div>
              <p className="settings-help">
                Follow Windows switches with Windows' own dark or light setting.
              </p>
              {saveError?.key === "look.theme" && (
                <p className="settings-error" role="alert">
                  The theme didn't change: {saveError.message}
                </p>
              )}
            </fieldset>
          )}
          {showMaterial && (
            <fieldset className="settings-row">
              <legend>Window material</legend>
              <div className="settings-choices">
                {MATERIALS.map((m) => (
                  <label key={m.value} className="settings-choice">
                    <input
                      type="radio"
                      name="look.material"
                      value={m.value}
                      checked={material === m.value}
                      onChange={() => void choose("look.material", m.value)}
                    />
                    {m.label}
                  </label>
                ))}
              </div>
              <p className="settings-help">
                What shows behind the titlebar and around the panes. Mica takes
                its tint from your wallpaper; None keeps a plain background.
              </p>
              {saveError?.key === "look.material" && (
                <p className="settings-error" role="alert">
                  The material didn't change: {saveError.message}
                </p>
              )}
            </fieldset>
          )}
        </section>
      ) : (
        <p className="settings-empty" role="status">
          No setting matches "{filter.trim()}".
        </p>
      )}
    </dialog>
  );
}
