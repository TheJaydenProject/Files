import { type KeyboardEvent, useRef, useState } from "react";
import { useModalDialog } from "../../components/use-modal-dialog";
import "../palette/palette.css";
import { makeNamedFile } from "./ops-actions";

interface NewFileDialogProps {
  onClose(): void;
}

/**
 * New… (DESIGN Part II: "asks for a name with extension"): makes an empty file with the
 * name typed in the source pane's folder; a refused name stays, with the reason below.
 */
export function NewFileDialog({ onClose }: NewFileDialogProps) {
  const dialogRef = useRef<HTMLDialogElement>(null);
  const inputRef = useRef<HTMLInputElement>(null);
  const [text, setText] = useState("");
  const [error, setError] = useState<string | null>(null);

  useModalDialog(dialogRef, inputRef);

  const make = async () => {
    const name = text.trim();
    if (name === "") return;
    const failure = await makeNamedFile(name);
    if (failure === null) onClose();
    else setError(failure);
  };

  const onKeyDown = (e: KeyboardEvent<HTMLInputElement>) => {
    if (e.key !== "Enter" || e.nativeEvent.isComposing) return;
    e.preventDefault();
    void make();
  };

  return (
    // biome-ignore lint/a11y/useKeyWithClickEvents: the click is on the backdrop; keyboard users close with Esc through the dialog's cancel event.
    <dialog
      ref={dialogRef}
      className="palette"
      aria-labelledby="new-file-label"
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
        aria-labelledby="new-file-label"
        aria-describedby="new-file-problem"
        aria-invalid={error !== null}
        placeholder="Name, with its extension"
        value={text}
        onChange={(e) => {
          setText(e.target.value);
          setError(null);
        }}
        onKeyDown={onKeyDown}
        spellCheck={false}
        autoComplete="off"
      />
      <p id="new-file-problem" className="palette-empty" role="alert">
        {error ?? ""}
      </p>
      <p className="palette-footer">
        <span id="new-file-label">New file</span>
        <span>Enter makes it, Esc closes</span>
      </p>
    </dialog>
  );
}
