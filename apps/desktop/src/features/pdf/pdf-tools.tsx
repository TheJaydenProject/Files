import { useState } from "react";
import { passwordPrompt } from "./pdf-load";
import type { ContentsNode } from "./pdf-text";

/** The find box (Ctrl+F): matches light up as you type; Enter and F3 go on. */
export function FindBar(props: {
  query: string;
  status: string;
  onQuery: (query: string) => void;
  onAgain: (previous: boolean) => void;
  onClose: () => void;
}) {
  const { query, status, onQuery, onAgain, onClose } = props;
  return (
    <form
      className="viewer-prompt pdf-find"
      aria-label="Find in the PDF"
      onSubmit={(e) => {
        e.preventDefault();
        onAgain(false);
      }}
    >
      <label className="viewer-prompt-field">
        <span>Find</span>
        <input
          // biome-ignore lint/a11y/noAutofocus: Ctrl+F opens the box to type in at once.
          autoFocus
          value={query}
          spellCheck={false}
          autoComplete="off"
          onChange={(e) => onQuery(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Escape") {
              e.preventDefault();
              e.stopPropagation();
              onClose();
            } else if (e.key === "Enter" && e.shiftKey) {
              e.preventDefault();
              onAgain(true);
            }
          }}
        />
      </label>
      <span className="pdf-find-status" role="status">
        {status}
      </span>
      <button type="button" className="button" onClick={() => onAgain(true)}>
        Previous
      </button>
      <button type="button" className="button" onClick={() => onAgain(false)}>
        Next
      </button>
      <button type="button" className="button" onClick={onClose}>
        Close
      </button>
    </form>
  );
}

/** Asks for a PDF's password; after a miss it says "Wrong password". */
export function PasswordForm(props: {
  wrong: boolean;
  onAnswer: (password: string | null) => void;
}) {
  const { wrong, onAnswer } = props;
  const [text, setText] = useState("");
  return (
    <form
      className="pdf-password"
      onSubmit={(e) => {
        e.preventDefault();
        onAnswer(text);
      }}
    >
      <p role={wrong ? "alert" : undefined}>{passwordPrompt(wrong)}</p>
      <input
        // biome-ignore lint/a11y/noAutofocus: the document waits on this one box.
        autoFocus
        type="password"
        aria-label="Password"
        value={text}
        autoComplete="off"
        onChange={(e) => setText(e.target.value)}
        onKeyDown={(e) => {
          if (e.key === "Escape") {
            e.preventDefault();
            e.stopPropagation();
            onAnswer(null);
          }
        }}
      />
      <div className="pdf-password-buttons">
        <button type="submit" className="button">
          Open
        </button>
        <button type="button" className="button" onClick={() => onAnswer(null)}>
          Cancel
        </button>
      </div>
    </form>
  );
}

/** A contents entry and its own entries, opened or closed. */
function ContentsEntry(props: {
  node: ContentsNode;
  path: string;
  open: ReadonlySet<string>;
  current: number;
  onToggle: (path: string) => void;
  onChoose: (page: number) => void;
}) {
  const { node, path, open, current, onToggle, onChoose } = props;
  const hasChildren = node.children.length > 0;
  const isOpen = open.has(path);
  return (
    <li>
      <div className="pdf-contents-row">
        {hasChildren ? (
          <button
            type="button"
            className="pdf-contents-twisty"
            aria-expanded={isOpen}
            aria-label={node.title}
            onClick={() => onToggle(path)}
          >
            {isOpen ? "\u25BE" : "\u25B8"}
          </button>
        ) : (
          <span className="pdf-contents-twisty" aria-hidden="true" />
        )}
        <button
          type="button"
          className="pdf-contents-title"
          disabled={node.page === null}
          aria-current={node.page === current ? "page" : undefined}
          title={
            node.page === null ? node.title : `${node.title}, page ${node.page}`
          }
          onClick={() => {
            if (node.page !== null) onChoose(node.page);
          }}
        >
          {node.title}
        </button>
      </div>
      {hasChildren && isOpen && (
        <ul>
          {node.children.map((child, at) => (
            <ContentsEntry
              // biome-ignore lint/suspicious/noArrayIndexKey: a PDF's contents never reorder; an entry's place is its identity.
              key={`${path}.${at}`}
              node={child}
              path={`${path}.${at}`}
              open={open}
              current={current}
              onToggle={onToggle}
              onChoose={onChoose}
            />
          ))}
        </ul>
      )}
    </li>
  );
}

/** The contents sidebar (F4): the PDF's whole bookmark tree. */
export function ContentsPanel(props: {
  nodes: readonly ContentsNode[] | null;
  open: ReadonlySet<string>;
  current: number;
  width: number;
  onToggle: (path: string) => void;
  onChoose: (page: number) => void;
  onResize: (width: number, done: boolean) => void;
}) {
  const { nodes, open, current, width, onToggle, onChoose, onResize } = props;
  return (
    <nav className="pdf-contents" aria-label="Contents" style={{ width }}>
      {nodes === null && (
        <p className="pdf-contents-note">Reading the contents…</p>
      )}
      {nodes !== null && nodes.length === 0 && (
        <p className="pdf-contents-note">This PDF has no contents.</p>
      )}
      {nodes !== null && nodes.length > 0 && (
        <ul>
          {nodes.map((node, at) => (
            <ContentsEntry
              key={String(at)}
              node={node}
              path={String(at)}
              open={open}
              current={current}
              onToggle={onToggle}
              onChoose={onChoose}
            />
          ))}
        </ul>
      )}
      {/* Dragged, or moved with Left and Right, to change the sidebar's width (kept as
          viewer.pdf_toc_width). */}
      <button
        type="button"
        className="pdf-contents-resizer"
        aria-label={`Contents width, ${width} pixels`}
        onKeyDown={(e) => {
          if (e.key !== "ArrowLeft" && e.key !== "ArrowRight") return;
          e.preventDefault();
          e.stopPropagation();
          const by = e.key === "ArrowRight" ? 16 : -16;
          onResize(Math.min(600, Math.max(160, width + by)), true);
        }}
        onPointerDown={(e) => {
          const startX = e.clientX;
          const target = e.currentTarget;
          target.setPointerCapture(e.pointerId);
          const widthAt = (x: number) =>
            Math.round(Math.min(600, Math.max(160, width + x - startX)));
          const move = (m: PointerEvent) => onResize(widthAt(m.clientX), false);
          const up = (u: PointerEvent) => {
            target.removeEventListener("pointermove", move);
            target.removeEventListener("pointerup", up);
            onResize(widthAt(u.clientX), true);
          };
          target.addEventListener("pointermove", move);
          target.addEventListener("pointerup", up);
        }}
      />
    </nav>
  );
}
