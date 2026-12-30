import { useEffect, useState } from "react";
import { commands, type NetPlaceState } from "../../bindings";
import { useNow } from "../../lib/use-now";
import "./remote.css";
import { checkNow, connectRemote } from "./net-actions";
import { cacheAge } from "./net-model";

interface RemoteBarProps {
  address: string;
  /** The listing's version: the chips are asked again as it changes. */
  version: number;
  /** The read finished, which keeps the listing in the cache without changing it. */
  isDone: boolean;
  /** Reads the pane's folder again. */
  onRefresh(): void;
}

/**
 * A remote pane's chips (Part II "Remote folders"), right to left: the cache-age chip
 * ("Cached 3 days ago"), Check now, "No recycle bin" and the connection chip (● ssh, its
 * dot green while connected). A cold pane also offers Connect: Files connects only when
 * asked.
 */
export function RemoteBar({
  address,
  version,
  isDone,
  onRefresh,
}: RemoteBarProps) {
  const [state, setState] = useState<NetPlaceState | null>(null);
  const now = useNow();
  useEffect(() => {
    let isDisposed = false;
    // The version and the read's end are what change after a read: the chips follow.
    void version;
    void isDone;
    void commands.netPlaceState({ address }).then((result) => {
      if (!isDisposed && result.status === "ok") setState(result.data);
    });
    return () => {
      isDisposed = true;
    };
  }, [address, version, isDone]);
  if (state === null || state.kind === null) return null;

  const check = () => {
    // A cold pane's Check now connects first: the person asked.
    if (!state.connected) {
      void connectRemote(address);
      return;
    }
    void checkNow(address).then(onRefresh);
  };

  return (
    <div className="remote-bar">
      <span
        className="remote-chip remote-connection"
        data-live={state.connected}
        title={state.connected ? "Connected" : "Not connected"}
      >
        <span className="remote-dot" aria-hidden="true">
          ●
        </span>{" "}
        {state.kind}
        <span className="visually-hidden">
          {state.connected ? ", connected" : ", not connected"}
        </span>
      </span>
      <span className="remote-chip">No recycle bin</span>
      {!state.connected && (
        <button
          type="button"
          className="remote-button remote-button-main"
          onClick={() => void connectRemote(address)}
        >
          Connect
        </button>
      )}
      <button type="button" className="remote-button" onClick={check}>
        Check now
      </button>
      {state.cachedMs != null && (
        <span className="remote-chip">{cacheAge(state.cachedMs, now)}</span>
      )}
    </div>
  );
}
