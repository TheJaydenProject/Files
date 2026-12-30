import { type KeyboardEvent, useEffect, useRef, useState } from "react";
import { commands } from "../../bindings";
import { useModalDialog } from "../../components/use-modal-dialog";
import "../archive/archive.css";
import "../palette/palette.css";
import "./remote.css";
import { notify } from "../notifications/notes";
import { enterSubmits } from "./net-questions";
import {
  disconnectDrive,
  refreshMapped,
  refreshPane,
  type SmbAsk,
} from "./smb-actions";
import { shareLine } from "./smb-model";

interface SmbDialogProps {
  ask: SmbAsk;
  onClose(): void;
}

/** smb.map, smb.signin or smb.ask, as the command asked. */
export function SmbDialog({ ask, onClose }: SmbDialogProps) {
  if (ask.kind === "map")
    return <MapDialog place={ask.place} onClose={onClose} />;
  if (ask.kind === "signIn") {
    return <SignInDialog place={ask.place} onClose={onClose} />;
  }
  return (
    <AskDialog letter={ask.letter} question={ask.question} onClose={onClose} />
  );
}

/**
 * smb.map (Part II): "<share> is on <server>.", a free letter, and a password ("the kept
 * one, if any"); Mapping… while Windows works, and "Every drive letter is in use." when
 * none is free.
 */
function MapDialog({ place, onClose }: { place: string; onClose(): void }) {
  const dialogRef = useRef<HTMLDialogElement>(null);
  const letterRef = useRef<HTMLSelectElement>(null);
  const [letters, setLetters] = useState<string[] | null>(null);
  const [letter, setLetter] = useState("");
  const [user, setUser] = useState("");
  const [password, setPassword] = useState("");
  const [isMapping, setIsMapping] = useState(false);
  const [error, setError] = useState<string | null>(null);
  useModalDialog(dialogRef, letterRef);

  useEffect(() => {
    let isDisposed = false;
    void commands.smbFreeLetters().then((result) => {
      if (isDisposed || result.status !== "ok") return;
      setLetters(result.data);
      setLetter(result.data[0] ?? "");
      if (result.data.length === 0) setError("Every drive letter is in use.");
    });
    return () => {
      isDisposed = true;
    };
  }, []);

  const map = async () => {
    if (isMapping || letter === "") return;
    setIsMapping(true);
    setError(null);
    const result = await commands.smbMap({
      unc: place,
      letter,
      user,
      password,
    });
    setIsMapping(false);
    if (result.status === "error") {
      setError(result.error.message);
      return;
    }
    await refreshMapped();
    notify(`${letter} is ${place}.`);
    onClose();
  };

  const onKeyDown = (e: KeyboardEvent<HTMLDialogElement>) => {
    if (e.key !== "Enter" || e.nativeEvent.isComposing) return;
    // On a button, Enter does what that button says (Cancel cancels).
    const onButton = e.target instanceof HTMLButtonElement;
    if (!enterSubmits({ onButton, asksText: true })) return;
    e.preventDefault();
    void map();
  };

  return (
    <dialog
      ref={dialogRef}
      className="palette connect-dialog"
      aria-labelledby="smb-map-title"
      onKeyDown={onKeyDown}
      onCancel={(e) => {
        e.preventDefault();
        onClose();
      }}
    >
      <p id="smb-map-title" className="question-title">
        {shareLine(place)}
      </p>
      <div className="connect-fields">
        <label className="connect-field connect-field-short">
          <span>Drive letter</span>
          <select
            ref={letterRef}
            className="connect-input"
            value={letter}
            disabled={letters === null || letters.length === 0}
            onChange={(e) => setLetter(e.target.value)}
          >
            {(letters ?? []).map((l) => (
              <option key={l} value={l}>
                {l}
              </option>
            ))}
          </select>
        </label>
        <label className="connect-field">
          <span>User</span>
          <input
            className="connect-input"
            placeholder="Windows' own, if empty"
            value={user}
            onChange={(e) => setUser(e.target.value)}
            spellCheck={false}
            autoComplete="off"
          />
        </label>
        <label className="connect-field">
          <span>Password</span>
          <input
            className="connect-input"
            type="password"
            placeholder="the kept one, if any"
            value={password}
            onChange={(e) => setPassword(e.target.value)}
            autoComplete="off"
          />
        </label>
      </div>
      <p className="palette-empty" role="alert">
        {isMapping ? "Mapping…" : (error ?? "")}
      </p>
      <div className="connect-buttons">
        <button type="button" className="connect-button" onClick={onClose}>
          Cancel
        </button>
        <button
          type="button"
          className="connect-button connect-button-main"
          disabled={isMapping || letter === ""}
          onClick={() => void map()}
        >
          Map
        </button>
      </div>
      <p className="palette-footer">
        <span>Map to a drive letter</span>
        <span>Enter maps, Esc closes</span>
      </p>
    </dialog>
  );
}

/** smb.signin (Part II): "<place> wants a sign-in". */
function SignInDialog({ place, onClose }: { place: string; onClose(): void }) {
  const dialogRef = useRef<HTMLDialogElement>(null);
  const userRef = useRef<HTMLInputElement>(null);
  const [user, setUser] = useState("");
  const [password, setPassword] = useState("");
  const [save, setSave] = useState(false);
  const [isSigningIn, setIsSigningIn] = useState(false);
  const [error, setError] = useState<string | null>(null);
  useModalDialog(dialogRef, userRef);

  const signIn = async () => {
    // One sign-in at a time: a double-click or a held Enter sends it once.
    if (isSigningIn) return;
    setIsSigningIn(true);
    const result = await commands.smbSignIn({ place, user, password, save });
    setIsSigningIn(false);
    if (result.status === "error") {
      setError(result.error.message);
      return;
    }
    onClose();
    refreshPane();
  };

  const onKeyDown = (e: KeyboardEvent<HTMLDialogElement>) => {
    if (e.key !== "Enter" || e.nativeEvent.isComposing) return;
    const onButton = e.target instanceof HTMLButtonElement;
    if (!enterSubmits({ onButton, asksText: true })) return;
    e.preventDefault();
    void signIn();
  };

  return (
    <dialog
      ref={dialogRef}
      className="palette connect-dialog"
      aria-labelledby="smb-signin-title"
      onKeyDown={onKeyDown}
      onCancel={(e) => {
        e.preventDefault();
        onClose();
      }}
    >
      <p id="smb-signin-title" className="question-title">
        {place} wants a sign-in
      </p>
      <div className="connect-fields">
        <label className="connect-field">
          <span>User</span>
          <input
            ref={userRef}
            className="connect-input"
            value={user}
            onChange={(e) => setUser(e.target.value)}
            spellCheck={false}
            autoComplete="off"
          />
        </label>
        <label className="connect-field">
          <span>Password</span>
          <input
            className="connect-input"
            type="password"
            value={password}
            onChange={(e) => setPassword(e.target.value)}
            placeholder="the kept one, if any"
            autoComplete="off"
          />
        </label>
      </div>
      <label className="password-others">
        <input
          type="checkbox"
          checked={save}
          onChange={(e) => setSave(e.target.checked)}
        />
        Save it in Windows Credential Manager
      </label>
      <p className="palette-empty" role="alert">
        {error ?? ""}
      </p>
      <div className="connect-buttons">
        <button type="button" className="connect-button" onClick={onClose}>
          Cancel
        </button>
        <button
          type="button"
          className="connect-button connect-button-main"
          disabled={isSigningIn}
          onClick={() => void signIn()}
        >
          Sign in
        </button>
      </div>
      <p className="palette-footer">
        <span>
          Windows signs in to the share; Files keeps nothing unless you save it
        </span>
        <span>Esc closes</span>
      </p>
    </dialog>
  );
}

/** smb.ask (Part II): "Disconnect M: anyway? Unsaved changes in its open files are lost." */
function AskDialog({
  letter,
  question,
  onClose,
}: {
  letter: string;
  question: string;
  onClose(): void;
}) {
  const dialogRef = useRef<HTMLDialogElement>(null);
  const cancelRef = useRef<HTMLButtonElement>(null);
  useModalDialog(dialogRef, cancelRef);
  return (
    <dialog
      ref={dialogRef}
      className="palette connect-dialog"
      aria-labelledby="smb-ask-title"
      onCancel={(e) => {
        e.preventDefault();
        onClose();
      }}
    >
      <p id="smb-ask-title" className="question-title">
        {question}
      </p>
      <div className="connect-buttons">
        <button
          ref={cancelRef}
          type="button"
          className="connect-button"
          onClick={onClose}
        >
          Cancel
        </button>
        <button
          type="button"
          className="connect-button connect-button-main"
          onClick={() => void disconnectDrive(`${letter}\\`, true)}
        >
          Disconnect anyway
        </button>
      </div>
      <p className="palette-footer">
        <span>{letter} has files open</span>
        <span>Esc keeps it connected</span>
      </p>
    </dialog>
  );
}
