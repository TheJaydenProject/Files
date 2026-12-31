import type { SettingValue } from "../../../bindings";
import { TERMINAL_SIZE } from "../../terminal/terminal-model";
import {
  ROW_WORDS,
  type SaveError,
  type SectionProps,
  SHELLS,
} from "../settings-catalog";
import { SaveErrorLine } from "./save-error-line";
import { SwitchRow } from "./switch-row";

/** A line of text saved as it is left (Enter or moving on), not at each key. */
export function TextRow(props: {
  settingKey: string;
  label: string;
  help: string;
  value: string;
  placeholder?: string;
  save(key: string, value: SettingValue): void;
  saveError: SaveError | null;
}) {
  const { settingKey, label, help, value, placeholder, save, saveError } =
    props;
  const helpId = `settings-help-${settingKey.replace(".", "-")}`;
  const commit = (text: string) => {
    if (text.trim() !== value) {
      save(settingKey, { kind: "str", value: text.trim() });
    }
  };
  return (
    <div className="settings-row">
      <label className="settings-field">
        <span>{label}</span>
        <input
          // A new value from the file (or a refused one) replaces what was typed.
          key={value}
          type="text"
          className="settings-input"
          defaultValue={value}
          placeholder={placeholder}
          aria-describedby={helpId}
          spellCheck={false}
          autoComplete="off"
          onBlur={(e) => commit(e.currentTarget.value)}
          onKeyDown={(e) => {
            if (e.key === "Enter") commit(e.currentTarget.value);
          }}
        />
      </label>
      <p id={helpId} className="settings-help">
        {help}
      </p>
      <SaveErrorLine error={saveError} settingKey={settingKey} what={label} />
    </div>
  );
}

/** Terminal (Ctrl+J): which shell, its text size, closing, and its history. */
export function TerminalSection({
  config,
  isShown,
  save,
  saveError,
}: SectionProps) {
  const { shell, program, size, close, history, marks } = config.terminal;
  return (
    <section className="settings-section" aria-labelledby="settings-terminal">
      <h3 id="settings-terminal">Terminal</h3>
      {isShown(ROW_WORDS.terminalShell) && (
        <fieldset className="settings-row">
          <legend>Shell</legend>
          <div className="settings-choices">
            {SHELLS.map((s) => (
              <label key={s.value} className="settings-choice">
                <input
                  type="radio"
                  name="terminal.shell"
                  value={s.value}
                  checked={shell === s.value}
                  onChange={() =>
                    save("terminal.shell", { kind: "str", value: s.value })
                  }
                />
                {s.label}
              </label>
            ))}
          </div>
          <p className="settings-help">
            Automatic runs the first found of pwsh (PowerShell 7), powershell
            (Windows PowerShell) and cmd. A new terminal takes the change.
          </p>
          <SaveErrorLine
            error={saveError}
            settingKey="terminal.shell"
            what="The shell"
          />
        </fieldset>
      )}
      {isShown(ROW_WORDS.terminalProgram) && (
        <TextRow
          settingKey="terminal.program"
          label="Shell program"
          help="The shell's full path when it isn't on PATH. Empty takes it from PATH."
          value={program}
          placeholder="From PATH"
          save={save}
          saveError={saveError}
        />
      )}
      {isShown(ROW_WORDS.terminalSize) && (
        <div className="settings-row">
          <label className="settings-field">
            <span>Text size</span>
            <input
              key={size}
              type="number"
              className="settings-input settings-input-number"
              min={TERMINAL_SIZE.min}
              max={TERMINAL_SIZE.max}
              defaultValue={size}
              aria-describedby="settings-help-terminal-size"
              onBlur={(e) => {
                const next = Math.round(Number(e.currentTarget.value));
                if (Number.isFinite(next) && next !== size) {
                  save("terminal.size", {
                    kind: "int",
                    value: Math.min(
                      TERMINAL_SIZE.max,
                      Math.max(TERMINAL_SIZE.min, next),
                    ),
                  });
                }
              }}
            />
          </label>
          <p id="settings-help-terminal-size" className="settings-help">
            In pixels, {TERMINAL_SIZE.min} to {TERMINAL_SIZE.max}. Ctrl+wheel in
            the terminal changes it; Ctrl+0 sets it back to{" "}
            {TERMINAL_SIZE.normal}.
          </p>
          <SaveErrorLine
            error={saveError}
            settingKey="terminal.size"
            what="The text size"
          />
        </div>
      )}
      {isShown(ROW_WORDS.terminalClose) && (
        <SwitchRow
          settingKey="terminal.close"
          label="Close the terminal when the shell exits"
          help="Off, the panel stays with the shell's last words until Ctrl+J hides it."
          isOn={close}
          save={save}
          saveError={saveError}
        />
      )}
      {isShown(ROW_WORDS.terminalMarks) && (
        <SwitchRow
          settingKey="terminal.marks"
          label="Follow other shells' folder marks"
          help="Git Bash, cmd and WSL prompts can print where they are (OSC 7, OSC 9;9). Files only moves the pane by them, never runs anything. Off until you turn it on, since any program's output can print one."
          isOn={marks}
          save={save}
          saveError={saveError}
        />
      )}
      {isShown(ROW_WORDS.terminalHistory) && (
        <TextRow
          settingKey="terminal.history"
          label="Shell history"
          help="person keeps your own PowerShell history, off keeps none, or give a full path to a history file of its own."
          value={history}
          save={save}
          saveError={saveError}
        />
      )}
    </section>
  );
}
