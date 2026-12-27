import { useEffect, useRef, useState } from "react";
import { commands, type Held } from "../../bindings";
import { useModalDialog } from "../../components/use-modal-dialog";
import { heldItemsNow } from "./ops-actions";
import { heldAnswer, heldTitle } from "./ops-model";
import "./ops.css";

type Shown =
  | { kind: "checking" }
  | { kind: "checked"; held: Held }
  | { kind: "failed"; message: string };

/**
 * What is holding this? (DESIGN Part II `held.what`): the programs holding what was
 * chosen, by name and PID, or how far the check could go. "Checking…" until Rust has
 * asked Restart Manager, or scanned the handles for a folder.
 */
export function HeldDialog({ onClose }: { onClose(): void }) {
  const dialogRef = useRef<HTMLDialogElement>(null);
  const closeRef = useRef<HTMLButtonElement>(null);
  const [about, setAbout] = useState<{ count: number; name: string | null }>({
    count: 1,
    name: null,
  });
  const [shown, setShown] = useState<Shown>({ kind: "checking" });
  useModalDialog(dialogRef, closeRef);

  useEffect(() => {
    const items = heldItemsNow();
    if (items === null) return;
    let isCurrent = true;
    void (async () => {
      const described = await commands.opsDescribe({ items });
      if (!isCurrent) return;
      if (described.status === "ok") setAbout(described.data);
      const result = await commands.heldWhat({ items });
      if (!isCurrent) return;
      setShown(
        result.status === "ok"
          ? { kind: "checked", held: result.data }
          : { kind: "failed", message: result.error.message },
      );
    })();
    return () => {
      isCurrent = false;
    };
  }, []);

  const answer =
    shown.kind === "checked"
      ? heldAnswer(shown.held, about.count, about.name)
      : null;
  return (
    <dialog
      ref={dialogRef}
      className="job-question"
      aria-labelledby="held-title"
      // The dialog is modal: the window's own keys wait for it.
      onKeyDown={(e) => e.stopPropagation()}
      onCancel={(e) => {
        e.preventDefault();
        onClose();
      }}
    >
      <h2 id="held-title" className="job-question-title">
        {heldTitle(about.count, about.name)}
      </h2>
      <div role="status">
        {shown.kind === "checking" && (
          <p className="job-question-message">Checking…</p>
        )}
        {shown.kind === "failed" && (
          <p className="job-question-message">{shown.message}</p>
        )}
        {answer?.message != null && (
          <p className="job-question-message">{answer.message}</p>
        )}
        {answer !== null && answer.holders.length > 0 && (
          <ul className="held-list">
            {answer.holders.map((holder) => (
              <li key={holder}>{holder}</li>
            ))}
          </ul>
        )}
      </div>
      <div className="job-question-buttons">
        <button
          ref={closeRef}
          type="button"
          className="button"
          data-default
          aria-keyshortcuts="Escape"
          onClick={onClose}
        >
          Close
        </button>
      </div>
    </dialog>
  );
}
