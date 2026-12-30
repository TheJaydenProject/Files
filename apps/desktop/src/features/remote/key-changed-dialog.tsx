import { useEffect, useRef, useState } from "react";
import { commands } from "../../bindings";
import { useModalDialog } from "../../components/use-modal-dialog";
import { setOverlay } from "../../overlay";
import "../palette/palette.css";
import "./remote.css";
import { notify } from "../notifications/notes";
import { mayAnswer } from "../ops/ops-model";
import { sshHostPort } from "./net-model";

/** A changed host key Files blocked: what the window shows until it is dealt with. */
export interface KeyChange {
  address: string;
  message: string;
  oldKey: string;
  newKey: string;
}

let shown: KeyChange | null = null;
/** Connects again after the old key is forgotten (set by net-actions, which connects). */
let reconnect: (address: string) => Promise<void> = async () => {};

export function showKeyChange(
  change: KeyChange,
  connectAgain: (address: string) => Promise<void>,
): void {
  shown = change;
  reconnect = connectAgain;
  setOverlay("keyChanged");
}

export function keyChangeNow(): KeyChange | null {
  return shown;
}

/** The monotonic clock, read in effects and handlers only, never while rendering. */
function clockMs(): number {
  return performance.now();
}

/**
 * A changed host key (DESIGN 10, 11: blocked, never accepted on its own): both keys, and a
 * deliberate Forget the old key, after which connecting again asks about the new key as
 * for a server Files hasn't met. Focus starts on Don't connect.
 */
export function KeyChangedDialog({
  change,
  onClose,
}: {
  change: KeyChange;
  onClose(): void;
}) {
  const dialogRef = useRef<HTMLDialogElement>(null);
  const safeRef = useRef<HTMLButtonElement>(null);
  const [isBusy, setIsBusy] = useState(false);
  useModalDialog(dialogRef, safeRef);
  const shownAt = useRef(Number.POSITIVE_INFINITY);
  useEffect(() => {
    shownAt.current = clockMs();
  }, []);

  const forget = async () => {
    const press = {
      isRepeat: false,
      shownMs: clockMs() - shownAt.current,
      isAnswered: isBusy,
    };
    const server = sshHostPort(change.address);
    if (!mayAnswer(press) || server === null) return;
    setIsBusy(true);
    const result = await commands.netForgetKey(server);
    if (result.status === "error") {
      setIsBusy(false);
      notify(result.error.message);
      return;
    }
    onClose();
    await reconnect(change.address);
  };

  return (
    <dialog
      ref={dialogRef}
      className="palette connect-dialog"
      aria-labelledby="key-changed-title"
      onKeyDown={(e) => e.stopPropagation()}
      onCancel={(e) => {
        e.preventDefault();
        onClose();
      }}
    >
      <p id="key-changed-title" className="question-title">
        {change.message}
      </p>
      <p className="palette-empty">Old key</p>
      <p className="question-print">{change.oldKey}</p>
      <p className="palette-empty">New key</p>
      <p className="question-print">{change.newKey}</p>
      <p className="palette-empty">
        Forget the old key only if you know the server was rebuilt or its key
        was replaced; then Files asks about the new key before it connects.
      </p>
      <div className="connect-buttons">
        <button
          ref={safeRef}
          type="button"
          className="connect-button"
          onClick={onClose}
        >
          Don't connect
        </button>
        <button
          type="button"
          className="connect-button"
          disabled={isBusy}
          onClick={() => void forget()}
        >
          Forget the old key
        </button>
      </div>
    </dialog>
  );
}
