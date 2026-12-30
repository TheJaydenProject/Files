import { type KeyboardEvent, useRef, useState } from "react";
import { useModalDialog } from "../../components/use-modal-dialog";
import "../archive/archive.css";
import "../palette/palette.css";
import "./remote.css";
import {
  answerQuestion,
  type NetAsk,
  questionWords,
  useCurrentQuestion,
} from "./net-questions";

/**
 * The Connect dialog's question queue (DESIGN Part II net.dialog): a new host key, a
 * password or passphrase, a server's prompts or an upload clash, one at a time. It opens
 * when a remote place asks and closes after the last answer; Esc answers Cancel.
 */
export function QuestionDialog() {
  const ask = useCurrentQuestion();
  if (ask === null) return null;
  // Each question starts with empty fields.
  return <QuestionAsk key={ask.id} ask={ask} />;
}

function QuestionAsk({ ask }: { ask: NetAsk }) {
  const dialogRef = useRef<HTMLDialogElement>(null);
  const firstRef = useRef<HTMLInputElement & HTMLButtonElement>(null);
  const { question } = ask;
  const words = questionWords(question);
  const prompts =
    question.kind === "prompts"
      ? question.prompts
      : question.kind === "password" || question.kind === "passphrase"
        ? [
            {
              text: question.kind === "password" ? "Password" : "Passphrase",
              echo: false,
            },
          ]
        : [];
  const [texts, setTexts] = useState<string[]>(() => prompts.map(() => ""));
  // A server may ask the same words twice: each field gets a key of its own.
  const [keys] = useState<string[]>(() =>
    prompts.map(() => crypto.randomUUID()),
  );
  const [save, setSave] = useState(false);
  useModalDialog(dialogRef, firstRef);

  const cancel = () => answerQuestion(ask.id, { kind: "cancel" });

  const submit = () => {
    if (question.kind === "prompts") {
      answerQuestion(ask.id, { kind: "texts", texts });
    } else if (words.asksText) {
      answerQuestion(ask.id, { kind: "text", text: texts[0] ?? "", save });
    }
  };

  const onKeyDown = (e: KeyboardEvent<HTMLDialogElement>) => {
    if (e.key !== "Enter" || e.nativeEvent.isComposing || !words.asksText)
      return;
    e.preventDefault();
    submit();
  };

  return (
    <dialog
      ref={dialogRef}
      className="palette connect-dialog"
      aria-labelledby="question-title"
      aria-describedby="question-detail"
      onKeyDown={onKeyDown}
      onCancel={(e) => {
        e.preventDefault();
        cancel();
      }}
    >
      <p id="question-title" className="question-title">
        {words.title}
      </p>
      <p id="question-detail" className="palette-empty" role="alert">
        {words.detail}
      </p>
      {question.kind === "hostKey" && (
        <p className="question-print">{question.fingerprint}</p>
      )}
      {prompts.length > 0 && (
        <div className="connect-fields">
          {prompts.map((p, i) => (
            <label key={keys[i]} className="connect-field">
              <span>{p.text}</span>
              <input
                ref={i === 0 ? firstRef : undefined}
                className="connect-input"
                type={p.echo ? "text" : "password"}
                value={texts[i] ?? ""}
                onChange={(e) =>
                  setTexts((all) =>
                    all.map((t, j) => (j === i ? e.target.value : t)),
                  )
                }
                spellCheck={false}
                autoComplete="off"
              />
            </label>
          ))}
        </div>
      )}
      {question.kind === "password" && (
        <label className="password-others">
          <input
            type="checkbox"
            checked={save}
            onChange={(e) => setSave(e.target.checked)}
          />
          Save it in Windows Credential Manager
        </label>
      )}
      <div className="connect-buttons">
        <button type="button" className="connect-button" onClick={cancel}>
          Cancel
        </button>
        {question.kind === "hostKey" && (
          <button
            ref={firstRef}
            type="button"
            className="connect-button connect-button-main"
            onClick={() => answerQuestion(ask.id, { kind: "yes" })}
          >
            Accept and remember
          </button>
        )}
        {question.kind === "uploadClash" && (
          <>
            <button
              type="button"
              className="connect-button"
              onClick={() =>
                answerQuestion(ask.id, {
                  kind: "choice",
                  choice: "downloadTheirsAndCompare",
                })
              }
            >
              Download theirs and compare
            </button>
            <button
              type="button"
              className="connect-button"
              onClick={() =>
                answerQuestion(ask.id, { kind: "choice", choice: "keepBoth" })
              }
            >
              Keep both
            </button>
            <button
              ref={firstRef}
              type="button"
              className="connect-button connect-button-main"
              onClick={() =>
                answerQuestion(ask.id, {
                  kind: "choice",
                  choice: "overwriteTheirs",
                })
              }
            >
              Overwrite theirs
            </button>
          </>
        )}
        {words.asksText && (
          <button
            type="button"
            className="connect-button connect-button-main"
            onClick={submit}
          >
            OK
          </button>
        )}
      </div>
      <p className="palette-footer">
        <span>
          {words.asksText ? "Enter answers, Esc cancels" : "Esc cancels"}
        </span>
      </p>
    </dialog>
  );
}
