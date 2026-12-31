import { type KeyboardEvent, useEffect, useRef, useState } from "react";
import { commands, type SavedConnectionDto } from "../../bindings";
import { useModalDialog } from "../../components/use-modal-dialog";
import "../archive/archive.css";
import "../palette/palette.css";
import "./remote.css";
import {
  connectRemote,
  connectSaved,
  connectTyped,
  listConnections,
  saveConnection,
} from "./net-actions";
import {
  asksUser,
  type ConnKind,
  checkConnectForm,
  connectAddress,
  connectButtonText,
  firstFieldLabel,
  firstFieldPlaceholder,
  LINK_RELAY_HELP,
  LINK_RELAY_PLACEHOLDER,
} from "./net-model";
import { signIn } from "./smb-actions";
import { serverOf, shareLine } from "./smb-model";

/** The kinds the dialog offers. */
const KINDS: readonly { kind: ConnKind; label: string }[] = [
  { kind: "ssh", label: "SSH" },
  { kind: "webdav", label: "WebDAV" },
  { kind: "smb", label: "SMB" },
  { kind: "link", label: "Link PC" },
];

interface ConnectDialogProps {
  onClose(): void;
  /** The kind it opens at (Link for "Add a remote PC…"), and the Id typed in. */
  startKind?: ConnKind;
  startHost?: string;
}

/**
 * Connect… (DESIGN Part II net.dialog, Ctrl+Shift+S): a saved connection picked above, or
 * one typed in; the first field is "Host" for SSH and "Address" for WebDAV and SMB.
 * Connect opens it in the pane; "Save and connect" keeps it in config.toml first, under a
 * name no other connection has.
 */
export function ConnectDialog({
  onClose,
  startKind,
  startHost,
}: ConnectDialogProps) {
  const dialogRef = useRef<HTMLDialogElement>(null);
  const hostRef = useRef<HTMLInputElement>(null);
  const [kind, setKind] = useState<ConnKind>(startKind ?? "ssh");
  const [host, setHost] = useState(startHost ?? "");
  // Link's relay (link.relay), changed here when it is changed before Open.
  const [relay, setRelay] = useState<string | null>(null);
  const [relayWas, setRelayWas] = useState("");
  const [user, setUser] = useState("");
  const [port, setPort] = useState("");
  const [name, setName] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [saved, setSaved] = useState<SavedConnectionDto[]>([]);
  const [isBusy, setIsBusy] = useState(false);
  const [shares, setShares] = useState<{
    server: string;
    names: string[];
  } | null>(null);
  useModalDialog(dialogRef, hostRef);

  useEffect(() => {
    let isDisposed = false;
    void listConnections().then((list) => {
      if (!isDisposed) setSaved(list.connections);
    });
    void commands.settingsGet().then((result) => {
      if (isDisposed || result.status !== "ok") return;
      setRelay(result.data.config.link.relay);
      setRelayWas(result.data.config.link.relay);
    });
    return () => {
      isDisposed = true;
    };
  }, []);

  /** A Link PC: the relay as typed is kept, then its window opens. */
  const openLink = async (target: string) => {
    if (relay !== null && relay.trim() !== relayWas) {
      const kept = await commands.settingsSet({
        key: "link.relay",
        value: { kind: "str", value: relay.trim() },
      });
      if (kept.status === "error") return kept.error.message;
    }
    const opened = await commands.linkOpen({ target });
    return opened.status === "error" ? opened.error.message : null;
  };

  const portNumber = port.trim() === "" ? null : Number(port.trim());

  const go = async (save: boolean) => {
    if (isBusy) return;
    const problem = checkConnectForm({ kind, host, user, name }, saved, save);
    if (problem !== null) {
      setError(problem);
      return;
    }
    if (
      portNumber !== null &&
      (!Number.isInteger(portNumber) || portNumber < 1 || portNumber > 65535)
    ) {
      setError("A port is a number from 1 to 65535.");
      return;
    }
    setIsBusy(true);
    const target = {
      kind,
      host,
      user: asksUser(kind) ? user : "",
      port: portNumber,
    };
    const failure = save
      ? await saveConnection({ ...target, name: name.trim() })
      : null;
    if (failure !== null) {
      setIsBusy(false);
      setError(failure);
      return;
    }
    if (kind === "link") {
      const refused = await openLink(host.trim());
      setIsBusy(false);
      if (refused !== null) {
        setError(refused);
        return;
      }
      onClose();
      return;
    }
    // A server without a share: its shares, to pick from here.
    const address = connectAddress(target);
    if (kind === "smb" && shareLine(address) === "") {
      const server = serverOf(address) ?? host.trim();
      const listed = await commands.smbShares({ server });
      setIsBusy(false);
      if (listed.status === "ok") {
        setShares({ server, names: listed.data });
        if (listed.data.length === 0) setError(`${server} shares no folders.`);
        return;
      }
      if (listed.error.code === "needs_answer") {
        onClose();
        signIn(`\\\\${server}`);
        return;
      }
      setError(listed.error.message);
      return;
    }
    onClose();
    await connectTyped(target);
  };

  const openShare = async (server: string, share: string) => {
    onClose();
    await connectRemote(`\\\\${server}\\${share}`);
  };

  const pick = async (connection: SavedConnectionDto) => {
    if (connection.kind === "link") {
      const refused = await openLink(connection.host);
      if (refused !== null) {
        setError(refused);
        return;
      }
      onClose();
      return;
    }
    onClose();
    await connectSaved(connection);
  };

  const onKeyDown = (e: KeyboardEvent<HTMLDialogElement>) => {
    if (e.key !== "Enter" || e.nativeEvent.isComposing) return;
    // Enter on a saved connection's button opens that one.
    if (e.target instanceof HTMLButtonElement) return;
    e.preventDefault();
    void go(false);
  };

  const edit = (change: () => void) => {
    change();
    setError(null);
    setShares(null);
  };

  const shown = saved.filter((c) => c.kind === kind);

  return (
    <dialog
      ref={dialogRef}
      className="palette connect-dialog"
      aria-labelledby="connect-label"
      onKeyDown={onKeyDown}
      onCancel={(e) => {
        e.preventDefault();
        onClose();
      }}
      onClick={(e) => {
        if (e.target === dialogRef.current) onClose();
      }}
    >
      <fieldset className="archive-choices">
        <legend>Kind</legend>
        {KINDS.map((k) => (
          <label key={k.kind} className="archive-choice">
            <input
              type="radio"
              className="archive-radio"
              name="connect-kind"
              checked={kind === k.kind}
              onChange={() => edit(() => setKind(k.kind))}
            />
            {k.label}
          </label>
        ))}
      </fieldset>
      {shown.length > 0 && (
        <ul className="connect-saved" aria-label="Saved connections">
          {shown.map((c) => (
            <li key={c.id}>
              <button
                type="button"
                className="connect-saved-item"
                onClick={() => void pick(c)}
              >
                <span>{c.name}</span>
                <span className="connect-saved-host">
                  {c.user === "" ? c.host : `${c.user}@${c.host}`}
                </span>
              </button>
            </li>
          ))}
        </ul>
      )}
      <div className="connect-fields">
        <label className="connect-field">
          <span>{firstFieldLabel(kind)}</span>
          <input
            ref={hostRef}
            className="connect-input"
            placeholder={firstFieldPlaceholder(kind)}
            value={host}
            onChange={(e) => edit(() => setHost(e.target.value))}
            spellCheck={false}
            autoComplete="off"
            aria-describedby="connect-problem"
            aria-invalid={error !== null}
          />
        </label>
        {asksUser(kind) && (
          <label className="connect-field">
            <span>User</span>
            <input
              className="connect-input"
              placeholder={
                kind === "smb" ? "Windows asks if needed" : "your name there"
              }
              value={user}
              onChange={(e) => edit(() => setUser(e.target.value))}
              spellCheck={false}
              autoComplete="off"
            />
          </label>
        )}
        {kind === "link" && relay !== null && (
          <label className="connect-field">
            <span>Relay</span>
            <input
              className="connect-input"
              placeholder={LINK_RELAY_PLACEHOLDER}
              value={relay}
              onChange={(e) => edit(() => setRelay(e.target.value))}
              spellCheck={false}
              autoComplete="off"
              aria-describedby="connect-relay-help"
            />
            <span id="connect-relay-help" className="connect-help">
              {LINK_RELAY_HELP}
            </span>
          </label>
        )}
        {kind === "ssh" && (
          <label className="connect-field connect-field-short">
            <span>Port</span>
            <input
              className="connect-input"
              inputMode="numeric"
              placeholder="22"
              value={port}
              onChange={(e) => edit(() => setPort(e.target.value))}
              spellCheck={false}
              autoComplete="off"
            />
          </label>
        )}
        <label className="connect-field">
          <span>Name</span>
          <input
            className="connect-input"
            placeholder="to save it"
            value={name}
            onChange={(e) => edit(() => setName(e.target.value))}
            spellCheck={false}
            autoComplete="off"
          />
        </label>
      </div>
      {shares !== null && shares.names.length > 0 && (
        <ul className="connect-saved" aria-label={`Shares on ${shares.server}`}>
          {shares.names.map((share) => (
            <li key={share}>
              <button
                type="button"
                className="connect-saved-item"
                onClick={() => void openShare(shares.server, share)}
              >
                <span>{share}</span>
                <span className="connect-saved-host">
                  {`\\\\${shares.server}\\${share}`}
                </span>
              </button>
            </li>
          ))}
        </ul>
      )}
      <p id="connect-problem" className="palette-empty" role="alert">
        {error ?? ""}
      </p>
      <div className="connect-buttons">
        <button
          type="button"
          className="connect-button"
          disabled={isBusy}
          onClick={() => void go(true)}
        >
          {connectButtonText(kind, true)}
        </button>
        <button
          type="button"
          className="connect-button connect-button-main"
          disabled={isBusy}
          onClick={() => void go(false)}
        >
          {connectButtonText(kind, false)}
        </button>
      </div>
      <p className="palette-footer">
        <span id="connect-label">
          {kind === "link"
            ? "Open another PC (Link)"
            : "Connect to a remote place"}
        </span>
        <span>
          {kind === "link" ? "Enter opens" : "Enter connects"}, Esc closes
        </span>
      </p>
    </dialog>
  );
}
