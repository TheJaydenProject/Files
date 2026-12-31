import { useState } from "react";
import type { SettingValue } from "../../../bindings";
import {
  NUMBER_RANGES,
  rangeWords,
  readTyped,
  type SaveError,
} from "../settings-catalog";
import { SaveErrorLine } from "./save-error-line";

/** One whole-number setting: a labelled box with its unit, what it does and its range,
 * and a failed save. The typed number is kept inside its range and saved when the box is
 * left or Enter is pressed; an empty box, or one that isn't a number, is refused with a
 * message and goes back to the value kept (13A fix X27). */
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
  const [refused, setRefused] = useState<string | null>(null);
  const range = NUMBER_RANGES[settingKey];
  const id = `settings-${settingKey.replace(".", "-")}`;
  const commit = () => {
    const read = readTyped(settingKey, typed);
    if (read.kind === "refused") {
      setRefused(read.message);
      setTyped(String(value));
      return;
    }
    setRefused(null);
    setTyped(String(read.value));
    if (read.value !== value)
      save(settingKey, { kind: "int", value: read.value });
  };
  const ranged = rangeWords(settingKey);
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
        {ranged === "" ? help : `${help} ${ranged}`}
      </p>
      {refused !== null && (
        <p className="settings-help settings-help-tight" role="alert">
          {refused}
        </p>
      )}
      <SaveErrorLine
        error={saveError}
        settingKey={settingKey}
        what={`"${label}"`}
      />
    </div>
  );
}
