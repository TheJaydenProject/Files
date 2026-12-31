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
import { mayAnswer } from "../ops/ops-model";
import { setActiveLink } from "./active-link";
import { COMBOS, comboEvents, REFUSED_COMBOS, REFUSED_REASON } from "./combos";
import { base64ToBytes, StreamDecoder } from "./decoder";
import { groupedFingerprint } from "./fingerprint";
import { buttonId, type InputItem, InputQueue, takeUps } from "./input-queue";
import { type LinkControls, toolbarPressed } from "./link-commands";
import { blankNotice, checkedWords, linkTitle } from "./link-model";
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
  | { kind: "connecting" }
  | {
      kind: "connected";
      name: string;
      fingerprint: string;
      byId: boolean;
      width: number;
      height: number;
    }
  /** A first open of this address: the key found there, to accept or not. */
  | { kind: "newHost"; fingerprint: string }
  /** The PC at this address holds another key than the one accepted before. */
  | { kind: "keyChanged"; pinned: string; fingerprint: string }
  | { kind: "ended"; reason: string };

/** One session at a time per window, whatever the window's React does. */
let listener: ((event: LinkEvent) => void) | null = null;
const waiting: LinkEvent[] = [];
let isConnected = false;
/** Which session the events heard belong to: an earlier one's are let go. */
let generation = 0;

function deliver(event: LinkEvent): void {
  if (listener !== null) listener(event);
  else if (waiting.length < 300) waiting.push(event);
}

/** Opens this window's PC, again after its key was accepted or forgotten. */
function connect(): void {
  generation += 1;
  const mine = generation;
  const channel = new Channel<LinkEvent>();
  channel.onmessage = (event) => {
    if (mine === generation) deliver(event);
  };
  void commands.linkConnect(channel).then((result) => {
    if (result.status === "error" && mine === generation) {
      deliver({ kind: "ended", reason: result.error.message });
    }
  });
}

function connectOnce(): void {
  if (isConnected) return;
  isConnected = true;
  connect();
}

function listen(next: ((event: LinkEvent) => void) | null): void {
  listener = next;
  if (next !== null) for (const event of waiting.splice(0)) next(event);
}

async function sendItem(item: InputItem): Promise<void> {
  const result =
    item.kind === "paste"
      ? await commands.linkPaste({ events: item.events })
      : await commands.linkInput({ events: item.events });
  if (result.status === "error") throw new Error(result.error.message);
}

/** The keyboard and mouse for the other PC, in order, a key let go never lost (K5). */
const queue = new InputQueue(sendItem);

/** The monotonic clock, read in effects and handlers only, never while rendering. */
function clockMs(): number {
  return performance.now();
}

/** How long a cover has been up when the person presses one of its buttons. */
function useShownAt() {
  const shownAt = useRef(Number.POSITIVE_INFINITY);
  useEffect(() => {
    shownAt.current = clockMs();
  }, []);
  return shownAt;
}

/**
 * A first open of an address (K1): the fingerprint of the key the PC there holds, to
 * compare with Settings, Link on that PC. Files said nothing to it, and says nothing to
 * a PC there with another key once this one is accepted. Cancel has the focus.
 */
function FirstOpen({
  target,
  fingerprint,
  onOpen,
}: {
  target: string;
  fingerprint: string;
  onOpen(): void;
}) {
  const cancelRef = useRef<HTMLButtonElement>(null);
  const shownAt = useShownAt();
  const [isAnswered, setIsAnswered] = useState(false);
  useEffect(() => cancelRef.current?.focus(), []);
  const open = () => {
    const press = {
      isRepeat: false,
      shownMs: clockMs() - shownAt.current,
      isAnswered,
    };
    if (!mayAnswer(press)) return;
    setIsAnswered(true);
    onOpen();
  };
  return (
    <div className="link-cover" role="alertdialog" aria-labelledby="link-first">
      <p id="link-first">
        Files hasn't opened <bdi>{target}</bdi> from this PC before, and has
        said nothing to it yet.
      </p>
      <p className="link-cover-small">The PC there holds this key:</p>
      <p className="link-print">{groupedFingerprint(fingerprint)}</p>
      <p className="link-cover-small">
        Compare it with Settings, Link on that PC. Open accepts it: after that,
        Files says nothing to a PC at this address that holds another key.
      </p>
      <div className="link-cover-buttons">
        <button
          ref={cancelRef}
          type="button"
          className="link-tool"
          onClick={() => void commands.windowClose()}
        >
          Cancel
        </button>
        <button
          type="button"
          className="link-tool"
          disabled={isAnswered}
          onClick={open}
        >
          Open
        </button>
      </div>
    </div>
  );
}

/**
 * The PC at an address holds another key than the one accepted before (K1): blocked,
 * both fingerprints shown, and a deliberate Forget the old key, after which opening it
 * again shows the new key to accept, as a first open does. Close has the focus.
 */
function KeyChanged({
  target,
  pinned,
  fingerprint,
  onForget,
}: {
  target: string;
  pinned: string;
  fingerprint: string;
  onForget(): void;
}) {
  const closeRef = useRef<HTMLButtonElement>(null);
  const shownAt = useShownAt();
  const [isAnswered, setIsAnswered] = useState(false);
  useEffect(() => closeRef.current?.focus(), []);
  const forget = () => {
    const press = {
      isRepeat: false,
      shownMs: clockMs() - shownAt.current,
      isAnswered,
    };
    if (!mayAnswer(press)) return;
    setIsAnswered(true);
    onForget();
  };
  return (
    <div
      className="link-cover"
      role="alertdialog"
      aria-labelledby="link-changed"
    >
      <p id="link-changed">
        The PC at <bdi>{target}</bdi> holds a different key from the one you
        accepted before, so Files said nothing to it.
      </p>
      <p className="link-cover-small">Key accepted before</p>
      <p className="link-print">{groupedFingerprint(pinned)}</p>
      <p className="link-cover-small">Key it holds now</p>
      <p className="link-print">{groupedFingerprint(fingerprint)}</p>
      <p className="link-cover-small">
        Forget the old key only if you know Files was set up again on that PC
        (its link.key replaced); then Files shows the new key to accept before
        it opens.
      </p>
      <div className="link-cover-buttons">
        <button
          ref={closeRef}
          type="button"
          className="link-tool"
          onClick={() => void commands.windowClose()}
        >
          Close
        </button>
        <button
          type="button"
          className="link-tool"
          disabled={isAnswered}
          onClick={forget}
        >
          Forget the old key
        </button>
      </div>
    </div>
  );
}

/**
 * The Link window (DESIGN Part II "Link window"): another PC's screen, decoded as it
 * comes; this window's keyboard and mouse drive it when its owner allows. F11 is full
 * screen, Ctrl+Shift+D the delay details; every other key goes to the other PC, and the
 * pill sends the combos this PC's own Windows would take. A PC opened by address shows
 * its key first, and a changed one is blocked (K1).
 */
export function LinkWindow() {
  const canvasRef = useRef<HTMLCanvasElement>(null);
  const held = useRef(new Map<string, InputEventDto>());
  const [status, setStatus] = useState<Status>({ kind: "connecting" });
  // The PC as it was opened, which the title shows: never the name it gives itself.
  const [target, setTarget] = useState("");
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
    void commands.linkTarget().then((opened) => {
      if (opened !== null) setTarget((now) => (now === "" ? opened : now));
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
          setTarget(event.target);
          setStatus({ kind: "connecting" });
          break;
        case "connected":
          setStatus({
            kind: "connected",
            name: event.name,
            fingerprint: event.fingerprint,
            byId: event.byId,
            width: event.width,
            height: event.height,
          });
          break;
        case "newHost":
          setStatus({ kind: "newHost", fingerprint: event.fingerprint });
          break;
        case "keyChanged":
          setStatus({
            kind: "keyChanged",
            pinned: event.pinned,
            fingerprint: event.fingerprint,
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
          setNotice(blankNotice(event.on));
          break;
        case "ended":
          // A key to accept, or a changed one, stays up: the session ended for it.
          setStatus((now) =>
            now.kind === "newHost" || now.kind === "keyChanged"
              ? now
              : { kind: "ended", reason: event.reason },
          );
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
      setViewerStats({ decodeMs: taken.decodeMs, fps: taken.fps });
      void commands.linkDecoded(taken);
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
        queue.paste([press]);
        return;
      }
      queue.push([press]);
    };
    const onKeyUp = (e: KeyboardEvent) => {
      const key = scanCodeOf(e.code);
      if (key === null) return;
      e.preventDefault();
      held.current.delete(e.code);
      queue.push([{ kind: "key", ...key, down: false }]);
    };
    // Keys and buttons held as this window loses the keyboard (Alt+Tab here) are let
    // go there.
    const onBlur = () => queue.push(takeUps(held.current, false));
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
      if (wheel !== null) queue.push([{ kind: "wheel", ...wheel }]);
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

  const trust = async () => {
    const result = await commands.linkTrustHost();
    if (result.status === "error") {
      setStatus({ kind: "ended", reason: result.error.message });
      return;
    }
    connect();
  };
  const forgetOldKey = async () => {
    const result = await commands.linkForgetHost();
    if (result.status === "error") {
      setStatus({ kind: "ended", reason: result.error.message });
      return;
    }
    connect();
  };

  const view = { fits, isFullScreen, showsDetails };
  const toolbar = listCommands()
    .filter((c) => c.areas.includes("link") && c.bar !== undefined)
    .sort((a, b) => (a.bar ?? 0) - (b.bar ?? 0));

  return (
    <div className="link-window">
      {!isFullScreen && (
        <Titlebar title={linkTitle(target)} showsMenu={false}>
          <div className="link-toolbar" role="toolbar" aria-label="Link">
            {toolbar.map((command) => (
              <button
                key={command.id}
                type="button"
                className="link-tool"
                aria-pressed={toolbarPressed(command.id, view)}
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
              onClick={() => queue.push(comboEvents(combo))}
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
            const at = pointerAt(e);
            queue.move(at.x, at.y);
          }}
          onPointerDown={(e) => {
            const button = mouseButton(e.button);
            const at = pointerAt(e);
            if (!isLive || button === null) return;
            e.preventDefault();
            e.currentTarget.setPointerCapture(e.pointerId);
            held.current.set(buttonId(button), {
              kind: "mouse",
              ...at,
              button,
              down: false,
            });
            queue.push([{ kind: "mouse", ...at, button, down: true }]);
          }}
          onPointerUp={(e) => {
            const button = mouseButton(e.button);
            const at = pointerAt(e);
            if (!isLive || button === null) return;
            e.preventDefault();
            held.current.delete(buttonId(button));
            queue.push([{ kind: "mouse", ...at, button, down: false }]);
          }}
          // The pointer went elsewhere with a button down: it is let go there too.
          onLostPointerCapture={() => queue.push(takeUps(held.current, true))}
          onContextMenu={(e) => e.preventDefault()}
        />
        {status.kind === "connecting" && (
          <div className="link-cover" role="status">
            <p>
              Opening <bdi>{target || "the other PC"}</bdi>…
            </p>
            <p className="link-cover-small">
              That PC's owner may be asked first.
            </p>
          </div>
        )}
        {status.kind === "newHost" && (
          <FirstOpen
            target={target}
            fingerprint={status.fingerprint}
            onOpen={() => void trust()}
          />
        )}
        {status.kind === "keyChanged" && (
          <KeyChanged
            target={target}
            pinned={status.pinned}
            fingerprint={status.fingerprint}
            onForget={() => void forgetOldKey()}
          />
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
                <bdi>{status.name}</bdi>{" "}
                <span className="link-print">
                  {groupedFingerprint(status.fingerprint)}
                </span>
                {` (${checkedWords(status.byId)})`}
              </p>
            )}
            <StatsPanel host={hostStats} viewer={viewerStats} />
          </div>
        )}
      </div>
    </div>
  );
}
