import { useEffect, useRef, useState } from "react";
import { commands } from "../../bindings";
import { firstMissingLine } from "./editor-model";

/** Lines asked of Rust at a time (a reply may hold fewer: Rust caps its size). */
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
  const [lines, setLines] = useState<ReadonlyMap<number, string>>(new Map());
  // The requests on their way (lines from `start`, up to `end`), and which file they
  // were for: a new file or one that grew drops what comes back for the old one.
  const asked = useRef<{ start: number; end: number }[]>([]);
  const generation = useRef(0);
  const boxRef = useRef<HTMLDivElement>(null);
  const first = Math.min(
    Math.max(0, total - 1),
    Math.floor((scrollTop * scale) / lineHeight),
  );

  // A new file, or one that grew (Alt+F): lines read before may have moved.
  useEffect(() => {
    void path;
    void total;
    generation.current++;
    asked.current = [];
    setLines(new Map());
  }, [path, total]);

  // The first line in view not read nor asked for is asked for, a chunk at a time.
  useEffect(() => {
    const missing = firstMissingLine(
      (line) => lines.has(line),
      (line) => asked.current.some((r) => line >= r.start && line < r.end),
      first,
      Math.min(total, first + rows),
    );
    if (missing === null) return;
    const request = { start: missing, end: missing + CHUNK };
    asked.current.push(request);
    const forFile = generation.current;
    void commands
      .editorLines({ path, first: missing, count: CHUNK })
      .then((result) => {
        asked.current = asked.current.filter((r) => r !== request);
        if (forFile !== generation.current || result.status !== "ok") return;
        setLines((all) => {
          const next = new Map(all);
          result.data.lines.forEach((line, i) => {
            next.set(missing + i, line);
          });
          return next;
        });
      });
  }, [path, first, rows, total, lines]);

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
              <span className="editor-big-text">{lines.get(n) ?? ""}</span>
            </div>
          ))}
        </div>
      </div>
    </div>
  );
}
