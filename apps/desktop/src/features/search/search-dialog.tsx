import { type KeyboardEvent, useRef, useState } from "react";
import { useModalDialog } from "../../components/use-modal-dialog";
import { tabTitle } from "../frame/tabs-model";
import "../palette/palette.css";
import "./search-dialog.css";
import type { SearchAsk } from "./search-actions";

type Option = "matchCase" | "regex" | "everywhere";

const OPTIONS: readonly { option: Option; label: string }[] = [
  { option: "matchCase", label: "Match case" },
  { option: "regex", label: "Regular expression" },
  { option: "everywhere", label: "Search everywhere" },
];

interface SearchDialogProps {
  /** Where it starts: the pane's folder, or the results' own search to change. */
  start: SearchAsk;
  /** Runs the search; resolves with why it was refused, or null once it runs. */
  onSearch(ask: SearchAsk): Promise<string | null>;
  onClose(): void;
}

/**
 * Search names (Ctrl+F, DESIGN Part II "Search"): the words to look for, every one in a
 * name, in the pane's folder and under it or on the whole PC. Search contents (Ctrl+E):
 * the text to find inside the files under the folder, as typed unless Regular expression
 * is on. Match case and Regular expression are buttons with no keys; Enter searches and
 * a refusal stays, with why.
 */
export function SearchDialog({ start, onSearch, onClose }: SearchDialogProps) {
  const dialogRef = useRef<HTMLDialogElement>(null);
  const inputRef = useRef<HTMLInputElement>(null);
  const [ask, setAsk] = useState(start);
  const [error, setError] = useState<string | null>(null);

  useModalDialog(dialogRef, inputRef);

  const search = async () => {
    if (ask.text.trim() === "") return;
    const refusal = await onSearch(ask);
    if (refusal === null) onClose();
    else setError(refusal);
  };

  const onKeyDown = (e: KeyboardEvent<HTMLInputElement>) => {
    if (e.key !== "Enter" || e.nativeEvent.isComposing) return;
    e.preventDefault();
    void search();
  };

  const flip = (option: Option) => {
    setAsk((a) => ({ ...a, [option]: !a[option] }));
    setError(null);
  };

  const where = ask.everywhere ? "this PC" : tabTitle(ask.folder);
  // A contents search stays in its folder: reading every file on the PC takes hours.
  const options = ask.contents
    ? OPTIONS.filter((o) => o.option !== "everywhere")
    : OPTIONS;

  return (
    // biome-ignore lint/a11y/useKeyWithClickEvents: the click is on the backdrop; keyboard users close with Esc through the dialog's cancel event.
    <dialog
      ref={dialogRef}
      className="palette"
      aria-labelledby="search-label"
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
        aria-labelledby="search-label"
        aria-describedby="search-problem"
        aria-invalid={error !== null}
        placeholder={
          ask.contents
            ? `Text to look for in the files in ${where}`
            : `Names to look for in ${where}`
        }
        value={ask.text}
        onChange={(e) => {
          setAsk({ ...ask, text: e.target.value });
          setError(null);
        }}
        onKeyDown={onKeyDown}
        spellCheck={false}
        autoComplete="off"
      />
      <div className="search-options">
        {options.map(({ option, label }) => (
          <button
            key={option}
            type="button"
            className="search-option"
            aria-pressed={ask[option]}
            onClick={() => flip(option)}
          >
            {label}
          </button>
        ))}
      </div>
      <p id="search-problem" className="palette-empty" role="alert">
        {error ?? ""}
      </p>
      <p className="palette-footer">
        <span id="search-label">
          {ask.contents ? "Search contents" : "Search names"}
        </span>
        <span>Enter searches, Esc closes</span>
      </p>
    </dialog>
  );
}
