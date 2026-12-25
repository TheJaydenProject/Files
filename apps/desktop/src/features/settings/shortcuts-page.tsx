import { type RefObject, useEffect, useState } from "react";
import { commands, type SettingsDto_Serialize } from "../../bindings";
import { chordFromEvent, formatSequence } from "../../commands/keys";
import { KeysHint } from "../../components/keys-hint";
import {
  bindingFor,
  filterShortcutRows,
  type ShortcutChange,
  type ShortcutRow,
} from "./shortcuts-model";

/** A row waiting for the key its Change or Add button asked for. */
interface Waiting {
  row: ShortcutRow;
  kind: "change" | "add";
}

interface KeyFailure {
  id: string;
  message: string;
}

/** Writes the line a button asks for; nothing when nothing would change. */
async function writeKey(
  row: ShortcutRow,
  change: ShortcutChange,
  onSaved: (next: SettingsDto_Serialize) => void,
  onFailed: (failure: KeyFailure | null) => void,
): Promise<void> {
  const binding = bindingFor(row, change);
  if (binding === null) return;
  onFailed(null);
  const result = await commands.settingsSetKey({ commandId: row.id, binding });
  if (result.status === "ok") onSaved(result.data);
  else onFailed({ id: row.id, message: result.error.message });
}

/**
 * The Keyboard shortcuts page (DESIGN Part II, "Keys: where to see and change them";
 * B-7): every command with its keys, a filter, and per row Change, Add, No key and
 * Reset. Each button writes the command's `[keys]` line, which works at once.
 */
export function ShortcutsPage({
  rows,
  findRef,
  onSaved,
}: {
  /** Already narrowed by the window's "Find a setting" box. */
  rows: readonly ShortcutRow[];
  findRef: RefObject<HTMLInputElement | null>;
  onSaved(next: SettingsDto_Serialize): void;
}) {
  const [query, setQuery] = useState("");
  const [waiting, setWaiting] = useState<Waiting | null>(null);
  const [failed, setFailed] = useState<KeyFailure | null>(null);
  const shown = filterShortcutRows(rows, query);
  const write = (row: ShortcutRow, change: ShortcutChange) =>
    void writeKey(row, change, onSaved, setFailed);

  // While a row waits, the next key press is its new key, before any command or the
  // dialog sees it; Esc or a click anywhere gives up.
  useEffect(() => {
    if (waiting === null) return;
    const onKeyDown = (e: KeyboardEvent) => {
      e.preventDefault();
      e.stopImmediatePropagation();
      const chord = chordFromEvent(e);
      // A modifier on its own, or IME input: keep waiting for the key.
      if (chord === null) return;
      setWaiting(null);
      const keys = formatSequence([chord]);
      if (keys === "Esc") return;
      void writeKey(
        waiting.row,
        { kind: waiting.kind, keys },
        onSaved,
        setFailed,
      );
    };
    const giveUp = () => setWaiting(null);
    window.addEventListener("keydown", onKeyDown, true);
    window.addEventListener("pointerdown", giveUp, true);
    return () => {
      window.removeEventListener("keydown", onKeyDown, true);
      window.removeEventListener("pointerdown", giveUp, true);
    };
  }, [waiting, onSaved]);

  return (
    <section className="settings-section" aria-labelledby="settings-keys">
      <h3 id="settings-keys">Keyboard shortcuts</h3>
      <p className="settings-text">
        Change gives a command just the key you press; Add puts it beside the
        keys it has. A key you set beats a built-in one. When two keys of yours
        clash, the first in config.toml wins and the other shows "not used". A
        sequence such as Ctrl+K V can be written in config.toml.
      </p>
      <label className="settings-find shortcuts-find">
        <span>Find a command or a key</span>
        <input
          ref={findRef}
          type="search"
          value={query}
          onChange={(e) => setQuery(e.target.value)}
          spellCheck={false}
          autoComplete="off"
        />
      </label>
      {shown.length === 0 ? (
        <p className="settings-empty" role="status">
          No command or key has "{query.trim()}".
        </p>
      ) : (
        <ul className="shortcuts" aria-label="Commands and their keys">
          {shown.map((row) => (
            <li key={row.id} className="shortcut">
              <div className="shortcut-what">
                <span className="shortcut-title">{row.title}</span>
                <span className="shortcut-id">{row.id}</span>
              </div>
              <div className="shortcut-keys">
                {waiting?.row.id === row.id ? (
                  <span className="shortcut-waiting" role="status">
                    Press a key (Escape cancels)
                  </span>
                ) : row.keys.length === 0 ? (
                  <span className="shortcut-none">No key</span>
                ) : (
                  row.keys.map((k) => (
                    <span
                      key={k.keys}
                      className="shortcut-key"
                      data-unused={k.isUsed ? undefined : ""}
                    >
                      <KeysHint keys={[k.keys]} />
                      {k.isYours && (
                        <span className="shortcut-yours">your key</span>
                      )}
                    </span>
                  ))
                )}
              </div>
              <div className="shortcut-buttons">
                <button
                  type="button"
                  className="shortcut-button"
                  aria-label={`Change the key of ${row.title}`}
                  onClick={() => setWaiting({ row, kind: "change" })}
                >
                  Change
                </button>
                <button
                  type="button"
                  className="shortcut-button"
                  aria-label={`Add a key to ${row.title}`}
                  onClick={() => setWaiting({ row, kind: "add" })}
                >
                  Add
                </button>
                {row.keys.length > 0 && (
                  <button
                    type="button"
                    className="shortcut-button"
                    aria-label={`No key for ${row.title}`}
                    onClick={() => write(row, { kind: "clear" })}
                  >
                    No key
                  </button>
                )}
                {row.userKeys !== null && (
                  <button
                    type="button"
                    className="shortcut-button"
                    aria-label={`Reset ${row.title} to its own keys`}
                    onClick={() => write(row, { kind: "reset" })}
                  >
                    Reset
                  </button>
                )}
              </div>
              {row.note !== undefined && (
                <p className="shortcut-note">{row.note}</p>
              )}
              {failed?.id === row.id && (
                <p className="settings-error" role="alert">
                  The key didn't change: {failed.message}
                </p>
              )}
            </li>
          ))}
        </ul>
      )}
    </section>
  );
}
