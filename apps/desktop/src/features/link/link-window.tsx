import { Channel } from "@tauri-apps/api/core";
import { useEffect, useRef, useState } from "react";
import {
  commands,
  type InputEventDto,
  type LinkEvent,
  type SettingsDto_Serialize,
} from "../../bindings";
import { createDispatcher } from "../../commands/dispatcher";
import { buildKeymap } from "../../commands/keymap";
import { getCommand, listCommands, titleOf } from "../../commands/registry";
import { Titlebar } from "../frame/titlebar";
import { setActiveLink } from "./active-link";
import { COMBOS, comboEvents, REFUSED_COMBOS, REFUSED_REASON } from "./combos";
import { base64ToBytes, StreamDecoder } from "./decoder";
import { groupedFingerprint } from "./fingerprint";
import type { LinkControls } from "./link-commands";
import {
  fitRect,
  mouseButton,
  type PictureRect,
  scanCodeOf,
  toRemote,
  wheelDelta,
} from "./remote-input";
import { type HostStats, StatsPanel, type ViewerStats } from "./stats-panel";
import "./link.css";

const CTX = { area: "link" as const };

function runCommand(id: string): void {
  const command = getCommand(id);
  if (command === undefined) return;
  (async () => command.run(CTX))().catch((e: unknown) => {
    console.error(`Command ${id} failed:`, e);
  });
}

/** Where the session stands. */
type Status =
  | { kind: "connecting"; target: string }
  | {
      kind: "connected";
      name: string;
      fingerprint: string;
      checked: boolean;
      width: number;
      height: number;
    }
  | { kind: "ended"; reason: string };

/** One session per window: connected once, whatever the window's React does. */
let listener: ((event: LinkEvent) => void) | null = null;
const waiting: LinkEvent[] = [];
let isConnected = false;

function deliver(event: LinkEvent): void {
  if (listener !== null) listener(event);
  else if (waiting.length < 300) waiting.push(event);
}

function connectOnce(): void {
  if (isConnected) return;
  isConnected = true;
  const channel = new Channel<LinkEvent>();
  channel.onmessage = deliver;
  void commands.linkConnect(channel).then((result) => {
    if (result.status === "error") {
      deliver({ kind: "ended", reason: result.error.message });
    }
  });
}

function listen(next: ((event: LinkEvent) => void) | null): void {
  listener = next;
  if (next !== null) for (const event of waiting.splice(0)) next(event);
}

function sendInput(events: InputEventDto[]): void {
  if (events.length > 0) void commands.linkInput({ events });
}

/** The newest pointer move not sent yet: moves go at most once a frame. */
let pendingMove: { x: number; y: number } | null = null;

function queueMove(at: { x: number; y: number }): void {
  if (pendingMove === null) {
    requestAnimationFrame(() => {
      const move = pendingMove;
      pendingMove = null;
      if (move !== null) {
        sendInput([{ kind: "mouse", ...move, button: null, down: false }]);
      }
    });
  }
  pendingMove = at;
}

/**
 * The Link window (DESIGN Part II "Link window"): another PC's screen, decoded as it
 * comes; this window's keyboard and mouse drive it when its owner allows. F11 is full
 * screen, Ctrl+Shift+D the delay details; every other key goes to the other PC, and the
 * pill sends the combos this PC's own Windows would take.
 */
export function LinkWindow() {
  const canvasRef = useRef<HTMLCanvasElement>(null);
  const held = useRef(new Map<string, InputEventDto>());
  const [status, setStatus] = useState<Status>({
    kind: "connecting",
    target: "",
  });
  const [notice, setNotice] = useState<string | null>(null);
  const [hostStats, setHostStats] = useState<HostStats | null>(null);
  const [viewerStats, setViewerStats] = useState<ViewerStats>({
    decodeMs: 0,
    fps: 0,
  });
  const [showsDetails, setShowsDetails] = useState(false);
  const [fits, setFits] = useState(true);
  const [isFullScreen, setIsFullScreen] = useState(false);
  const [settings, setSettings] = useState<SettingsDto_Serialize | null>(null);
  // The picture's own size, as the decoder last painted it.
  const [pictureSize, setPictureSize] = useState({ width: 0, height: 0 });

  useEffect(() => {
    void commands.settingsGet().then((result) => {
      if (result.status === "ok") setSettings(result.data);
    });
    void commands.linkTarget().then((target) => {
      if (target !== null) {
        setStatus((now) =>
          now.kind === "connecting" ? { kind: "connecting", target } : now,
        );
      }
    });
  }, []);

  // The session: its events to the decoder and the window, the decoder's numbers back.
  useEffect(() => {
    const canvas = canvasRef.current;
    if (canvas === null) return;
    const decoder = new StreamDecoder(canvas, setNotice, (width, height) =>
      setPictureSize({ width, height }),
    );
    listen((event) => {
      switch (event.kind) {
        case "connecting":
          setStatus({ kind: "connecting", target: event.target });
          break;
        case "connected":
          setStatus({
            kind: "connected",
            name: event.name,
            fingerprint: event.fingerprint,
            checked: event.checked,
            width: event.width,
            height: event.height,
          });
          break;
        case "video":
          decoder.push(base64ToBytes(event.au), event.keyframe, event.ts);
          break;
        case "notice":
          setNotice(event.text);
          break;
        case "stats":
          setHostStats({
            rttMs: event.rttMs,
            fps: event.fps,
            kbps: event.kbps,
            encodeMs: event.encodeMs ?? 0,
          });
          break;
        case "blank":
          setNotice(
            event.on
              ? "That PC's screen is blanked: only you see it."
              : "That PC's screen shows again.",
          );
          break;
        case "ended":
          setStatus({ kind: "ended", reason: event.reason });
          decoder.close();
          break;
      }
    });
    connectOnce();
    let last = performance.now();
    const timer = window.setInterval(() => {
      const now = performance.now();
      const taken = decoder.takeStats(now - last);
      last = now;
      setViewerStats(taken);
      void commands.linkDecoded({ decodeMs: taken.decodeMs, fps: taken.fps });
    }, 1000);
    return () => {
      window.clearInterval(timer);
      listen(null);
      decoder.close();
    };
  }, []);

  // A note goes after a while.
  useEffect(() => {
    if (notice === null) return;
    const timer = window.setTimeout(() => setNotice(null), 6000);
    return () => window.clearTimeout(timer);
  }, [notice]);

  const controls: LinkControls = {
    toggleFullScreen: () =>
      void commands.windowToggleFullScreen().then((result) => {
        if (result.status === "ok") setIsFullScreen(result.data);
      }),
    isFullScreen: () => isFullScreen,
    toggleDetails: () => setShowsDetails((shown) => !shown),
    detailsShown: () => showsDetails,
    fit: () => setFits(true),
    realPixels: () => setFits(false),
    fits: () => fits,
  };
  useEffect(() => {
    setActiveLink(controls);
    return () => setActiveLink(null);
  });

  const isLive = status.kind === "connected";

  // Keys: the window's own two go to its commands; every other goes to the other PC.
  const keymap = buildKeymap(listCommands(), settings?.config.keys ?? {});
  useEffect(() => {
    if (!isLive) return;
    const dispatcher = createDispatcher(keymap, runCommand);
    const onKeyDown = (e: KeyboardEvent) => {
      if (dispatcher.handle(e, "link", false)) {
        e.preventDefault();
        return;
      }
      const key = scanCodeOf(e.code);
      if (key === null) return;
      e.preventDefault();
      const press: InputEventDto = { kind: "key", ...key, down: true };
      held.current.set(e.code, { kind: "key", ...key, down: false });
      // Ctrl+V: this PC's clipboard text goes there first, then the keys.
      if (e.code === "KeyV" && e.ctrlKey && !e.repeat) {
        void commands.linkPaste().then(() => sendInput([press]));
        return;
      }
      sendInput([press]);
    };
    const onKeyUp = (e: KeyboardEvent) => {
      const key = scanCodeOf(e.code);
      if (key === null) return;
      e.preventDefault();
      held.current.delete(e.code);
      sendInput([{ kind: "key", ...key, down: false }]);
    };
    // Keys held as this window loses the keyboard (Alt+Tab here) are let go there.
    const onBlur = () => {
      const ups = [...held.current.values()];
      held.current.clear();
      sendInput(ups);
    };
    window.addEventListener("keydown", onKeyDown);
    window.addEventListener("keyup", onKeyUp);
    window.addEventListener("blur", onBlur);
    return () => {
      window.removeEventListener("keydown", onKeyDown);
      window.removeEventListener("keyup", onKeyUp);
      window.removeEventListener("blur", onBlur);
    };
  }, [keymap, isLive]);

  // The wheel needs a listener that may cancel the page's own scrolling.
  useEffect(() => {
    const canvas = canvasRef.current;
    if (canvas === null || !isLive) return;
    const onWheel = (e: WheelEvent) => {
      e.preventDefault();
      const wheel = wheelDelta(e);
      if (wheel !== null) sendInput([{ kind: "wheel", ...wheel }]);
    };
    canvas.addEventListener("wheel", onWheel, { passive: false });
    return () => canvas.removeEventListener("wheel", onWheel);
  }, [isLive]);

  // Where the pointer is on the remote screen: the picture's place in the canvas's box.
  const pointerAt = (e: React.PointerEvent<HTMLCanvasElement>) => {
    const canvas = e.currentTarget;
    const box: PictureRect = canvas.getBoundingClientRect();
    const rect = fits ? fitRect(box, canvas.width, canvas.height) : box;
    return toRemote({ x: e.clientX, y: e.clientY }, rect);
  };

  const title =
    status.kind === "connected"
      ? `${status.name} (Link)`
      : status.kind === "connecting" && status.target !== ""
        ? `${status.target} (Link)`
        : "Link";
  const toolbar = listCommands()
    .filter((c) => c.areas.includes("link") && c.bar !== undefined)
    .sort((a, b) => (a.bar ?? 0) - (b.bar ?? 0));

  return (
    <div className="link-window">
      {!isFullScreen && (
        <Titlebar title={title} showsMenu={false}>
          <div className="link-toolbar" role="toolbar" aria-label="Link">
            {toolbar.map((command) => (
              <button
                key={command.id}
                type="button"
                className="link-tool"
                aria-pressed={command.lit?.(CTX) === true}
                onClick={() => runCommand(command.id)}
              >
                {titleOf(command, CTX)}
              </button>
            ))}
          </div>
        </Titlebar>
      )}
      {isLive && !isFullScreen && (
        // biome-ignore lint/a11y/useSemanticElements: a group of buttons, not a form fieldset.
        <div
          className="link-pill"
          role="group"
          aria-label="Send to the other PC"
        >
          {COMBOS.map((combo) => (
            <button
              key={combo.label}
              type="button"
              className="link-combo"
              onClick={() => sendInput(comboEvents(combo))}
            >
              {combo.label}
            </button>
          ))}
          <span className="link-refused" title={REFUSED_REASON}>
            {REFUSED_COMBOS.join(" and ")}: {REFUSED_REASON}
          </span>
        </div>
      )}
      <div className={fits ? "link-stage link-fit" : "link-stage link-real"}>
        <canvas
          ref={canvasRef}
          className="link-picture"
          style={
            fits
              ? undefined
              : { width: `${pictureSize.width / window.devicePixelRatio}px` }
          }
          onPointerMove={(e) => {
            if (!isLive) return;
            queueMove(pointerAt(e));
          }}
          onPointerDown={(e) => {
            const button = mouseButton(e.button);
            const at = pointerAt(e);
            if (!isLive || button === null) return;
            e.preventDefault();
            e.currentTarget.setPointerCapture(e.pointerId);
            sendInput([{ kind: "mouse", ...at, button, down: true }]);
          }}
          onPointerUp={(e) => {
            const button = mouseButton(e.button);
            const at = pointerAt(e);
            if (!isLive || button === null) return;
            e.preventDefault();
            sendInput([{ kind: "mouse", ...at, button, down: false }]);
          }}
          onContextMenu={(e) => e.preventDefault()}
        />
        {status.kind === "connecting" && (
          <div className="link-cover" role="status">
            <p>Opening {status.target || "the other PC"}…</p>
            <p className="link-cover-small">
              That PC's owner may be asked first.
            </p>
          </div>
        )}
        {status.kind === "ended" && (
          <div className="link-cover" role="alert">
            <p>{status.reason}</p>
            <button
              type="button"
              className="link-tool"
              onClick={() => void commands.windowClose()}
            >
              Close
            </button>
          </div>
        )}
        {notice !== null && (
          <p className="link-notice" role="status">
            {notice}
          </p>
        )}
        {showsDetails && (
          <div className="link-details">
            {status.kind === "connected" && (
              <p className="link-who">
                {status.name}{" "}
                <span className="link-print">
                  {groupedFingerprint(status.fingerprint)}
                </span>
                {status.checked
                  ? " (its key gave the id you opened)"
                  : " (opened by address: compare this with Settings, Link on that PC)"}
              </p>
            )}
            <StatsPanel host={hostStats} viewer={viewerStats} />
          </div>
        )}
      </div>
    </div>
  );
}
