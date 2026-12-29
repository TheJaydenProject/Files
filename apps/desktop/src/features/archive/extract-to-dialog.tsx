import { type KeyboardEvent, useRef, useState } from "react";
import { useModalDialog } from "../../components/use-modal-dialog";
import "../palette/palette.css";
import { type ExtractToAsk, runExtract } from "./archive-actions";
import { extractToLabel } from "./archive-model";

interface ExtractToDialogProps {
  ask: ExtractToAsk;
  onClose(): void;
}

/**
 * Extract to… (DESIGN Part II `archive.extractTo`): "Extract N items to" and the folder,
 * starting from the other pane's; a folder that isn't there yet is made. A refusal stays
 * in the box, with the reason below it.
 */
export function ExtractToDialog({ ask, onClose }: ExtractToDialogProps) {
  const dialogRef = useRef<HTMLDialogElement>(null);
  const inputRef = useRef<HTMLInputElement>(null);
  const [text, setText] = useState(ask.folder);
  const [error, setError] = useState<string | null>(null);

  useModalDialog(dialogRef, inputRef);

  const start = async () => {
    const path = text.trim();
    if (path === "") return;
    let refusal: string | null = null;
    const isRunning = await runExtract(
      ask.items,
      { kind: "folder", path },
      (message) => {
        refusal = message;
      },
    );
    if (isRunning) onClose();
    else setError(refusal);
  };

  const onKeyDown = (e: KeyboardEvent<HTMLInputElement>) => {
    if (e.key !== "Enter" || e.nativeEvent.isComposing) return;
    e.preventDefault();
    void start();
  };

  return (
    // biome-ignore lint/a11y/useKeyWithClickEvents: the click is on the backdrop; keyboard users close with Esc through the dialog's cancel event.
    <dialog
      ref={dialogRef}
      className="palette"
      aria-labelledby="extract-to-label"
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
        aria-labelledby="extract-to-label"
        aria-describedby="extract-to-problem"
        aria-invalid={error !== null}
        placeholder="Folder path"
        value={text}
        onChange={(e) => {
          setText(e.target.value);
          setError(null);
        }}
        onKeyDown={onKeyDown}
        spellCheck={false}
        autoComplete="off"
      />
      <p id="extract-to-problem" className="palette-empty" role="alert">
        {error ?? ""}
      </p>
      <p className="palette-footer">
        <span id="extract-to-label">{extractToLabel(ask.count)}</span>
        <span>Enter extracts there, Esc closes</span>
      </p>
    </dialog>
  );
}
