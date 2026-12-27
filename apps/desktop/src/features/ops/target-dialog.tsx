import { type KeyboardEvent, useRef, useState } from "react";
import { useModalDialog } from "../../components/use-modal-dialog";
import { frameControls } from "../frame/active-frame";
import { activePane } from "../panes/active-pane";
import "../palette/palette.css";
import { startJob } from "./jobs";
import { canMakeIn } from "./ops-actions";

interface TargetDialogProps {
  mode: "copy" | "move";
  onClose(): void;
}

/** Where the folder box starts: the other pane's folder, else this pane's. */
function startingFolder(): string {
  const other = frameControls.otherPlace();
  if (other !== null && canMakeIn(other)) return other;
  return activePane()?.address() ?? "";
}

/**
 * Copy to folder… and Move to folder… (DESIGN Part II `ops.target`): asks for the
 * folder, starting from the other pane's, then copies or moves what is selected there.
 * A folder Rust refuses stays in the box, with the reason below it.
 */
export function TargetDialog({ mode, onClose }: TargetDialogProps) {
  const dialogRef = useRef<HTMLDialogElement>(null);
  const inputRef = useRef<HTMLInputElement>(null);
  const [text, setText] = useState(startingFolder);
  const [error, setError] = useState<string | null>(null);

  useModalDialog(dialogRef, inputRef);

  const start = async () => {
    const target = text.trim();
    const pane = activePane();
    if (target === "" || pane === null) return;
    await pane.whenSelected();
    const items = pane.chosenItems();
    if (items === null) return;
    let refusal: string | null = null;
    const job = await startJob(
      { kind: "copy", items, target, mode },
      (message) => {
        refusal = message;
      },
    );
    if (job !== null) onClose();
    else setError(refusal);
  };

  const onKeyDown = (e: KeyboardEvent<HTMLInputElement>) => {
    if (e.key !== "Enter" || e.nativeEvent.isComposing) return;
    e.preventDefault();
    void start();
  };

  const label = mode === "copy" ? "Copy to" : "Move to";
  return (
    // biome-ignore lint/a11y/useKeyWithClickEvents: the click is on the backdrop; keyboard users close with Esc through the dialog's cancel event.
    <dialog
      ref={dialogRef}
      className="palette"
      aria-labelledby="target-label"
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
        aria-labelledby="target-label"
        aria-describedby="target-problem"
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
      <p id="target-problem" className="palette-empty" role="alert">
        {error ?? ""}
      </p>
      <p className="palette-footer">
        <span id="target-label">{label}</span>
        <span>
          {mode === "copy" ? "Enter copies there" : "Enter moves there"}, Esc
          closes
        </span>
      </p>
    </dialog>
  );
}
