import type { SettingValue } from "../../../bindings";
import type { SaveError } from "../settings-catalog";
import { SaveErrorLine } from "./save-error-line";

/** One on/off setting: a labelled check box, what it does, and a failed save. */
export function SwitchRow({
  settingKey,
  label,
  help,
  isOn,
  save,
  saveError,
}: {
  settingKey: string;
  label: string;
  help: string;
  isOn: boolean;
  save(key: string, value: SettingValue): void;
  saveError: SaveError | null;
}) {
  const helpId = `settings-help-${settingKey.replace(".", "-")}`;
  return (
    <div className="settings-row">
      <label className="settings-choice">
        <input
          type="checkbox"
          checked={isOn}
          aria-describedby={helpId}
          onChange={(e) =>
            save(settingKey, { kind: "bool", value: e.target.checked })
          }
        />
        {label}
      </label>
      <p id={helpId} className="settings-help settings-help-tight">
        {help}
      </p>
      <SaveErrorLine
        error={saveError}
        settingKey={settingKey}
        what={`"${label}"`}
      />
    </div>
  );
}
