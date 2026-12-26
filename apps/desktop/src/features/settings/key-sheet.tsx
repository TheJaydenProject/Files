import { useRef, useState } from "react";
import { KeysHint } from "../../components/keys-hint";
import { useModalDialog } from "../../components/use-modal-dialog";
import "../palette/palette.css";
import "./key-sheet.css";
import type { KeySheetRow } from "./shortcuts-model";

/**
 * The F1 sheet (DESIGN B-23): every key that works in this window, with a filter. It
 * only shows them; "Change keys" opens the Keyboard shortcuts page.
 */
export function KeySheet({
  rows,
  onChangeKeys,
  onClose,
}: {
  rows: readonly KeySheetRow[];
  onChangeKeys(): void;
  onClose(): void;
}) {
  const dialogRef = useRef<HTMLDialogElement>(null);
  const inputRef = useRef<HTMLInputElement>(null);
  const [query, setQuery] = useState("");
  const q = query.trim().toLowerCase();
  const shown =
    q === ""
      ? rows
      : rows.filter(
          (r) =>
            r.title.toLowerCase().includes(q) ||
            r.keys.some((k) => k.toLowerCase().includes(q)),
        );

  useModalDialog(dialogRef, inputRef);

  return (
    // biome-ignore lint/a11y/useKeyWithClickEvents: the click is on the backdrop; keyboard users close with Esc through the dialog's cancel event.
    <dialog
      ref={dialogRef}
      className="palette key-sheet"
      aria-labelledby="key-sheet-label"
      onCancel={(e) => {
        e.preventDefault();
        onClose();
      }}
      onClick={(e) => {
        if (e.target === dialogRef.current) onClose();
      }}
    >
      <input
        ref={inputRef}
        type="search"
        className="palette-input"
        aria-label="Find a command or a key"
        placeholder="Find a command or a key"
        value={query}
        onChange={(e) => setQuery(e.target.value)}
        spellCheck={false}
        autoComplete="off"
      />
      {/* A list to read, not to pick from, so it scrolls as one Tab stop. */}
      {/* biome-ignore lint/a11y/noNoninteractiveTabindex: keyboard users scroll the sheet from here. */}
      <div className="palette-list key-sheet-list" tabIndex={0}>
        {shown.length > 0 && (
          <table className="key-sheet-table">
            <caption className="key-sheet-caption">
              Commands and their keys
            </caption>
            <tbody>
              {shown.map((r) => (
                <tr key={r.id}>
                  <th scope="row">{r.title}</th>
                  <td>
                    <KeysHint keys={r.keys} />
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        )}
      </div>
      {shown.length === 0 && (
        <p className="palette-empty" role="status">
          No command or key has "{query.trim()}".
        </p>
      )}
      <p className="palette-footer key-sheet-footer">
        <span id="key-sheet-label">Keys in this window</span>
        <button type="button" className="button" onClick={onChangeKeys}>
          Change keys…
        </button>
      </p>
    </dialog>
  );
}
