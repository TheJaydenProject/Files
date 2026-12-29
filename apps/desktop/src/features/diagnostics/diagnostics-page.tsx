import { useEffect, useRef, useState } from "react";
import { commands, type DiagnosticsInfo } from "../../bindings";
import { useModalDialog } from "../../components/use-modal-dialog";
import { notify } from "../notifications/notes";
import "../settings/settings-window.css";

/**
 * The Diagnostics page (DESIGN 13): versions, how fast launches open a window, the
 * newest crash report, and the two ways to hand them over. Local only.
 */
export function DiagnosticsPage({
  onClose,
  onOpenLogFolder,
}: {
  onClose(): void;
  onOpenLogFolder(): void;
}) {
  const dialogRef = useRef<HTMLDialogElement>(null);
  const copyRef = useRef<HTMLButtonElement>(null);
  const [info, setInfo] = useState<DiagnosticsInfo | null>(null);

  useModalDialog(dialogRef, copyRef);

  useEffect(() => {
    void commands.diagnosticsInfo().then(setInfo);
  }, []);

  const copy = async () => {
    const copied = await commands.diagnosticsCopy();
    notify(
      copied.status === "ok" ? "Diagnostics copied." : copied.error.message,
    );
  };

  const opens = info?.windowOpens ?? null;
  const thumbs = info?.thumbnails ?? null;
  return (
    // biome-ignore lint/a11y/useKeyWithClickEvents: the click is on the backdrop; keyboard users close with Esc or the Close button.
    <dialog
      ref={dialogRef}
      className="settings"
      aria-labelledby="diagnostics-title"
      onCancel={(e) => {
        e.preventDefault();
        onClose();
      }}
      onClick={(e) => {
        if (e.target === dialogRef.current) onClose();
      }}
    >
      <header className="settings-header">
        <h2 id="diagnostics-title">Diagnostics</h2>
        <button type="button" className="button" onClick={onClose}>
          Close
        </button>
      </header>
      <section
        className="settings-section"
        aria-labelledby="diagnostics-versions"
      >
        <h3 id="diagnostics-versions">Versions</h3>
        <p className="settings-text">
          {info === null
            ? "Reading…"
            : `Files ${info.version}, Windows ${info.windows}, WebView2 ${info.webview2}`}
        </p>
      </section>
      <section className="settings-section" aria-labelledby="diagnostics-opens">
        <h3 id="diagnostics-opens">Window opens</h3>
        <p className="settings-text">
          {opens === null
            ? "No launch has opened a window yet."
            : `Median ${opens.medianMs} ms, 95% within ${opens.p95Ms} ms, the last ${opens.lastMs} ms (over ${opens.count}).`}
        </p>
        <p className="settings-help">
          From a launch (Win+E, a folder, the tray) reaching Files to the new
          window's first paint.
        </p>
      </section>
      <section
        className="settings-section"
        aria-labelledby="diagnostics-thumbs"
      >
        <h3 id="diagnostics-thumbs">Thumbnails</h3>
        <p className="settings-text">
          {thumbs === null
            ? "No view has shown a thumbnail yet."
            : `${thumbs.made} made, median ${thumbs.medianMs} ms, 95% within ${thumbs.p95Ms} ms; ${thumbs.queued} waiting; ${thumbs.timedOut} took too long.`}
        </p>
        {thumbs?.problem ? (
          <p className="settings-text">
            The thumbnail cache had a problem: {thumbs.problem}
          </p>
        ) : null}
      </section>
      <section
        className="settings-section"
        aria-labelledby="diagnostics-crashes"
      >
        <h3 id="diagnostics-crashes">Crash reports</h3>
        <p className="settings-text">
          {info?.newestCrash ? `The newest: ${info.newestCrash}` : "None."}
        </p>
      </section>
      <div className="settings-row settings-choices">
        <button
          ref={copyRef}
          type="button"
          className="button"
          onClick={() => void copy()}
        >
          Copy diagnostics
        </button>
        <button type="button" className="button" onClick={onOpenLogFolder}>
          Open log folder
        </button>
      </div>
      <p className="settings-help">
        Nothing leaves this PC. Copy diagnostics puts the text on the clipboard,
        with no passwords and your home folder shown as ~.
      </p>
    </dialog>
  );
}
