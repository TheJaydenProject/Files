import { useEffect, useRef, useState } from "react";
import { commands, events, type SavedConnectionDto } from "../../bindings";
import { useModalDialog } from "../../components/use-modal-dialog";
import "../palette/palette.css";
import "./remote.css";
import { rowLabel } from "./edit-model";
import {
  connectSaved,
  disconnect,
  type LiveConnection,
  listConnections,
  liveConnections,
  removeConnection,
} from "./net-actions";

interface ConnectionsViewProps {
  onClose(): void;
}

/**
 * Connections… (Part II "Remote folders"): the saved connections, each opened or removed
 * from here, and the entries config.toml holds that Files left out, with why. Removing
 * one also forgets the password Credential Manager keeps for it.
 */
export function ConnectionsView({ onClose }: ConnectionsViewProps) {
  const dialogRef = useRef<HTMLDialogElement>(null);
  const firstRef = useRef<HTMLButtonElement>(null);
  const [saved, setSaved] = useState<SavedConnectionDto[]>([]);
  const [problems, setProblems] = useState<string[]>([]);
  const [live, setLive] = useState<LiveConnection[]>([]);
  const [error, setError] = useState<string | null>(null);
  useModalDialog(dialogRef, firstRef);

  useEffect(() => {
    let isDisposed = false;
    const load = () => {
      void listConnections().then((list) => {
        if (isDisposed) return;
        setSaved(list.connections);
        setProblems(list.problems);
      });
      void liveConnections().then((now) => {
        if (!isDisposed) setLive(now);
      });
    };
    load();
    // A hand edit of config.toml shows at once.
    const unlisten = events.settingsChanged.listen(load);
    return () => {
      isDisposed = true;
      void unlisten.then((stop) => stop());
    };
  }, []);

  const open = async (c: SavedConnectionDto) => {
    onClose();
    await connectSaved(c);
  };

  // Forget key: the next connection asks about the key the server offers, as for a
  // server Files hasn't met (the deliberate step after a changed key).
  const forget = async (c: SavedConnectionDto) => {
    const result = await commands.netForgetKey({
      host: c.host.trim().toLowerCase(),
      port: c.port ?? 22,
    });
    setError(
      result.status === "error"
        ? result.error.message
        : `Files forgot ${c.name}'s key. Connecting asks about the key it offers.`,
    );
  };

  const remove = async (c: SavedConnectionDto) => {
    const failure = await removeConnection(c.id);
    if (failure !== null) {
      setError(failure);
      return;
    }
    setSaved((list) => list.filter((s) => s.id !== c.id));
  };

  return (
    <dialog
      ref={dialogRef}
      className="palette connections-view"
      aria-labelledby="connections-label"
      onCancel={(e) => {
        e.preventDefault();
        onClose();
      }}
    >
      {live.length > 0 && (
        <ul className="connections-list" aria-label="Connected now">
          {live.map((c) => (
            <li key={c.server} className="connections-row connections-live">
              <span className="connections-kind">connected</span>
              <span className="connections-name">{c.server}</span>
              <button
                type="button"
                className="connect-button"
                aria-label={rowLabel("Disconnect", c.server)}
                onClick={() =>
                  void disconnect(c.server).then(() =>
                    setLive((now) => now.filter((l) => l.server !== c.server)),
                  )
                }
              >
                Disconnect
              </button>
            </li>
          ))}
        </ul>
      )}
      {problems.length > 0 && (
        <ul
          className="connections-problems"
          aria-label="Left out of config.toml"
        >
          {problems.map((p) => (
            <li key={p}>{p}</li>
          ))}
        </ul>
      )}
      {saved.length === 0 ? (
        <p className="palette-empty">
          No saved connections. Connect… (Ctrl+Shift+S) saves one with "Save and
          connect".
        </p>
      ) : (
        <ul className="connections-list" aria-label="Saved connections">
          {saved.map((c, i) => (
            <li key={c.id} className="connections-row">
              <span className="connections-kind">{c.kind}</span>
              <span className="connections-name">{c.name}</span>
              <span className="connect-saved-host">
                {c.user === "" ? c.host : `${c.user}@${c.host}`}
              </span>
              <button
                ref={i === 0 ? firstRef : undefined}
                type="button"
                className="connect-button connect-button-main"
                aria-label={rowLabel("Connect", c.name)}
                onClick={() => void open(c)}
              >
                Connect
              </button>
              {c.kind === "ssh" && (
                <button
                  type="button"
                  className="connect-button"
                  aria-label={rowLabel("Forget the key of", c.name)}
                  onClick={() => void forget(c)}
                >
                  Forget key
                </button>
              )}
              <button
                type="button"
                className="connect-button"
                aria-label={rowLabel("Remove", c.name)}
                onClick={() => void remove(c)}
              >
                Remove
              </button>
            </li>
          ))}
        </ul>
      )}
      <p className="palette-empty" role="alert">
        {error ?? ""}
      </p>
      <p className="palette-footer">
        <span id="connections-label">Connections</span>
        <span>Esc closes</span>
      </p>
    </dialog>
  );
}
