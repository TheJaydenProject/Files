import { useEffect, useState } from "react";
import { type CapturesStatus_Serialize, commands } from "../../../bindings";
import { describeCaptureKeys } from "../capture-lines";
import { ROW_WORDS, type SectionProps } from "../settings-catalog";
import { SwitchRow } from "./switch-row";

/** How long the helper gets to take or let go of the keys before the status is read. */
const SETTLE_MS = 400;

/**
 * Captures (DESIGN Part II, "Capture hotkeys" and the Captures labels): the capture keys,
 * capture mode at sign-in, and which keys the helper holds, with who holds the rest.
 */
export function CapturesSection({
  config,
  isShown,
  save,
  saveError,
}: SectionProps) {
  const [status, setStatus] = useState<CapturesStatus_Serialize | null>(null);
  const keysOn = config.captures.keys;
  const snipOn = config.captures.snip;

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

  const lines = status === null ? [] : describeCaptureKeys(status);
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
