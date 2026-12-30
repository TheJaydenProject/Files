import { Channel } from "@tauri-apps/api/core";
import { FitAddon } from "@xterm/addon-fit";
import { Unicode11Addon } from "@xterm/addon-unicode11";
import { WebglAddon } from "@xterm/addon-webgl";
import { type ITheme, Terminal } from "@xterm/xterm";
import "@xterm/xterm/css/xterm.css";
import { useEffect, useRef, useState } from "react";
import { commands, type TerminalEvent_Serialize } from "../../bindings";
import { askToConfirm } from "../ops/confirm";
import { activePane } from "../panes/active-pane";
import {
  decodeOutput,
  exitNote,
  type FollowEvent,
  follow,
  followStart,
  inputGate,
  panelHeight,
  sizeAfterWheel,
  TERMINAL_SIZE,
  terminalSize,
  terminalTarget,
  webLink,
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
      fontSize: terminalSize(size),
      cursorBlink: true,
      allowProposedApi: true,
      scrollback: 5000,
      theme: themeOf(),
      // A link a program prints (OSC 8) opens in the browser after Files' own question,
      // web links only (DESIGN Part II; final review B-9).
      linkHandler: {
        allowNonHttpProtocols: false,
        activate: (_event, uri) => {
          const url = webLink(uri);
          if (url === null) return;
          void askToConfirm({
            message: "Open this link in your browser?",
            detail: url,
            confirm: "Open",
            cancel: "Cancel",
          }).then((isWanted) => {
            if (!isWanted) return;
            void commands.terminalOpenLink({ url }).then((result) => {
              if (result.status === "error") setProblem(result.error.message);
            });
          });
        },
      },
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
    // What the shell's integration said (DESIGN 7.8): whether it takes Files' chords
    // now, and following's memory (terminal-model.ts's follow).
    let isIntegrated = false;
    let isIdle = false;
    let following = followStart(folder);
    let goTimer: number | undefined;
    const canGoTo = () => isIntegrated && isIdle && id !== null;
    /** The shell goes to `target` (the integration's hidden chord), keeping what is
     * typed; no answer within 5 s is said. */
    const sendGoTo = (target: string) => {
      if (id === null) return;
      window.clearTimeout(goTimer);
      goTimer = window.setTimeout(() => {
        if (following.goingTo === null) return;
        following = { ...following, goingTo: null };
        setProblem("the shell did not go to the folder");
      }, 5000);
      void commands.terminalGoTo({ id, folder: target }).then((result) => {
        if (result.status === "error") {
          step({ kind: "goErr" });
          setProblem(result.error.message);
        }
      });
    };
    /** Following takes a step; its action, if any, happens. */
    const step = (event: FollowEvent) => {
      const terminalState = getTerminal();
      const next = follow(following, event, {
        followsPane: terminalState.isFollowingPane,
        paneFollows: terminalState.isPaneFollowing,
        canGoTo: canGoTo(),
        paneAddress: activePane()?.address() ?? "",
      });
      following = next.state;
      if (following.goingTo === null) window.clearTimeout(goTimer);
      if (next.action?.kind === "goTo") sendGoTo(next.action.folder);
      if (next.action?.kind === "openPane") {
        activePane()?.openPlace(next.action.folder);
      }
    };
    const channel = new Channel<TerminalEvent_Serialize>();
    channel.onmessage = (event) => {
      if (!isCurrent) return;
      switch (event.kind) {
        case "output":
          term.write(decodeOutput(event.data));
          return;
        case "exit":
          // Nothing more goes to an ended shell: no go-to, no typing.
          isIntegrated = false;
          isIdle = false;
          id = null;
          step({ kind: "exit" });
          setTerminal({ hasShell: false });
          if (closesOnExit) setTerminal({ isShown: false });
          else term.write(`\r\n\x1b[2m${exitNote(event.code)}\x1b[0m\r\n`);
          return;
        case "ready":
          isIntegrated = event.readline;
          return;
        case "prompt":
          isIdle = true;
          return;
        case "run":
          isIdle = false;
          return;
        case "where":
          step({ kind: "where", path: event.path, fs: event.fs });
          return;
        case "went":
          step({ kind: "went", path: event.path });
          setProblem(null);
          return;
        case "goErr":
          step({ kind: "goErr" });
          setProblem(`the shell did not go to the folder: ${event.message}`);
          return;
        default:
          return;
      }
    };
    // "Terminal follows pane": the pane's place, looked at twice a second.
    // SIMPLIFICATION: polled rather than heard of; a pane change shows in the shell
    // within half a second.
    const watch = window.setInterval(() => {
      const address = activePane()?.address();
      if (address !== undefined) step({ kind: "pane", address });
    }, 500);
    const gate = inputGate((shell, data) =>
      commands.terminalWrite({ id: shell, data }).then((result) => {
        if (result.status === "error") setProblem(result.error.message);
      }),
    );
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
    // Every new grid (the panel's size, the text size) reaches the pseudo-console.
    const resized = term.onResize(({ cols, rows }) => {
      if (id === null) return;
      void commands.terminalResize({ id, cols, rows }).then((result) => {
        if (result.status === "error") setProblem(result.error.message);
      });
    });
    const observer = new ResizeObserver(() => {
      if (host.clientWidth === 0 || host.clientHeight === 0) return;
      fit.fit();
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
      focus: () => {
        // xterm.js takes text that comes without key presses (an IME, the emoji
        // panel) only once a key was let go here, and the Ctrl+J that hid the panel
        // was let go elsewhere: a release in its place lets such text in again.
        term.textarea?.dispatchEvent(
          new KeyboardEvent("keyup", { key: "Unidentified" }),
        );
        term.focus();
      },
      hasFocus: () => host.contains(document.activeElement),
      isIntegrated: () => isIntegrated && id !== null,
      goTo: (target) => {
        // The pane stays where it is: following starts from its place again.
        following = {
          ...following,
          lastPaneAddress: activePane()?.address() ?? following.lastPaneAddress,
        };
        // There already, or a place no shell can stand in: nothing to do.
        const where = terminalTarget(target, following.shellFolder);
        if (where === null) return;
        if (!canGoTo() || following.goingTo !== null) {
          setProblem(
            isIdle
              ? "the shell did not answer"
              : "the shell is not taking what is typed",
          );
          return;
        }
        following = { ...following, goingTo: where };
        sendGoTo(where);
      },
    });
    return () => {
      isCurrent = false;
      window.clearTimeout(goTimer);
      window.clearInterval(watch);
      setTerminalPanel(null);
      host.removeEventListener("wheel", onWheel);
      observer.disconnect();
      resized.dispose();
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
    shown.term.options.fontSize = terminalSize(size);
    // A new grid: term.onResize tells the pseudo-console.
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
