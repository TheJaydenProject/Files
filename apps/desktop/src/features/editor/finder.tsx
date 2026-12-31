import { type KeyboardEvent, useEffect, useState } from "react";
import { commands, type FolderHit } from "../../bindings";
import { searchCount, stepRow } from "./folder-pane-model";

/** A path under `root`, as the lists show it: what follows the folder. */
function underRoot(root: string, path: string): string {
  const prefix = root.endsWith("\\") ? root : `${root}\\`;
  return path.toLowerCase().startsWith(prefix.toLowerCase())
    ? path.slice(prefix.length)
    : path;
}

/** Up, Down and Enter for a list under a text box. */
function listKeys(
  e: KeyboardEvent<HTMLInputElement>,
  at: number,
  count: number,
  move: (at: number) => void,
  choose: () => void,
  close: () => void,
): void {
  const keys: Record<string, () => void> = {
    ArrowDown: () => move(stepRow(at, count, 1)),
    ArrowUp: () => move(stepRow(at, count, -1)),
    Enter: choose,
    Escape: close,
  };
  const run = keys[e.key];
  if (run === undefined) return;
  e.preventDefault();
  e.stopPropagation();
  run();
}

/**
 * Ctrl+Shift+N: find a file by name under the folder pane's folder; the words typed may
 * come in any order. Enter opens the one chosen.
 */
export function FileFinder(props: {
  root: string;
  hidden: boolean;
  onOpen: (path: string) => void;
  onClose: () => void;
}) {
  const { root, hidden, onOpen, onClose } = props;
  const [text, setText] = useState("");
  const [found, setFound] = useState<readonly string[]>([]);
  const [at, setAt] = useState(0);
  const [problem, setProblem] = useState<string | null>(null);

  useEffect(() => {
    if (text.trim() === "") {
      setFound([]);
      return;
    }
    let isCurrent = true;
    const timer = window.setTimeout(() => {
      void commands.editorFindFiles({ root, text, hidden }).then((result) => {
        if (!isCurrent) return;
        if (result.status === "error") {
          setProblem(result.error.message);
          return;
        }
        setProblem(null);
        setFound(result.data);
        setAt(0);
      });
    }, 150);
    return () => {
      isCurrent = false;
      window.clearTimeout(timer);
    };
  }, [root, text, hidden]);

  const choose = () => {
    const path = found[at];
    if (path !== undefined) onOpen(path);
  };
  return (
    <div
      className="editor-finder"
      role="dialog"
      aria-label="Find a file by name"
      // A box over the text: its keys are its own, chords too, until Esc (dialog-keys).
      data-keeps-keys
    >
      <input
        // biome-ignore lint/a11y/noAutofocus: Ctrl+Shift+N opens the box to type in.
        autoFocus
        className="editor-finder-box"
        placeholder={`A file's name under ${root}`}
        value={text}
        spellCheck={false}
        autoComplete="off"
        aria-label="Name"
        onChange={(e) => setText(e.target.value)}
        onKeyDown={(e) => listKeys(e, at, found.length, setAt, choose, onClose)}
      />
      {problem !== null && <p className="editor-finder-problem">{problem}</p>}
      <div
        className="editor-finder-list"
        role="listbox"
        aria-label="Files found"
      >
        {found.map((path, i) => (
          // biome-ignore lint/a11y/useKeyWithClickEvents: the box above takes the list's keys (Up, Down, Enter).
          <div
            key={path}
            role="option"
            aria-selected={i === at}
            className="editor-finder-row"
            tabIndex={-1}
            onMouseDown={(e) => e.preventDefault()}
            onClick={() => onOpen(path)}
          >
            {underRoot(root, path)}
          </div>
        ))}
      </div>
    </div>
  );
}

/**
 * Ctrl+Shift+F: the text in the files under the folder pane's folder (Slice 6's content
 * search), each file at its first match; Enter opens it there.
 */
export function FolderSearch(props: {
  root: string;
  hidden: boolean;
  onOpenAt: (path: string, line: number, column: number) => void;
  onClose: () => void;
}) {
  const { root, hidden, onOpenAt, onClose } = props;
  const [text, setText] = useState("");
  const [matchCase, setMatchCase] = useState(false);
  const [regex, setRegex] = useState(false);
  const [hits, setHits] = useState<readonly FolderHit[] | null>(null);
  const [isSearching, setIsSearching] = useState(false);
  const [problem, setProblem] = useState<string | null>(null);
  const [at, setAt] = useState(0);

  useEffect(() => () => void commands.editorSearchStop(), []);

  const search = () => {
    if (text.trim() === "") return;
    setIsSearching(true);
    setProblem(null);
    void commands
      .editorSearchFolder({ root, text, matchCase, regex, hidden })
      .then((result) => {
        setIsSearching(false);
        if (result.status === "error") {
          setProblem(result.error.message);
          return;
        }
        setHits(result.data);
        setAt(0);
      });
  };
  const choose = () => {
    const hit = hits?.[at];
    if (hit !== undefined) onOpenAt(hit.path, hit.line, hit.column);
    else search();
  };
  return (
    <section className="editor-search" aria-label="Search in the folder">
      <div className="editor-search-head">
        <input
          // biome-ignore lint/a11y/noAutofocus: Ctrl+Shift+F opens the box to type in.
          autoFocus
          className="editor-finder-box"
          placeholder="Text to find in the folder's files"
          value={text}
          spellCheck={false}
          autoComplete="off"
          aria-label="Text"
          onChange={(e) => {
            setText(e.target.value);
            setHits(null);
          }}
          onKeyDown={(e) =>
            listKeys(
              e,
              at,
              hits?.length ?? 0,
              setAt,
              hits === null ? search : choose,
              onClose,
            )
          }
        />
        <label className="editor-search-option">
          <input
            type="checkbox"
            checked={matchCase}
            onChange={(e) => setMatchCase(e.target.checked)}
          />
          Match case
        </label>
        <label className="editor-search-option">
          <input
            type="checkbox"
            checked={regex}
            onChange={(e) => setRegex(e.target.checked)}
          />
          Regular expression
        </label>
        {isSearching && (
          <button
            type="button"
            className="button"
            onClick={() => void commands.editorSearchStop()}
          >
            Stop
          </button>
        )}
      </div>
      {problem !== null && <p className="editor-finder-problem">{problem}</p>}
      <p className="editor-search-count" role="status">
        {isSearching
          ? "Searching…"
          : hits === null
            ? "Enter searches."
            : searchCount(hits.length, 500)}
      </p>
      <div
        className="editor-finder-list"
        role="listbox"
        aria-label="Files holding the text"
      >
        {(hits ?? []).map((hit, i) => (
          // biome-ignore lint/a11y/useKeyWithClickEvents: the box above takes the list's keys (Up, Down, Enter).
          <div
            key={hit.path}
            role="option"
            aria-selected={i === at}
            className="editor-finder-row"
            tabIndex={-1}
            onMouseDown={(e) => e.preventDefault()}
            onClick={() => onOpenAt(hit.path, hit.line, hit.column)}
          >
            <span className="editor-search-file">
              {underRoot(root, hit.path)}:{hit.line}
            </span>
            <span className="editor-search-preview">{hit.preview}</span>
          </div>
        ))}
      </div>
    </section>
  );
}
