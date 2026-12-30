import { useEffect, useRef, useState } from "react";
import { commands } from "../../bindings";

/** Lines asked of Rust at a time. */
const CHUNK = 500;
/** Chromium won't size an element past ~33 million px; long files scroll scaled. */
const SCROLL_CAP = 8_000_000;

/**
 * A file too big to edit, read-only (DESIGN FR-14: larger files open read-only): its
 * lines come from Rust's line index a chunk at a time, only those in view.
 */
export function BigFileView(props: {
  path: string;
  total: number;
  /** Where Ctrl+G or Alt+F last sent it: a line from 0, and a count so a repeat moves. */
  jump: { line: number; count: number } | null;
  textSize: number;
  onTopLine: (line: number) => void;
}) {
  const { path, total, jump, textSize, onTopLine } = props;
  const lineHeight = Math.round(textSize * 1.5);
  const scale = Math.max(1, (total * lineHeight) / SCROLL_CAP);
  const [scrollTop, setScrollTop] = useState(0);
  const [rows, setRows] = useState(40);
  const [chunks, setChunks] = useState<ReadonlyMap<number, readonly string[]>>(
    new Map(),
  );
  const boxRef = useRef<HTMLDivElement>(null);
  const first = Math.min(
    Math.max(0, total - 1),
    Math.floor((scrollTop * scale) / lineHeight),
  );

  // A new file, or one that grew (Alt+F): lines read before may have moved.
  useEffect(() => {
    void path;
    void total;
    setChunks(new Map());
  }, [path, total]);

  useEffect(() => {
    const wanted = new Set([
      Math.floor(first / CHUNK),
      Math.floor(Math.min(total, first + rows) / CHUNK),
    ]);
    for (const chunk of wanted) {
      if (chunks.has(chunk)) continue;
      void commands
        .editorLines({ path, first: chunk * CHUNK, count: CHUNK })
        .then((result) => {
          if (result.status !== "ok") return;
          setChunks((all) => new Map(all).set(chunk, result.data.lines));
        });
    }
  }, [path, first, rows, total, chunks]);

  useEffect(() => {
    const box = boxRef.current;
    if (box === null) return;
    const measure = () => setRows(Math.ceil(box.clientHeight / lineHeight) + 1);
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(box);
    return () => observer.disconnect();
  }, [lineHeight]);

  useEffect(() => {
    const box = boxRef.current;
    if (jump === null || box === null) return;
    box.scrollTop = (jump.line * lineHeight) / scale;
  }, [jump, lineHeight, scale]);

  useEffect(() => onTopLine(first), [first, onTopLine]);

  const shown = Array.from(
    { length: Math.max(0, Math.min(rows, total - first)) },
    (_, i) => first + i,
  );
  return (
    <div
      ref={boxRef}
      className="editor-big"
      // biome-ignore lint/a11y/noNoninteractiveTabindex: the read-only text scrolls by keyboard.
      tabIndex={0}
      role="document"
      aria-label="Read-only text"
      style={{ fontSize: textSize }}
      onScroll={(e) => setScrollTop(e.currentTarget.scrollTop)}
    >
      <div
        className="editor-big-space"
        style={{ height: (total * lineHeight) / scale }}
      >
        <div className="editor-big-window" style={{ top: scrollTop }}>
          {shown.map((n) => (
            <div
              key={n}
              className="editor-big-line"
              style={{ height: lineHeight }}
            >
              <span className="editor-big-number">{n + 1}</span>
              <span className="editor-big-text">
                {chunks.get(Math.floor(n / CHUNK))?.[n % CHUNK] ?? ""}
              </span>
            </div>
          ))}
        </div>
      </div>
    </div>
  );
}
