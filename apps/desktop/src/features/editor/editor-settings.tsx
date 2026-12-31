import { type ReactNode, useRef, useState } from "react";
import { commands, type EditorConfig_Serialize } from "../../bindings";
import { useModalDialog } from "../../components/use-modal-dialog";
import { yieldVimOverride } from "./editor-actions";
import {
  EDITOR_SETTINGS,
  type EditorSettingRow,
  valueFor,
} from "./editor-settings-catalog";

const GROUPS = ["Indent", "Look", "Keys", "Files", "Bytes"] as const;

/** One setting's control: a check box, a number, a line of text or a list. */
function SettingControl(props: {
  row: EditorSettingRow;
  value: unknown;
  save: (row: EditorSettingRow, text: string) => void;
}) {
  const { row, value, save } = props;
  const id = `editor-setting-${row.key}`;
  if (row.kind === "bool") {
    return (
      <label className="editor-setting editor-setting-check">
        <input
          id={id}
          type="checkbox"
          checked={value === true}
          onChange={(e) => save(row, String(e.target.checked))}
        />
        {row.label}
      </label>
    );
  }
  if (row.kind === "choice") {
    return (
      <label className="editor-setting">
        <span>{row.label}</span>
        <select
          id={id}
          value={String(value)}
          onChange={(e) => save(row, e.target.value)}
        >
          {row.choices.map((c) => (
            <option key={c.value} value={c.value}>
              {c.label}
            </option>
          ))}
        </select>
      </label>
    );
  }
  const shown = String(value ?? "");
  const commit = (text: string) => {
    if (text !== shown) save(row, text);
  };
  return (
    <label className="editor-setting">
      <span>
        {row.label}
        {row.kind === "int" && row.unit !== undefined ? ` (${row.unit})` : ""}
      </span>
      <input
        // A new value from the file (or a clamped one) replaces what was typed.
        key={shown}
        id={id}
        type={row.kind === "int" ? "number" : "text"}
        min={row.kind === "int" ? row.min : undefined}
        max={row.kind === "int" ? row.max : undefined}
        defaultValue={shown}
        spellCheck={false}
        autoComplete="off"
        onBlur={(e) => commit(e.currentTarget.value)}
        onKeyDown={(e) => {
          if (e.key === "Enter") commit(e.currentTarget.value);
        }}
      />
    </label>
  );
}

/**
 * The editor settings (Ctrl+, in the editor; Part II "Editor settings"): every
 * `[editor]` key in five groups, each change written to config.toml at once.
 * `fileActions` are the Indent group's actions on the file shown.
 */
export function EditorSettings(props: {
  config: EditorConfig_Serialize;
  fileActions: ReactNode;
  onClose: () => void;
}) {
  const { config, fileActions, onClose } = props;
  const dialogRef = useRef<HTMLDialogElement>(null);
  const closeRef = useRef<HTMLButtonElement>(null);
  const [problem, setProblem] = useState<string | null>(null);
  useModalDialog(dialogRef, closeRef);

  const save = (row: EditorSettingRow, text: string) => {
    const value = valueFor(row, text);
    if (value === null) {
      setProblem(`“${text}” can't be saved as “${row.label}”.`);
      return;
    }
    // Set here, it takes over from the vimrc's (or :set's) value for the session.
    yieldVimOverride(row.key);
    void commands
      .settingsSet({ key: `editor.${row.key}`, value })
      .then((result) => {
        setProblem(result.status === "error" ? result.error.message : null);
      });
  };
  const values = config as unknown as Readonly<Record<string, unknown>>;
  return (
    <dialog
      ref={dialogRef}
      className="editor-settings"
      aria-labelledby="editor-settings-title"
      // Modal: no chord reaches the text behind it while it's open (dialog-keys).
      data-keeps-keys
      onCancel={(e) => {
        e.preventDefault();
        onClose();
      }}
    >
      <header className="editor-settings-head">
        <h2 id="editor-settings-title">Editor settings</h2>
        <button
          ref={closeRef}
          type="button"
          className="button"
          onClick={onClose}
        >
          Close
        </button>
      </header>
      {problem !== null && (
        <p className="editor-settings-problem" role="alert">
          {problem}
        </p>
      )}
      <div className="editor-settings-groups">
        {GROUPS.map((group) => (
          <section
            key={group}
            className="editor-settings-group"
            aria-labelledby={`editor-settings-${group}`}
          >
            <h3 id={`editor-settings-${group}`}>{group}</h3>
            {EDITOR_SETTINGS.filter((r) => r.group === group).map((row) => (
              <SettingControl
                key={row.key}
                row={row}
                value={values[row.key]}
                save={save}
              />
            ))}
            {group === "Indent" && fileActions}
          </section>
        ))}
      </div>
    </dialog>
  );
}
