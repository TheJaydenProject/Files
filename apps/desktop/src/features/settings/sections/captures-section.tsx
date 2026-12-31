import { useEffect, useRef, useState } from "react";
import { type CapturesStatus_Serialize, commands } from "../../../bindings";
import { CapturesFolderDialog } from "../../capture/captures-folder-dialog";
import {
  captureStatusLines,
  numberChoices,
  readAgainAfterRestart,
} from "../capture-lines";
import { ROW_WORDS, type SectionProps } from "../settings-catalog";
import { SwitchRow } from "./switch-row";

/** How long the helper gets to take or let go of the keys before the status is read. */
const SETTLE_MS = 400;

/** `captures.keep_awake`'s choices, in minutes after a recording. */
const KEEP_AWAKE = {
  values: [0, 1, 5, 15, 30],
  labelOf: (minutes: number) =>
    minutes === 0
      ? "Only while recording"
      : `${minutes} minute${minutes === 1 ? "" : "s"} after`,
};

/** `captures.gif_fps`'s choices: GIF times frames in hundredths, so 50 at most (D-34). */
const GIF_FPS = {
  values: [10, 15, 20, 25, 30, 50],
  labelOf: (fps: number) => `at ${fps} frames a second`,
};

/** `captures.gif_offer_mb`'s choices. */
const GIF_OFFER_MB = {
  values: [2, 4, 8, 16, 32, 64],
  labelOf: (mb: number) => `${mb} MB`,
};

/** `captures.max_fps`'s choices (DESIGN D-34). */
const MAX_FPS = {
  values: [30, 60, 120, 144, 240],
  labelOf: (fps: number) => `${fps} frames a second`,
};

/** A setting with a few numbers to choose from, as a drop-down. */
function NumberChoiceRow({
  settingKey,
  label,
  help,
  value,
  choices,
  save,
}: {
  settingKey: string;
  label: string;
  help: string;
  value: number;
  choices: { values: readonly number[]; labelOf: (n: number) => string };
  save: SectionProps["save"];
}) {
  const id = `settings-${settingKey.replace(".", "-")}`;
  return (
    <div className="settings-row">
      <label className="settings-choice" htmlFor={id}>
        {label}
      </label>
      <select
        id={id}
        value={value}
        aria-describedby={`${id}-help`}
        onChange={(e) =>
          save(settingKey, { kind: "int", value: Number(e.target.value) })
        }
      >
        {numberChoices(choices.values, value).map((n) => (
          <option key={n} value={n}>
            {choices.labelOf(n)}
          </option>
        ))}
      </select>
      <p id={`${id}-help`} className="settings-help settings-help-tight">
        {help}
      </p>
    </div>
  );
}

interface CapturesSectionProps extends SectionProps {
  /** Keeps `folder` as `captures.folder` ("" for Files' own); the refusal's words. */
  saveFolder(folder: string): Promise<string | null>;
}

/**
 * Captures (DESIGN Part II, "Capture hotkeys" and the Captures labels): the capture keys,
 * capture mode at sign-in, which keys the helper holds with who holds the rest, and where
 * captures go.
 */
export function CapturesSection({
  config,
  isShown,
  save,
  saveError,
  saveFolder,
}: CapturesSectionProps) {
  const [status, setStatus] = useState<CapturesStatus_Serialize | null>(null);
  const [isRestarting, setIsRestarting] = useState(false);
  const [restartError, setRestartError] = useState<string | null>(null);
  const [own, setOwn] = useState<string | null>(null);
  const [isChoosingFolder, setIsChoosingFolder] = useState(false);
  const keysOn = config.captures.keys;
  const snipOn = config.captures.snip;
  const folder = config.captures.folder;
  // What File Explorer took as it last started, as far as this Settings knows: the
  // snip key as Settings opened, and as it was at each restart from here.
  const [explorerSnip, setExplorerSnip] = useState(snipOn);
  const timers = useRef<number[]>([]);

  useEffect(() => {
    void commands.captureOwnFolder().then(setOwn);
    const pending = timers.current;
    return () => {
      for (const timer of pending) window.clearTimeout(timer);
    };
  }, []);

  // Explorer reads DisabledHotkeys only as it starts: the snip key changes hands here,
  // and capture mode takes Win+Shift+S once the new taskbar is up.
  const restart = async () => {
    setIsRestarting(true);
    setRestartError(null);
    const result = await commands.explorerRestart();
    if (result.status === "error") setRestartError(result.error.message);
    else setExplorerSnip(snipOn);
    readAgainAfterRestart(
      () => void commands.capturesStatus().then(setStatus),
      (read, ms) => {
        timers.current.push(window.setTimeout(read, ms));
      },
    );
    setIsRestarting(false);
  };

  // biome-ignore lint/correctness/useExhaustiveDependencies: a change to either switch is what reads the status again.
  useEffect(() => {
    void commands.capturesStatus().then(setStatus);
    // And again a moment later: the helper takes the keys after it hears of a change.
    const timer = window.setTimeout(
      () => void commands.capturesStatus().then(setStatus),
      SETTLE_MS,
    );
    return () => window.clearTimeout(timer);
  }, [keysOn, snipOn]);

  const lines =
    status === null
      ? []
      : captureStatusLines(status, { on: snipOn, explorerHas: explorerSnip });
  return (
    <section className="settings-section" aria-labelledby="settings-captures">
      <h3 id="settings-captures">Captures</h3>
      {isShown(ROW_WORDS.captureKeys) && (
        <SwitchRow
          settingKey="captures.keys"
          label="Capture keys"
          help="PrtSc captures the screen, Alt+PrtSc the front window and Ctrl+PrtSc a region; Shift+PrtSc records an MP4 and Ctrl+Shift+PrtSc a GIF."
          isOn={keysOn}
          save={save}
          saveError={saveError}
        />
      )}
      {isShown(ROW_WORDS.captureAtLogin) && (
        <SwitchRow
          settingKey="captures.at_login"
          label="Start capture mode at login"
          help="Windows starts Files' capture mode, its tray icon and keys, when you sign in."
          isOn={config.captures.at_login}
          save={save}
          saveError={saveError}
        />
      )}
      {isShown(ROW_WORDS.captureSnip) && (
        <SwitchRow
          settingKey="captures.snip"
          label="Win+Shift+S snips a region"
          help="Files takes Win+Shift+S from the Snipping Tool once File Explorer restarts. Also turns off Win+S, Windows search."
          isOn={snipOn}
          save={save}
          saveError={saveError}
        />
      )}
      {isShown(ROW_WORDS.captureSnip) && (
        <div className="settings-row">
          <button
            type="button"
            className="button"
            disabled={isRestarting}
            onClick={() => void restart()}
          >
            Restart File Explorer (closes its windows)
          </button>
          {restartError !== null && (
            <p className="settings-error" role="alert">
              {restartError}
            </p>
          )}
        </div>
      )}
      {isShown(ROW_WORDS.captureFollow) && (
        <SwitchRow
          settingKey="captures.follow_window"
          label="Follow the clicked window"
          help="A recording started by clicking a window moves with it, and ends when it closes."
          isOn={config.captures.follow_window}
          save={save}
          saveError={saveError}
        />
      )}
      {isShown(ROW_WORDS.captureCopy) && (
        <SwitchRow
          settingKey="captures.copy_recordings"
          label="Copy finished recordings to the clipboard"
          help="A finished recording goes on the clipboard as a file, ready to paste into a chat or an email."
          isOn={config.captures.copy_recordings}
          save={save}
          saveError={saveError}
        />
      )}
      {isShown(ROW_WORDS.captureHdr) && (
        <SwitchRow
          settingKey="captures.hdr_tonemap"
          label="Tone-map HDR screens"
          help="A capture of a screen showing HDR keeps its colours as you see them. Off, Windows converts it, as Files 1.0 did, which can look washed out."
          isOn={config.captures.hdr_tonemap}
          save={save}
          saveError={saveError}
        />
      )}
      {isShown(ROW_WORDS.captureTracks) && (
        <SwitchRow
          settingKey="captures.audio_two_tracks"
          label="Record sound as two tracks"
          help="The PC's sound and the microphone, each a track of its own; otherwise only the PC's sound."
          isOn={config.captures.audio_two_tracks}
          save={save}
          saveError={saveError}
        />
      )}
      {isShown(ROW_WORDS.captureAwake) && (
        <NumberChoiceRow
          settingKey="captures.keep_awake"
          label="Keep awake for"
          help="No sleep, screen saver or idle lock while recording, and for this long after."
          value={config.captures.keep_awake}
          choices={KEEP_AWAKE}
          save={save}
        />
      )}
      {isShown(ROW_WORDS.captureFps) && (
        <NumberChoiceRow
          settingKey="captures.max_fps"
          label="Record at most"
          help="Recordings take the screen's own refresh rate, up to this. Higher rates make files several times bigger."
          value={config.captures.max_fps}
          choices={MAX_FPS}
          save={save}
        />
      )}
      {isShown(ROW_WORDS.captureGifFps) && (
        <NumberChoiceRow
          settingKey="captures.gif_fps"
          label="Make the GIF"
          help="GIF recordings keep their own frame rate: more frames move more smoothly and make bigger files."
          value={config.captures.gif_fps}
          choices={GIF_FPS}
          save={save}
        />
      )}
      {isShown(ROW_WORDS.captureGifOffer) && (
        <NumberChoiceRow
          settingKey="captures.gif_offer_mb"
          label="Offer an MP4 for GIFs over (MB)"
          help={
            'A bigger GIF\'s note offers "As MP4 instead": the same recording, many times smaller.'
          }
          value={config.captures.gif_offer_mb}
          choices={GIF_OFFER_MB}
          save={save}
        />
      )}
      {isShown(ROW_WORDS.captureFolder) && (
        <div className="settings-row">
          <button
            type="button"
            className="button"
            aria-describedby="settings-captures-folder-help"
            disabled={own === null}
            onClick={() => setIsChoosingFolder(true)}
          >
            Captures folder…
          </button>
          <p
            id="settings-captures-folder-help"
            className="settings-help settings-help-tight"
          >
            {folder !== ""
              ? folder
              : `Captures in your Pictures folder${own === null ? "" : `: ${own}`}`}
          </p>
        </div>
      )}
      {isChoosingFolder && own !== null && (
        <CapturesFolderDialog
          ask={{ current: folder, own }}
          save={saveFolder}
          onClose={() => setIsChoosingFolder(false)}
        />
      )}
      {isShown(ROW_WORDS.capturePng) && (
        <p className="settings-text">Transparent pictures are always PNG.</p>
      )}
      {lines.length > 0 && (
        <div role="status">
          {lines.map((line) => (
            <p key={line} className="settings-text">
              {line}
            </p>
          ))}
        </div>
      )}
    </section>
  );
}
