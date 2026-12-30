import { useEffect, useRef, useState } from "react";
import { type BooksFolder, commands } from "../../bindings";
import { useModalDialog } from "../../components/use-modal-dialog";
import { typedFolder } from "./books-folder";
import "../palette/palette.css";

/**
 * Books folder… (DESIGN `books.folder`): where the Books shelf reads its books, a folder
 * of your own or Files' own, which it says ("Files' own: <path>").
 */
export function BooksFolderDialog({
  shown,
  onDone,
  onClose,
}: {
  /** The folder offered as the one to use: the other pane's, or the one shown last. */
  shown: string;
  onDone(): void;
  onClose(): void;
}) {
  const dialogRef = useRef<HTMLDialogElement>(null);
  const inputRef = useRef<HTMLInputElement>(null);
  const [now, setNow] = useState<BooksFolder | null>(null);
  const [text, setText] = useState("");
  const [problem, setProblem] = useState<string | null>(null);

  useModalDialog(dialogRef, inputRef);

  useEffect(() => {
    void commands.booksFolderGet().then((folder) => {
      setNow(folder);
      setText(folder.isOwn ? "" : folder.path);
    });
  }, []);

  const choose = async (path: string | null) => {
    setProblem(null);
    const result = await commands.booksFolderSet({ path });
    if (result.status === "error") {
      setProblem(result.error.message);
      return;
    }
    onDone();
  };

  return (
    // biome-ignore lint/a11y/useKeyWithClickEvents: the click is on the backdrop; keyboard users close with Esc through the dialog's cancel event.
    <dialog
      ref={dialogRef}
      className="palette"
      aria-labelledby="books-folder-label"
      onCancel={(e) => {
        e.preventDefault();
        onClose();
      }}
      onClick={(e) => {
        if (e.target === dialogRef.current) onClose();
      }}
    >
      <form
        onSubmit={(e) => {
          e.preventDefault();
          void choose(typedFolder(text));
        }}
      >
        <input
          ref={inputRef}
          className="palette-input"
          aria-labelledby="books-folder-label"
          aria-describedby="books-folder-now"
          placeholder="A folder, or nothing for Files' own"
          value={text}
          onChange={(e) => setText(e.target.value)}
          spellCheck={false}
          autoComplete="off"
        />
      </form>
      <p id="books-folder-now" className="palette-empty" role="status">
        {problem ??
          (now === null
            ? ""
            : now.isOwn
              ? `Files' own: ${now.path}`
              : `The shelf reads ${now.path}`)}
      </p>
      <p className="palette-footer">
        <span id="books-folder-label">Books folder</span>
        <span>
          <button
            type="button"
            className="button"
            disabled={shown === ""}
            title={shown === "" ? undefined : shown}
            onClick={() => void choose(shown)}
          >
            Use the folder shown
          </button>{" "}
          <button
            type="button"
            className="button"
            onClick={() => void choose(null)}
          >
            Use Files' own
          </button>
        </span>
      </p>
    </dialog>
  );
}
