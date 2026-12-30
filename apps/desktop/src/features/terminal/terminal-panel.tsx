import { Channel } from "@tauri-apps/api/core";
import { FitAddon } from "@xterm/addon-fit";
import { Unicode11Addon } from "@xterm/addon-unicode11";
import { WebglAddon } from "@xterm/addon-webgl";
import { type ITheme, Terminal } from "@xterm/xterm";
import "@xterm/xterm/css/xterm.css";
import { useEffect, useRef, useState } from "react";
import { commands, type TerminalEvent_Serialize } from "../../bindings";
import {
  decodeOutput,
  exitNote,
  inputGate,
  panelHeight,
  sizeAfterWheel,
  TERMINAL_SIZE,
} from "./terminal-model";
import {
  getTerminal,
  setTerminal,
  setTerminalPanel,
  useTerminal,
} from "./terminal-store";
import "./terminal.css";

/** The terminal's colours, from the window's. */
function themeOf(): ITheme {
  const css = getComputedStyle(document.documentElement);
  const read = (name: string, fallback: string) =>
    css.getPropertyValue(name).trim() || fallback;
  return {
    background: read("--surface", "#262626"),
    foreground: read("--fg", "#e8e8e8"),
    cursor: read("--accent", "#4aa3ff"),
    selectionBackground: read("--selected-row", "#264f78"),
  };
}

const saveSize = (size: number) =>
  void commands
    .settingsSet({ key: "terminal.size", value: { kind: "int", value: size } })
    .then((result) => {
      if (result.status === "error") console.warn(result.error.message);
    });

/** Text on the clipboard, through Rust (navigator.clipboard may ask first in WebView2). */
const copyText = (text: string) =>
  void commands.editorClipboardSet({ text }).then((result) => {
    if (result.status === "error") console.warn(result.error.message);
  });

/**
 * The terminal panel (Ctrl+J, Part II "Terminal"): a shell in a pseudo-console, drawn by
 * xterm.js. A new start (Open terminal here) ends the shell before it; hiding the
 * panel keeps the shell running.
 */
export default function TerminalPanel(props: {
  size: number;
  closesOnExit: boolean;
}) {
  const { size, closesOnExit } = props;
  const terminal = useTerminal();
  const hostRef = useRef<HTMLDivElement>(null);
  const termRef = useRef<{ term: Terminal; fit: FitAddon } | null>(null);
  const [problem, setProblem] = useState<string | null>(null);
  const { folder, count } = terminal.start;

  // One shell a start: the panel's xterm, its session, what it prints and what is typed.
  // A new size or closing rule applies to the shell running; only a start makes one.
  // biome-ignore lint/correctness/useExhaustiveDependencies: size and closesOnExit are read as the shell starts; the effects below apply later changes.
  useEffect(() => {
    void count;
    const host = hostRef.current;
    if (host === null) return;
    setProblem(null);
    const term = new Terminal({
      fontFamily: '"Cascadia Mono", Consolas, monospace',
      fontSize: size,
      cursorBlink: true,
      allowProposedApi: true,
      scrollback: 5000,
      theme: themeOf(),
    });
    const fit = new FitAddon();
    term.loadAddon(fit);
    term.loadAddon(new Unicode11Addon());
    term.unicode.activeVersion = "11";
    term.open(host);
    try {
      const webgl = new WebglAddon();
      webgl.onContextLoss(() => webgl.dispose());
      term.loadAddon(webgl);
    } catch (e) {
      console.warn("The terminal draws without WebGL:", e);
    }
    fit.fit();
    termRef.current = { term, fit };
    let id: number | null = null;
    let isCurrent = true;
    term.attachCustomKeyEventHandler((e) => {
      if (e.type !== "keydown") return true;
      const key = e.key.toLowerCase();
      const ctrlOnly = e.ctrlKey && !e.altKey && !e.metaKey;
      // The window's keys: Ctrl+J hides the panel.
      if (ctrlOnly && key === "j") return false;
      if (ctrlOnly && !e.shiftKey && key === "0") {
        e.preventDefault();
        e.stopPropagation();
        saveSize(TERMINAL_SIZE.normal);
        return false;
      }
      // Ctrl+V pastes (the page's paste reaches xterm); Ctrl+C copies a selection.
      if (ctrlOnly && !e.shiftKey && key === "v") return false;
      if (ctrlOnly && !e.shiftKey && key === "c" && term.hasSelection()) {
        copyText(term.getSelection());
        term.clearSelection();
        e.preventDefault();
        return false;
      }
      return true;
    });
    const channel = new Channel<TerminalEvent_Serialize>();
    channel.onmessage = (event) => {
      if (!isCurrent) return;
      if (event.kind === "output") {
        term.write(decodeOutput(event.data));
        return;
      }
      setTerminal({ hasShell: false });
      if (closesOnExit) setTerminal({ isShown: false });
      else term.write(`\r\n\x1b[2m${exitNote(event.code)}\x1b[0m\r\n`);
    };
    const gate = inputGate((shell, data) => {
      void commands.terminalWrite({ id: shell, data }).then((result) => {
        if (result.status === "error") setProblem(result.error.message);
      });
    });
    void commands
      .terminalOpen({ cwd: folder, cols: term.cols, rows: term.rows }, channel)
      .then((result) => {
        if (result.status === "error") {
          setProblem(result.error.message);
          setTerminal({ hasShell: false });
          return;
        }
        if (!isCurrent) {
          void commands.terminalClose({ id: result.data });
          return;
        }
        id = result.data;
        gate.open(result.data);
        setTerminal({ hasShell: true });
      });
    // Before the id is known, what xterm sends (its answer to the console's cursor
    // question among it) waits in the gate rather than being lost.
    const typed = term.onData((data) => gate.type(data));
    // The panel may have mounted after the command that showed it asked for the keyboard.
    if (getTerminal().isShown) term.focus();
    let size_ = { cols: term.cols, rows: term.rows };
    const observer = new ResizeObserver(() => {
      if (host.clientWidth === 0 || host.clientHeight === 0) return;
      fit.fit();
      if (term.cols === size_.cols && term.rows === size_.rows) return;
      size_ = { cols: term.cols, rows: term.rows };
      if (id === null) return;
      void commands
        .terminalResize({ id, cols: term.cols, rows: term.rows })
        .then((result) => {
          if (result.status === "error") setProblem(result.error.message);
        });
    });
    observer.observe(host);
    const onWheel = (e: WheelEvent) => {
      if (!e.ctrlKey) return;
      e.preventDefault();
      saveSize(
        sizeAfterWheel(term.options.fontSize ?? TERMINAL_SIZE.normal, e.deltaY),
      );
    };
    host.addEventListener("wheel", onWheel, { passive: false });
    setTerminalPanel({
      focus: () => term.focus(),
      hasFocus: () => host.contains(document.activeElement),
    });
    return () => {
      isCurrent = false;
      setTerminalPanel(null);
      host.removeEventListener("wheel", onWheel);
      observer.disconnect();
      typed.dispose();
      if (id !== null) void commands.terminalClose({ id });
      termRef.current = null;
      term.dispose();
    };
  }, [count, folder]);

  // Text size (Ctrl+wheel, Ctrl+0, Settings) on the shell running.
  useEffect(() => {
    const shown = termRef.current;
    if (shown === null) return;
    shown.term.options.fontSize = size;
    shown.fit.fit();
  }, [size]);

  // Shown again: it takes the panel's size and the keyboard.
  useEffect(() => {
    if (!terminal.isShown) return;
    requestAnimationFrame(() => termRef.current?.fit.fit());
  }, [terminal.isShown]);

  return (
    <section
      className="terminal-panel"
      aria-label="Terminal"
      hidden={!terminal.isShown}
      style={{ height: terminal.height }}
    >
      {/* biome-ignore lint/a11y/useSemanticElements: a focusable splitter has no element of its own. */}
      <div
        className="terminal-resizer"
        role="separator"
        aria-orientation="horizontal"
        aria-label="Terminal height"
        aria-valuenow={terminal.height}
        aria-valuemin={80}
        tabIndex={0}
        onKeyDown={(e) => {
          const step =
            e.key === "ArrowUp" ? 16 : e.key === "ArrowDown" ? -16 : 0;
          if (step === 0) return;
          e.preventDefault();
          setTerminal({
            height: panelHeight(terminal.height + step, window.innerHeight),
          });
        }}
        onPointerDown={(e) => {
          const startY = e.clientY;
          const startHeight = terminal.height;
          const move = (m: PointerEvent) =>
            setTerminal({
              height: panelHeight(
                startHeight + startY - m.clientY,
                window.innerHeight,
              ),
            });
          const up = () => {
            window.removeEventListener("pointermove", move);
            window.removeEventListener("pointerup", up);
            termRef.current?.fit.fit();
          };
          window.addEventListener("pointermove", move);
          window.addEventListener("pointerup", up);
        }}
      />
      <div className="terminal-head">
        <span className="terminal-title">TERMINAL</span>
        {problem !== null && (
          <span className="terminal-problem" role="alert">
            {problem}
          </span>
        )}
        <button
          type="button"
          className="terminal-icon"
          aria-label="Hide the terminal (Ctrl+J)"
          title="Hide the terminal (Ctrl+J)"
          onClick={() => setTerminal({ isShown: false })}
        >
          ×
        </button>
      </div>
      <div ref={hostRef} className="terminal-host" />
    </section>
  );
}
