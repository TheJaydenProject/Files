import { type KeyboardEvent, useEffect, useRef, useState } from "react";
import { commands, type RecentFolderDto } from "../../bindings";
import { useModalDialog } from "../../components/use-modal-dialog";
import "../palette/palette.css";
import { filterRecents, rankRecents } from "./places-model";

const optionId = (index: number) => `recent-option-${index}`;

/**
 * Recent folders (DESIGN `tree.recent`): the folders visited, best first by visits that
 * fade with time; typing filters them, Enter opens one in the source pane.
 */
export function RecentDialog({
  onGo,
  onClose,
}: {
  onGo(place: string): void;
  onClose(): void;
}) {
  const dialogRef = useRef<HTMLDialogElement>(null);
  const inputRef = useRef<HTMLInputElement>(null);
  const [recents, setRecents] = useState<readonly RecentFolderDto[]>([]);
  const [query, setQuery] = useState("");
  const [cursor, setCursor] = useState(0);
  const shown = filterRecents(recents, query.trim());
  const active = Math.min(cursor, shown.length - 1);

  useModalDialog(dialogRef, inputRef);

  useEffect(() => {
    void commands.recentsList().then((result) => {
      if (result.status === "ok")
        setRecents(rankRecents(result.data, Date.now()));
    });
  }, []);

  useEffect(() => {
    if (active >= 0) {
      document
        .getElementById(optionId(active))
        ?.scrollIntoView({ block: "nearest" });
    }
  }, [active]);

  const onKeyDown = (e: KeyboardEvent<HTMLInputElement>) => {
    if (e.nativeEvent.isComposing) return;
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      if (shown.length === 0) return;
      const step = e.key === "ArrowDown" ? 1 : -1;
      setCursor((active + step + shown.length) % shown.length);
    } else if (e.key === "Enter") {
      e.preventDefault();
      const chosen = shown[active];
      if (chosen !== undefined) onGo(chosen.folder);
    }
  };

  return (
    // biome-ignore lint/a11y/useKeyWithClickEvents: the click is on the backdrop; keyboard users close with Esc through the dialog's cancel event.
    <dialog
      ref={dialogRef}
      className="palette"
      aria-labelledby="recent-label"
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
        className="palette-input"
        role="combobox"
        aria-expanded="true"
        aria-controls="recent-list"
        aria-autocomplete="list"
        aria-activedescendant={active >= 0 ? optionId(active) : undefined}
        aria-labelledby="recent-label"
        placeholder="Folder"
        value={query}
        onChange={(e) => {
          setQuery(e.target.value);
          setCursor(0);
        }}
        onKeyDown={onKeyDown}
        spellCheck={false}
        autoComplete="off"
      />
      <div
        id="recent-list"
        role="listbox"
        aria-label="Recent folders"
        className="palette-list"
      >
        {shown.map((r, index) => (
          // Combobox pattern, as in the palette: the text box keeps the focus.
          // biome-ignore lint/a11y/useKeyWithClickEvents: keyboard selection happens in the text box.
          // biome-ignore lint/a11y/useFocusableInteractive: options are reached through aria-activedescendant.
          <div
            key={r.folder}
            id={optionId(index)}
            role="option"
            aria-selected={index === active}
            className="palette-row"
            onMouseMove={() => setCursor(index)}
            onClick={() => onGo(r.folder)}
          >
            <span className="palette-title">{r.folder}</span>
          </div>
        ))}
      </div>
      {shown.length === 0 && (
        <p className="palette-empty" role="status">
          {query.trim() === ""
            ? "No recent folders yet."
            : `No recent folder has '${query.trim()}'`}
        </p>
      )}
      <p className="palette-footer">
        <span id="recent-label">Recent folders</span>
        <span>Up and Down move, Enter opens, Esc closes</span>
      </p>
    </dialog>
  );
}
