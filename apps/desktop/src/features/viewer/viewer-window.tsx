import { useEffect, useRef, useState } from "react";
import {
  commands,
  type SettingsDto_Serialize,
  type ViewerFolder,
} from "../../bindings";
import { createDispatcher, fieldKeepsKey } from "../../commands/dispatcher";
import { buildKeymap } from "../../commands/keymap";
import { getCommand, listCommands, titleOf } from "../../commands/registry";
import { nameWithShown } from "../../components/label-in-name";
import { formatSize } from "../../lib/format-size";
import { Titlebar } from "../frame/titlebar";
import { startJob } from "../ops/jobs";
import { nextZoom } from "../preview/preview-model";
import { setActiveViewer } from "./active-viewer";
import { type Animation, openAnimation } from "./animated-still";
import {
  cycleSpeed,
  frameDelayMs,
  speedLabel,
  stepFrame,
  stepSpeed,
} from "./animation";
import { type ViewerControls, viewerToolbar } from "./viewer-commands";
import { keepStripThumbs, pictureAfter, stripRange } from "./viewer-model";
import "./viewer.css";

const CTX = { area: "viewer" as const };

/** What the prompt under the toolbar asks. */
type Prompt =
  | { kind: "rename"; text: string }
  | { kind: "open"; text: string }
  | { kind: "delete" };

/** Segoe Fluent Icons for the toolbar's buttons that have one. */
const GLYPHS: Record<string, string> = {
  "viewer.previous": "\uE76B",
  "viewer.next": "\uE76C",
  "viewer.zoom-in": "\uE8A3",
  "viewer.zoom-out": "\uE71F",
  "viewer.fit": "\uE9A6",
  "viewer.frame-back": "\uE892",
  "viewer.frame-forward": "\uE893",
  "viewer.first-frame": "\uE72C",
  "viewer.full-screen": "\uE740",
  "viewer.strip": "\uE8A9",
  "viewer.mark": "\uE734",
  "viewer.rename": "\uE8AC",
  "viewer.delete": "\uE74D",
  "viewer.copy-path": "\uE8C8",
  "viewer.copy": "\uE8C8",
  "viewer.link": "\uE71B",
};

function runCommand(id: string): void {
  const command = getCommand(id);
  if (command === undefined) return;
  (async () => command.run(CTX))().catch((e: unknown) => {
    console.error(`Command ${id} failed:`, e);
  });
}

/**
 * Why a picture didn't show: the reason files-file gave (a missing codec, a broken
 * file), which an <img> can't read, else a plain one.
 */
async function whyNotShown(url: string): Promise<string> {
  const plain = "This picture couldn't be shown.";
  try {
    const answer = await fetch(url);
    if (answer.ok) return plain;
    const text = (await answer.text()).trim();
    return text === "" ? plain : text;
  } catch {
    return plain;
  }
}

function joinPath(folder: string, name: string): string {
  return folder.endsWith("\\") ? `${folder}${name}` : `${folder}\\${name}`;
}

/**
 * The image viewer (DESIGN FR-11, Part II "Image viewer"): one picture of a folder at a
 * time, fitted or zoomed, animated stills played frame by frame, a strip of the
 * folder's pictures, marks, and the link to the pane that opened it.
 */
export function ViewerWindow() {
  const [settings, setSettings] = useState<SettingsDto_Serialize | null>(null);
  const [folder, setFolder] = useState<ViewerFolder | null>(null);
  const [index, setIndex] = useState(0);
  const [url, setUrl] = useState<string | null>(null);
  const [problem, setProblem] = useState<string | null>(null);
  const [zoom, setZoom] = useState<number | null>(null);
  const [natural, setNatural] = useState({ width: 0, height: 0 });
  const [fitted, setFitted] = useState(1);
  const [keepsZoom, setKeepsZoom] = useState(false);
  const [isStripShown, setIsStripShown] = useState(false);
  const [marks, setMarks] = useState<ReadonlySet<string>>(new Set());
  const [isLinked, setIsLinked] = useState(false);
  const [isFullScreen, setIsFullScreen] = useState(false);
  const [animation, setAnimation] = useState<Animation | null>(null);
  const [frame, setFrame] = useState(0);
  const [isPlaying, setIsPlaying] = useState(true);
  const [speed, setSpeed] = useState(1);
  const [isTimelineShown, setIsTimelineShown] = useState(false);
  const [prompt, setPrompt] = useState<Prompt | null>(null);
  const [thumbs, setThumbs] = useState<ReadonlyMap<string, string>>(new Map());
  const stageRef = useRef<HTMLDivElement>(null);
  const canvasRef = useRef<HTMLCanvasElement>(null);

  const file = folder?.files[index] ?? null;
  const path =
    folder !== null && file !== null
      ? joinPath(folder.folder, file.name)
      : null;
  const name = file?.name ?? "";

  useEffect(() => {
    void commands.settingsGet().then((result) => {
      if (result.status !== "ok") return;
      setSettings(result.data);
      setKeepsZoom(result.data.config.viewer.keep_zoom);
    });
    void commands.viewerFirst().then((result) => {
      if (result.status === "ok") {
        setFolder(result.data);
        setIndex(result.data.index);
      } else {
        setProblem(result.error.message);
      }
    });
  }, []);

  // The folder's marks, as this session keeps them.
  const folderPath = folder?.folder ?? null;
  useEffect(() => {
    if (folderPath === null) return;
    void commands.marksList({ folder: folderPath }).then((names) => {
      setMarks(new Set(names));
    });
  }, [folderPath]);

  // The picture: the file itself, or WIC's PNG of a kind the window can't draw.
  useEffect(() => {
    if (path === null) return;
    let isCurrent = true;
    setProblem(null);
    setAnimation(null);
    setFrame(0);
    void commands.viewerPicture({ path, thumbPx: null }).then((result) => {
      if (!isCurrent) return;
      if (result.status === "error") {
        setUrl(null);
        setProblem(result.error.message);
        return;
      }
      setUrl(result.data.url);
      if (result.data.transcoded) return;
      void openAnimation(result.data.url, path).then((found) => {
        if (!isCurrent) {
          found?.close();
          return;
        }
        setAnimation(found);
        setIsPlaying(true);
        if (found !== null) {
          setNatural({ width: found.width, height: found.height });
        }
      });
    });
    return () => {
      isCurrent = false;
    };
  }, [path]);

  // A new picture fits, unless the zoom and position are kept (K).
  useEffect(() => {
    void path;
    if (!keepsZoom) setZoom(null);
  }, [path, keepsZoom]);

  // An animation's frames: drawn as they come due, at the speed chosen.
  useEffect(() => {
    if (animation === null) return;
    let isCurrent = true;
    let timer = 0;
    const show = async () => {
      const canvas = canvasRef.current;
      if (canvas === null) return;
      const duration = await animation.draw(frame, canvas);
      if (!isCurrent || !isPlaying) return;
      timer = window.setTimeout(
        () => {
          if (isCurrent)
            setFrame((f) => stepFrame(f, animation.frameCount, "forward"));
        },
        frameDelayMs(duration, speed),
      );
    };
    void show();
    return () => {
      isCurrent = false;
      window.clearTimeout(timer);
    };
  }, [animation, frame, isPlaying, speed]);
  useEffect(() => () => animation?.close(), [animation]);

  // A linked pane follows the picture shown (L).
  useEffect(() => {
    if (!isLinked || path === null) return;
    void commands.viewerShowing({ path });
  }, [isLinked, path]);

  // The strip's thumbnails near the picture shown.
  const stripSize = settings?.config.viewer.strip_size ?? 96;
  const files = folder?.files;
  useEffect(() => {
    if (!isStripShown || files === undefined || folderPath === null) return;
    const [from, to] = stripRange(index, files.length);
    const shown = files.slice(from, to).map((near) => near.name);
    // Links of pictures that left the strip go: coming back, they get fresh ones.
    const kept = keepStripThumbs(thumbs, shown);
    if (kept !== thumbs) {
      setThumbs(kept);
      return;
    }
    for (const near of files.slice(from, to)) {
      if (thumbs.has(near.name)) continue;
      void commands
        .viewerPicture({
          path: joinPath(folderPath, near.name),
          thumbPx: stripSize,
        })
        .then((result) => {
          if (result.status !== "ok") return;
          setThumbs((all) => new Map(all).set(near.name, result.data.url));
        });
    }
  }, [isStripShown, files, folderPath, index, stripSize, thumbs]);

  const measureFit = (width: number, height: number) => {
    const stage = stageRef.current;
    setNatural({ width, height });
    if (stage === null || width === 0 || height === 0) return;
    setFitted(
      Math.min(1, stage.clientWidth / width, stage.clientHeight / height),
    );
  };

  const go = (to: "previous" | "next" | "first" | "last") => {
    if (files === undefined) return;
    setIndex((i) => pictureAfter(i, files.length, to));
  };

  /** Shows `next` (a file's full path) and its folder, after Open… or a rename. */
  const showPath = async (next: string) => {
    const result = await commands.viewerFolder({ path: next });
    if (result.status === "error") {
      setProblem(result.error.message);
      return;
    }
    setThumbs(new Map());
    setFolder(result.data);
    setIndex(result.data.index);
  };

  const controls: ViewerControls = {
    go,
    zoom: (way) =>
      setZoom((z) =>
        way === "fit" ? null : way === "actual" ? 1 : nextZoom(z, way, fitted),
      ),
    isAnimated: () => animation !== null,
    isPlaying: () => isPlaying,
    togglePlay: () => setIsPlaying((p) => !p),
    stepFrame: (way) => {
      setIsPlaying(false);
      if (animation !== null) {
        setFrame((f) => stepFrame(f, animation.frameCount, way));
      }
    },
    firstFrame: () => setFrame(0),
    speed: () => speed,
    cycleSpeed: () => setSpeed((s) => cycleSpeed(s)),
    stepSpeed: (way) => setSpeed((s) => stepSpeed(s, way)),
    timelineShown: () => isTimelineShown,
    toggleTimeline: () => setIsTimelineShown((t) => !t),
    isFullScreen: () => isFullScreen,
    toggleFullScreen: () =>
      void commands.windowToggleFullScreen().then((result) => {
        if (result.status === "ok") setIsFullScreen(result.data);
      }),
    stripShown: () => isStripShown,
    toggleStrip: () => setIsStripShown((s) => !s),
    keepsZoom: () => keepsZoom,
    toggleKeepZoom: () => setKeepsZoom((k) => !k),
    isMarked: () => marks.has(name),
    toggleMark: () => {
      if (folderPath === null || name === "") return;
      void commands.marksToggle({ folder: folderPath, name }).then((isOn) => {
        setMarks((all) => {
          const next = new Set(all);
          if (isOn) next.add(name);
          else next.delete(name);
          return next;
        });
      });
    },
    rename: () => {
      if (name !== "") setPrompt({ kind: "rename", text: name });
    },
    delete: (permanently) => {
      if (path === null) return;
      if (permanently) {
        setPrompt({ kind: "delete" });
        return;
      }
      void deleteShown(false);
    },
    copyPath: () => {
      if (path !== null) {
        void commands.clipboardCopyPaths({
          items: { kind: "paths", paths: [path] },
        });
      }
    },
    copyPicture: () => {
      if (path !== null) {
        void commands.clipboardCopyPicture({
          items: { kind: "paths", paths: [path] },
        });
      }
    },
    isLinked: () => isLinked,
    toggleLink: () => {
      if (isLinked) void commands.viewerShowing({ path: null });
      setIsLinked((l) => !l);
    },
    leave: () => {
      if (isFullScreen) controls.toggleFullScreen();
      else void commands.windowClose();
    },
    open: () =>
      setPrompt({
        kind: "open",
        text: folderPath === null ? "" : joinPath(folderPath, ""),
      }),
  };

  /** Deletes the picture shown and moves on to the next; the job's card is the main window's. */
  const deleteShown = async (permanently: boolean) => {
    if (path === null || files === undefined) return;
    const job = await startJob(
      { kind: "delete", items: { kind: "paths", paths: [path] }, permanently },
      setProblem,
    );
    if (job === null) return;
    const left = files.filter((_, i) => i !== index);
    setFolder((f) => (f === null ? f : { ...f, files: left }));
    setIndex((i) => Math.min(i, Math.max(0, left.length - 1)));
  };

  useEffect(() => {
    setActiveViewer(controls);
    return () => setActiveViewer(null);
  });

  // The viewer's keys (Part II's "viewer" area); a prompt's text box keeps its own.
  const keymap = buildKeymap(listCommands(), settings?.config.keys ?? {});
  useEffect(() => {
    const dispatcher = createDispatcher(keymap, runCommand);
    const onKeyDown = (e: KeyboardEvent) => {
      const target = e.target;
      const inField =
        target instanceof HTMLInputElement &&
        fieldKeepsKey(target.type === "range" ? "slider" : "text", e);
      if (dispatcher.handle(e, "viewer", inField)) e.preventDefault();
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [keymap]);

  const submitPrompt = async (text: string) => {
    const asked = prompt;
    setPrompt(null);
    if (asked === null) return;
    if (asked.kind === "open") {
      await showPath(text.trim());
    } else if (asked.kind === "rename" && path !== null && text !== name) {
      const renamed = await commands.opsRename({ path, name: text });
      if (renamed.status === "error") setProblem(renamed.error.message);
      else await showPath(joinPath(folderPath ?? "", text));
    }
  };

  const toolbar = viewerToolbar(listCommands(), animation !== null);
  const scale = zoom ?? fitted;
  const position = files === undefined ? "" : `${index + 1} / ${files.length}`;
  const isMarked = marks.has(name);
  // The toggles' pressed states, from this render's state: the commands' `lit` reads
  // the controls, which are set only after a render.
  const pressed: Record<string, boolean> = {
    "viewer.play": isPlaying,
    "viewer.timeline": isTimelineShown,
    "viewer.full-screen": isFullScreen,
    "viewer.strip": isStripShown,
    "viewer.keep-zoom": keepsZoom,
    "viewer.mark": isMarked,
    "viewer.link": isLinked,
  };
  return (
    <div className="viewer" data-full-screen={isFullScreen}>
      {!isFullScreen && (
        <Titlebar
          title={isMarked ? `★ ${name}` : name || "Files"}
          showsMenu={false}
        >
          <div className="viewer-toolbar" role="toolbar" aria-label="Viewer">
            {toolbar.map((command) => {
              const title = titleOf(command, CTX);
              const lit = pressed[command.id];
              const glyph =
                command.id === "viewer.play"
                  ? isPlaying
                    ? "\uE769"
                    : "\uE768"
                  : command.id === "viewer.mark" && isMarked
                    ? "\uE735"
                    : GLYPHS[command.id];
              const shown =
                command.id === "viewer.speed"
                  ? speedLabel(speed)
                  : (command.short ?? title);
              return (
                <button
                  key={command.id}
                  type="button"
                  className="viewer-button"
                  aria-label={
                    glyph === undefined ? nameWithShown(title, shown) : title
                  }
                  aria-pressed={typeof lit === "boolean" ? lit : undefined}
                  title={title}
                  onClick={() => runCommand(command.id)}
                >
                  {glyph === undefined ? (
                    <span className="viewer-button-text">{shown}</span>
                  ) : (
                    <span className="viewer-glyph" aria-hidden="true">
                      {glyph}
                    </span>
                  )}
                </button>
              );
            })}
          </div>
        </Titlebar>
      )}
      {prompt !== null && (
        <form
          className="viewer-prompt"
          onSubmit={(e) => {
            e.preventDefault();
            const text = new FormData(e.currentTarget).get("text");
            void submitPrompt(typeof text === "string" ? text : "");
          }}
        >
          {prompt.kind === "delete" ? (
            <>
              <span>
                Delete “{name}” permanently? It won't go to the recycle bin.
              </span>
              <button
                type="button"
                className="button"
                onClick={() => {
                  setPrompt(null);
                  void deleteShown(true);
                }}
              >
                Delete permanently
              </button>
            </>
          ) : (
            <label className="viewer-prompt-field">
              <span>
                {prompt.kind === "rename" ? "New name" : "Open a picture"}
              </span>
              <input
                // biome-ignore lint/a11y/noAutofocus: the prompt opened by key wants the text box at once.
                autoFocus
                name="text"
                defaultValue={prompt.text}
                spellCheck={false}
                autoComplete="off"
                onKeyDown={(e) => {
                  if (e.key === "Escape") {
                    e.preventDefault();
                    e.stopPropagation();
                    setPrompt(null);
                  }
                }}
              />
            </label>
          )}
          <button
            type="button"
            className="button"
            onClick={() => setPrompt(null)}
          >
            Cancel
          </button>
        </form>
      )}
      <div
        ref={stageRef}
        className="viewer-stage"
        data-fit={zoom === null}
        role="img"
        aria-label={name}
      >
        {problem !== null && (
          <p className="viewer-problem" role="alert">
            {problem}
          </p>
        )}
        {problem === null && animation !== null && (
          <canvas
            ref={canvasRef}
            className="viewer-picture"
            style={
              zoom === null
                ? undefined
                : {
                    width: `${natural.width * scale}px`,
                    maxWidth: "none",
                    maxHeight: "none",
                  }
            }
          />
        )}
        {problem === null && animation === null && url !== null && (
          <img
            className="viewer-picture"
            src={url}
            alt={name}
            onLoad={(e) =>
              measureFit(
                e.currentTarget.naturalWidth,
                e.currentTarget.naturalHeight,
              )
            }
            onError={() => void whyNotShown(url).then(setProblem)}
            style={
              zoom === null
                ? undefined
                : {
                    width: `${natural.width * scale}px`,
                    maxWidth: "none",
                    maxHeight: "none",
                  }
            }
          />
        )}
      </div>
      {animation !== null && isTimelineShown && (
        <label className="viewer-timeline">
          <span>
            Frame {frame + 1} of {animation.frameCount}
          </span>
          <input
            type="range"
            min={0}
            max={animation.frameCount - 1}
            value={frame}
            onChange={(e) => {
              setIsPlaying(false);
              setFrame(Number(e.target.value));
            }}
          />
        </label>
      )}
      {isStripShown && files !== undefined && folderPath !== null && (
        <div className="viewer-strip" role="listbox" aria-label="Pictures">
          {files.slice(...stripRange(index, files.length)).map((near) => {
            const at = files.indexOf(near);
            return (
              <button
                key={near.name}
                type="button"
                role="option"
                aria-selected={at === index}
                className="viewer-thumb"
                style={{ width: stripSize, height: stripSize }}
                title={near.name}
                aria-label={
                  marks.has(near.name) ? `${near.name}, marked` : near.name
                }
                onClick={() => setIndex(at)}
              >
                {thumbs.has(near.name) && (
                  <img
                    src={thumbs.get(near.name)}
                    alt=""
                    // A link that stopped working is asked for again.
                    onError={() =>
                      setThumbs((all) => {
                        const next = new Map(all);
                        next.delete(near.name);
                        return next;
                      })
                    }
                  />
                )}
                {marks.has(near.name) && (
                  <span className="viewer-thumb-mark" aria-hidden="true">
                    ★
                  </span>
                )}
              </button>
            );
          })}
        </div>
      )}
      <p className="viewer-status" role="status">
        <span>{position}</span>
        {natural.width > 0 && (
          <span>
            {natural.width} × {natural.height}
          </span>
        )}
        {file !== null && <span>{formatSize(file.size, 1024)}</span>}
        <span>{Math.round(scale * 100)}%</span>
        {isLinked && <span>Linked to the pane</span>}
      </p>
    </div>
  );
}
