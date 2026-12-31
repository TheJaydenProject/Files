import { type KeyboardEvent, useEffect, useRef, useState } from "react";
import { KeysHint } from "../../components/keys-hint";
import { useModalDialog } from "../../components/use-modal-dialog";
import { fuzzyMatch } from "../../lib/fuzzy";
import { paletteMode } from "../places/places-model";
import { type PaletteItem, rankCommands } from "./palette-model";
import "./palette.css";

interface PaletteProps {
  items: readonly PaletteItem[];
  recent: readonly string[];
  onRun(id: string): void;
  /** A path typed into the box, or a search that matched no command: go there. */
  onGo(place: string): void;
  onClose(): void;
}

const optionId = (index: number) => `palette-option-${index}`;

/**
 * The command palette (DESIGN Part II, "Command palette"): commands, or a path when the
 * text looks like one; a search that matches nothing goes to the text as typed.
 */
export function Palette({ items, recent, onRun, onGo, onClose }: PaletteProps) {
  const dialogRef = useRef<HTMLDialogElement>(null);
  const inputRef = useRef<HTMLInputElement>(null);
  const [query, setQuery] = useState("");
  const [cursor, setCursor] = useState(0);
  const typed = query.trim();
  const isPath = paletteMode(typed) === "path";
  const ranked = isPath ? [] : rankCommands(query, items, recent);
  const active = isPath ? 0 : Math.min(cursor, ranked.length - 1);

  useModalDialog(dialogRef, inputRef);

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
      if (ranked.length === 0) return;
      const step = e.key === "ArrowDown" ? 1 : -1;
      setCursor((active + step + ranked.length) % ranked.length);
    } else if (e.key === "Enter") {
      e.preventDefault();
      const item = ranked[active];
      // A greyed command stays where it is: its reason is on its row.
      if (item !== undefined) {
        if (item.isEnabled !== false) onRun(item.id);
      } else if (typed !== "") onGo(typed);
    }
  };

  return (
    // biome-ignore lint/a11y/useKeyWithClickEvents: the click is on the backdrop; keyboard users close with Esc through the dialog's cancel event.
    <dialog
      ref={dialogRef}
      className="palette"
      aria-labelledby="palette-label"
      // Modal: every key is the palette's, in the editor's window too (dialog-keys).
      data-keeps-keys
      onCancel={(e) => {
        e.preventDefault();
        onClose();
      }}
      onClick={(e) => {
        // A click on the dimmed backdrop lands on the dialog element itself.
        if (e.target === dialogRef.current) onClose();
      }}
    >
      <input
        ref={inputRef}
        className="palette-input"
        role="combobox"
        aria-expanded="true"
        aria-controls="palette-list"
        aria-autocomplete="list"
        aria-activedescendant={active >= 0 ? optionId(active) : undefined}
        aria-labelledby="palette-label"
        aria-describedby="palette-help"
        placeholder="Command, path, favourite or connection"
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
        id="palette-list"
        role="listbox"
        aria-label="Commands"
        className="palette-list"
      >
        {isPath && (
          // biome-ignore lint/a11y/useKeyWithClickEvents: keyboard selection happens in the text box.
          // biome-ignore lint/a11y/useFocusableInteractive: options are reached through aria-activedescendant.
          <div
            id={optionId(0)}
            role="option"
            aria-selected="true"
            className="palette-row"
            onClick={() => onGo(typed)}
          >
            <span className="palette-title">Go to {typed}</span>
          </div>
        )}
        {ranked.map((item, index) => (
          // Combobox pattern (WAI-ARIA APG): focus stays in the text box, which moves
          // through the options with aria-activedescendant, so options take no focus or keys.
          // biome-ignore lint/a11y/useKeyWithClickEvents: keyboard selection happens in the text box.
          // biome-ignore lint/a11y/useFocusableInteractive: options are reached through aria-activedescendant.
          <div
            key={item.id}
            id={optionId(index)}
            role="option"
            aria-selected={index === active}
            aria-disabled={item.isEnabled === false ? true : undefined}
            className="palette-row"
            onMouseMove={() => setCursor(index)}
            onClick={() => {
              if (item.isEnabled !== false) onRun(item.id);
            }}
          >
            <span className="palette-title">
              <MatchedText text={item.title} query={query} />
            </span>
            {item.why != null && (
              <span className="palette-why">{item.why}</span>
            )}
            {item.lit !== undefined && item.lit !== false && (
              <span className="palette-lit">
                {item.lit === true ? "On" : item.lit}
              </span>
            )}
            {item.keys.length > 0 && <KeysHint keys={item.keys.split(", ")} />}
          </div>
        ))}
      </div>
      {!isPath && ranked.length === 0 && (
        <p className="palette-empty" role="status">
          {typed === "" ? "No match." : "No match. Enter goes there as typed."}
        </p>
      )}
      <p className="palette-footer">
        <span id="palette-label">Command palette</span>
        <span id="palette-help">Up and Down move, Enter runs, Esc closes</span>
      </p>
    </dialog>
  );
}

/** The title with the characters the query matched in bold. */
function MatchedText({ text, query }: { text: string; query: string }) {
  const match = query.trim() === "" ? null : fuzzyMatch(query.trim(), text);
  if (match === null) return text;
  const hit = new Set(match.indices);
  const runs: { start: number; text: string; isHit: boolean }[] = [];
  for (let i = 0; i < text.length; i++) {
    const isHit = hit.has(i);
    const last = runs.at(-1);
    if (last !== undefined && last.isHit === isHit) last.text += text.charAt(i);
    else runs.push({ start: i, text: text.charAt(i), isHit });
  }
  return runs.map((run) =>
    run.isHit ? (
      <mark key={run.start} className="palette-hit">
        {run.text}
      </mark>
    ) : (
      <span key={run.start}>{run.text}</span>
    ),
  );
}
