import { useState } from "react";
import type { SettingValue } from "../../../bindings";
import {
  clampNumber,
  NUMBER_RANGES,
  type SaveError,
} from "../settings-catalog";
import { SaveErrorLine } from "./save-error-line";

/** One whole-number setting: a labelled box with its unit, what it does, and a failed
 * save. The typed number is kept inside its range and saved when the box is left or
 * Enter is pressed. */
export function NumberRow({
  settingKey,
  label,
  unit,
  help,
  value,
  save,
  saveError,
}: {
  settingKey: string;
  label: string;
  unit: string;
  help: string;
  value: number;
  save(key: string, value: SettingValue): void;
  saveError: SaveError | null;
}) {
  const [typed, setTyped] = useState(String(value));
  const range = NUMBER_RANGES[settingKey];
  const id = `settings-${settingKey.replace(".", "-")}`;
  const commit = () => {
    const kept = clampNumber(settingKey, Number(typed));
    setTyped(String(kept));
    if (kept !== value) save(settingKey, { kind: "int", value: kept });
  };
  return (
    <div className="settings-row">
      <label className="settings-choice" htmlFor={id}>
        {label}
      </label>
      <span className="settings-choices">
        <input
          id={id}
          type="number"
          inputMode="numeric"
          min={range?.min}
          max={range?.max}
          value={typed}
          aria-describedby={`${id}-help`}
          onChange={(e) => setTyped(e.target.value)}
          onBlur={commit}
          onKeyDown={(e) => {
            if (e.key === "Enter") commit();
          }}
        />{" "}
        {unit}
      </span>
      <p id={`${id}-help`} className="settings-help settings-help-tight">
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
