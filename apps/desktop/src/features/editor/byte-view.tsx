import { type KeyboardEvent, useEffect, useRef, useState } from "react";
import { commands, type EditorConfig_Serialize } from "../../bindings";
import { type ByteViewHandle, setActiveByteView } from "./active-byte-view";
import {
  type ByteText,
  byteKind,
  bytesPerRow,
  nextBookmark,
  offsetText,
  textCells,
  typedNibble,
} from "./byte-model";
import { activeTab, getStore, setStore } from "./editor-store";
import { saveRefusal } from "./save-model";

/** Chromium won't size an element past ~33 million px; long files scroll scaled. */
const SCROLL_CAP = 8_000_000;

const fromBase64 = (text: string) =>
  Uint8Array.from(atob(text), (c) => c.charCodeAt(0));
const toBase64 = (bytes: Uint8Array) => btoa(String.fromCharCode(...bytes));
const notice = (text: string) => setStore({ problem: text });

/**
 * The byte view (Ctrl+Shift+H, Part II "Text editor window"): offsets, hex in groups and
 * a side column, bytes coloured by kind; typing hex overwrites (or inserts, after
 * Insert), Ctrl+F2 marks, F2 walks the marks, and after Compare with… F7 walks the
 * differences.
 */
export function ByteView(props: {
  path: string;
  config: EditorConfig_Serialize;
  onChanged: (isChanged: boolean) => void;
}) {
  const { path, config, onChanged } = props;
  const [len, setLen] = useState(0);
  const [version, setVersion] = useState(0);
  const [window_, setWindow] = useState<{ start: number; bytes: Uint8Array }>({
    start: 0,
    bytes: new Uint8Array(),
  });
  const [other, setOther] = useState<string | null>(null);
  const [otherBytes, setOtherBytes] = useState<Uint8Array | null>(null);
  const [cursor, setCursor] = useState(0);
  const [anchor, setAnchor] = useState(0);
  const [isHigh, setIsHigh] = useState(true);
  const [isInserting, setIsInserting] = useState(false);
  const [marks, setMarks] = useState<readonly number[]>([]);
  const [scrollTop, setScrollTop] = useState(0);
  const [size, setSize] = useState({ rows: 30, chars: 120 });
  const boxRef = useRef<HTMLDivElement>(null);

  const lineHeight = Math.round(config.text_size * 1.5);
  const perRow = bytesPerRow(config.byteswidth, size.chars);
  const totalRows = Math.max(1, Math.ceil((len + 1) / perRow));
  const scale = Math.max(1, (totalRows * lineHeight) / SCROLL_CAP);
  const topRow = Math.min(
    Math.max(0, totalRows - 1),
    Math.floor((scrollTop * scale) / lineHeight),
  );
  const first = Math.min(anchor, cursor);
  const last = Math.max(anchor, cursor);

  useEffect(() => {
    void version;
    void commands.bytesOpen({ path }).then((result) => {
      if (result.status === "error") {
        notice(result.error.message);
        return;
      }
      setLen(result.data.len);
      onChanged(result.data.isChanged);
    });
  }, [path, version, onChanged]);

  // The rows in view, read again after each edit.
  useEffect(() => {
    void version;
    const start = topRow * perRow;
    const count = (size.rows + 2) * perRow;
    let isCurrent = true;
    void commands.bytesRead({ path, offset: start, len: count }).then((r) => {
      if (isCurrent && r.status === "ok") {
        setWindow({ start, bytes: fromBase64(r.data) });
      }
    });
    if (other !== null) {
      void commands
        .bytesRead({ path: other, offset: start, len: count })
        .then((r) => {
          if (isCurrent && r.status === "ok") setOtherBytes(fromBase64(r.data));
        });
    }
    return () => {
      isCurrent = false;
    };
  }, [path, other, topRow, perRow, size.rows, version]);

  useEffect(() => {
    const box = boxRef.current;
    if (box === null) return;
    const measure = () => {
      const charWidth = config.text_size * 0.6;
      setSize({
        rows: Math.ceil(box.clientHeight / lineHeight) + 1,
        chars: Math.floor(box.clientWidth / charWidth),
      });
    };
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(box);
    return () => observer.disconnect();
  }, [lineHeight, config.text_size]);

  /** Moves the cursor to `at` (and the selection's end with Shift), keeping it in view. */
  const goTo = (at: number, extend = false) => {
    const next = Math.max(0, Math.min(len, at));
    setCursor(next);
    if (!extend) setAnchor(next);
    setIsHigh(true);
    const row = Math.floor(next / perRow);
    const box = boxRef.current;
    if (box === null) return;
    if (row < topRow || row >= topRow + size.rows - 1) {
      box.scrollTop =
        (Math.max(0, row - Math.floor(size.rows / 2)) * lineHeight) / scale;
    }
  };

  const refresh = () => setVersion((v) => v + 1);

  const byteAt = (at: number): number => {
    const i = at - window_.start;
    return i >= 0 && i < window_.bytes.length ? (window_.bytes[i] ?? 0) : 0;
  };

  const edit = async (bytes: Uint8Array, insert: boolean, at: number) => {
    const result = await commands.bytesEdit({
      path,
      offset: at,
      bytes: toBase64(bytes),
      insert,
    });
    if (result.status === "error") {
      notice(result.error.message);
      return false;
    }
    setLen(result.data.len);
    onChanged(result.data.isChanged);
    refresh();
    return true;
  };

  const typeHex = async (nibble: number) => {
    const at = cursor;
    const isNew = isInserting && isHigh;
    const value = isNew ? nibble << 4 : typedNibble(byteAt(at), nibble, isHigh);
    if (!(await edit(Uint8Array.of(value), isNew, at))) return;
    if (isHigh) {
      setIsHigh(false);
    } else {
      setIsHigh(true);
      setCursor(at + 1);
      setAnchor(at + 1);
    }
  };

  const onKeyDown = (e: KeyboardEvent<HTMLDivElement>) => {
    if (e.altKey || e.metaKey) return;
    const page = perRow * Math.max(1, size.rows - 2);
    const moves: Record<string, () => number> = {
      ArrowLeft: () => cursor - 1,
      ArrowRight: () => cursor + 1,
      ArrowUp: () => cursor - perRow,
      ArrowDown: () => cursor + perRow,
      PageUp: () => cursor - page,
      PageDown: () => cursor + page,
      Home: () => (e.ctrlKey ? 0 : cursor - (cursor % perRow)),
      End: () => (e.ctrlKey ? len : cursor - (cursor % perRow) + perRow - 1),
    };
    const move = moves[e.key];
    if (move !== undefined) {
      e.preventDefault();
      goTo(move(), e.shiftKey);
      return;
    }
    if (!e.ctrlKey && /^[0-9a-fA-F]$/.test(e.key)) {
      e.preventDefault();
      void typeHex(Number.parseInt(e.key, 16));
    }
  };

  const selection = () => ({
    offset: first,
    len: Math.min(len, last + 1) - first,
  });

  const handle: ByteViewHandle = {
    isInserting: () => isInserting,
    toggleInsert: () => setIsInserting((i) => !i),
    bookmark: () =>
      setMarks((all) =>
        all.includes(cursor)
          ? all.filter((m) => m !== cursor)
          : [...all, cursor],
      ),
    stepBookmark: (step) => {
      const found = nextBookmark(marks, cursor, step === 1);
      if (found === null)
        notice("No bookmarks yet: Ctrl+F2 marks the byte at the cursor.");
      else goTo(found);
    },
    stepDifference: (step) => {
      if (other === null) {
        notice(
          "Compare with… first: then F7 and Shift+F7 walk the differences.",
        );
        return;
      }
      void commands
        .bytesNextDifference({
          path,
          other,
          from: step === 1 ? cursor + 1 : cursor,
          forward: step === 1,
        })
        .then((result) => {
          if (result.status === "error") notice(result.error.message);
          else if (result.data === null)
            notice("No more differences that way.");
          else goTo(result.data);
        });
    },
    fillZeros: () => {
      const { offset, len: count } = selection();
      if (count <= 0) return;
      void commands
        .bytesFillZero({ path, offset, len: count })
        .then((result) => {
          if (result.status === "error") notice(result.error.message);
          else {
            onChanged(result.data.isChanged);
            refresh();
          }
        });
    },
    saveRange: () => {
      if (last === first) {
        notice(
          "Select the bytes to save first: Shift with the arrow keys, or Shift and a press.",
        );
        return;
      }
      setStore({ prompt: { kind: "bytes-save-range", text: "" } });
    },
    compare: () =>
      setStore({ prompt: { kind: "bytes-compare", text: other ?? "" } }),
    copyAs: (form) => {
      const { offset, len: count } = selection();
      void commands
        .bytesCopyAs({
          path,
          offset,
          len: Math.max(1, count),
          form,
          upper: config.bytesupper,
        })
        .then((result) => {
          if (result.status === "error") notice(result.error.message);
        });
    },
    reopen: () => void commands.bytesClose({ path }).then(() => refresh()),
    submitPrompt: (kind, text, replace = false) => {
      const target = text.trim();
      if (target === "") return;
      if (kind === "bytes-compare") {
        setOther(target);
        refresh();
        return;
      }
      // A file another tab holds is saved from that tab, never under it.
      const tab = activeTab();
      const refusal =
        tab === undefined ? null : saveRefusal(tab, target, getStore().tabs);
      if (refusal !== null) {
        notice(refusal);
        return;
      }
      const { offset, len: count } = selection();
      void commands
        .bytesSaveRange({
          path,
          offset,
          len: Math.max(1, count),
          target,
          replace,
        })
        .then((result) => {
          if (result.status === "error") notice(result.error.message);
          // A file under the name: Replace it? first (final review C2).
          else if (result.data.kind === "exists") {
            setStore({ prompt: { kind: "bytes-replace", target } });
          }
        });
    },
  };

  useEffect(() => {
    setActiveByteView(handle);
    return () => setActiveByteView(null);
  });

  const group = Math.max(1, config.bytesgroup);
  const rows = Array.from(
    { length: Math.min(size.rows + 1, totalRows - topRow) },
    (_, i) => topRow + i,
  );
  return (
    <div className="editor-bytes-panel">
      <p className="editor-bytes-head" role="status">
        <span>{isInserting ? "Insert" : "Overwrite"}</span>
        <span>
          Offset{" "}
          {offsetText(
            cursor,
            config.bytesoffset === "decimal",
            config.bytesupper,
          )}
        </span>
        {last > first && <span>{last - first + 1} bytes selected</span>}
        <span>{len} bytes</span>
        {other !== null && <span>Comparing with {other} (F7, Shift+F7)</span>}
      </p>
      {/* The bytes take the keyboard as one control; the head says where the cursor is. */}
      {/* biome-ignore lint/a11y/useSemanticElements: a textarea can't draw hex beside a side column; the bytes are drawn here and edited by key. */}
      <div
        ref={boxRef}
        className="editor-bytes"
        role="textbox"
        aria-multiline="true"
        aria-label="Bytes"
        aria-roledescription="byte view"
        tabIndex={0}
        style={{ fontSize: config.text_size }}
        onKeyDown={onKeyDown}
        onScroll={(e) => setScrollTop(e.currentTarget.scrollTop)}
      >
        <div
          style={{
            height: (totalRows * lineHeight) / scale,
            position: "relative",
          }}
        >
          <div className="editor-bytes-window" style={{ top: scrollTop }}>
            {rows.map((row) => {
              const start = row * perRow;
              const from = start - window_.start;
              const bytes = window_.bytes.subarray(
                Math.max(0, from),
                Math.max(0, from + perRow),
              );
              const cells = textCells(bytes, config.bytestext as ByteText);
              return (
                <div
                  key={row}
                  className="editor-bytes-row"
                  style={{ height: lineHeight }}
                >
                  <span className="editor-bytes-offset">
                    {offsetText(
                      start,
                      config.bytesoffset === "decimal",
                      config.bytesupper,
                    )}
                  </span>
                  <span className="editor-bytes-hex">
                    {Array.from(bytes, (b, i) => {
                      const at = start + i;
                      const differs =
                        otherBytes !== null &&
                        otherBytes[from + i] !== undefined &&
                        otherBytes[from + i] !== b;
                      return (
                        // biome-ignore lint/a11y/noStaticElementInteractions: a press puts the cursor on a byte; the keys move it the same way.
                        <span
                          key={at}
                          className="editor-byte"
                          data-kind={
                            config.bytescolours ? byteKind(b) : undefined
                          }
                          data-cursor={at === cursor}
                          data-selected={
                            at >= first && at <= last && last > first
                          }
                          data-mark={marks.includes(at)}
                          data-differs={differs}
                          data-gap={i % group === group - 1}
                          onMouseDown={(e) => {
                            e.preventDefault();
                            boxRef.current?.focus();
                            goTo(at, e.shiftKey);
                          }}
                        >
                          {(config.bytesupper
                            ? b.toString(16).toUpperCase()
                            : b.toString(16)
                          ).padStart(2, "0")}
                        </span>
                      );
                    })}
                  </span>
                  <span className="editor-bytes-text">{cells.join("")}</span>
                </div>
              );
            })}
          </div>
        </div>
      </div>
    </div>
  );
}
