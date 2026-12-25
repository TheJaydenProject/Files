import {
  MATERIALS,
  ROW_WORDS,
  SCALES,
  type SectionProps,
  THEMES,
} from "../settings-catalog";
import { SaveErrorLine } from "./save-error-line";

/** Look: theme, the window's material and the interface scale. */
export function LookSection({
  config,
  isShown,
  save,
  saveError,
}: SectionProps) {
  const { theme, material } = config.look;
  const scale = config.look.scale ?? 1;
  // A hand-edited scale between steps still shows as what it is.
  const scales = SCALES.includes(scale)
    ? SCALES
    : [...SCALES, scale].sort((a, b) => a - b);
  return (
    <section className="settings-section" aria-labelledby="settings-look">
      <h3 id="settings-look">Look</h3>
      {isShown(ROW_WORDS.theme) && (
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
                  onChange={() =>
                    save("look.theme", { kind: "str", value: t.value })
                  }
                />
                {t.label}
              </label>
            ))}
          </div>
          <p className="settings-help">
            Follow Windows switches with Windows' own dark or light setting.
          </p>
          <SaveErrorLine
            error={saveError}
            settingKey="look.theme"
            what="The theme"
          />
        </fieldset>
      )}
      {isShown(ROW_WORDS.material) && (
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
                  onChange={() =>
                    save("look.material", { kind: "str", value: m.value })
                  }
                />
                {m.label}
              </label>
            ))}
          </div>
          <p className="settings-help">
            What shows behind the titlebar and around the panes. Mica takes its
            tint from your wallpaper; None keeps a plain background.
          </p>
          <SaveErrorLine
            error={saveError}
            settingKey="look.material"
            what="The material"
          />
        </fieldset>
      )}
      {isShown(ROW_WORDS.scale) && (
        <div className="settings-row">
          <label className="settings-field">
            <span>Interface scale</span>
            <select
              className="settings-select"
              value={String(scale)}
              onChange={(e) =>
                save("look.scale", {
                  kind: "float",
                  value: Number(e.target.value),
                })
              }
            >
              {scales.map((s) => (
                <option key={s} value={String(s)}>
                  {Math.round(s * 100)}%
                </option>
              ))}
            </select>
          </label>
          <p className="settings-help">
            Everything in the window grows or shrinks. Ctrl+Shift+= and
            Ctrl+Shift+- step it, Ctrl+Shift+0 goes back to 100%.
          </p>
          <SaveErrorLine
            error={saveError}
            settingKey="look.scale"
            what="The scale"
          />
        </div>
      )}
    </section>
  );
}
