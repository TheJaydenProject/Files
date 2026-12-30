import { useEffect, useRef, useState } from "react";
import { commands, type NetCacheDto } from "../../bindings";
import { useModalDialog } from "../../components/use-modal-dialog";
import { formatSize } from "../../lib/format-size";
import { useNow } from "../../lib/use-now";
import "../palette/palette.css";
import "./remote.css";
import { cacheReport } from "./net-model";

interface CacheDialogProps {
  onClose(): void;
}

/**
 * Cache… (DESIGN Part II net.cache): the cached copies of remote files, newest use
 * first, each server's share ("at most X each"), and the last cleanup ("Last …, removed
 * … (size). Next …", or "Not run yet."). Clean up cache runs one now; Clear cache forgets
 * everything. Remote edits are never here: their copies hold your changes.
 */
export function CacheDialog({ onClose }: CacheDialogProps) {
  const dialogRef = useRef<HTMLDialogElement>(null);
  const firstRef = useRef<HTMLButtonElement>(null);
  const [cache, setCache] = useState<NetCacheDto | null>(null);
  const now = useNow(15_000);
  useModalDialog(dialogRef, firstRef);

  useEffect(() => {
    let isDisposed = false;
    void commands.netCacheList().then((result) => {
      if (!isDisposed && result.status === "ok") setCache(result.data);
    });
    return () => {
      isDisposed = true;
    };
  }, []);

  const cleanUp = () =>
    void commands.netCacheCleanup().then((result) => {
      if (result.status === "ok") setCache(result.data);
    });
  const clearAll = () =>
    void commands
      .netCacheClear({ address: "", scope: "all" })
      .then(() => commands.netCacheList())
      .then((result) => {
        if (result.status === "ok") setCache(result.data);
      });

  return (
    <dialog
      ref={dialogRef}
      className="palette connections-view"
      aria-labelledby="cache-label"
      onCancel={(e) => {
        e.preventDefault();
        onClose();
      }}
    >
      <p className="question-title" id="cache-label">
        Cache
        {cache !== null && (
          <span className="cache-each">
            {" "}
            · at most {formatSize(cache.maxEach, 1024)} each
          </span>
        )}
      </p>
      <p className="palette-empty">
        {cache === null ? "" : cacheReport(cache.last ?? null, now)}
      </p>
      {cache !== null && cache.files.length === 0 ? (
        <p className="palette-empty">No remote files are cached.</p>
      ) : (
        <ul className="connections-list" aria-label="Cached files">
          {(cache?.files ?? []).map((f) => (
            <li
              key={`${f.server}|${f.path}`}
              className="connections-row cache-row"
            >
              <span className="connections-kind">open file</span>
              <span className="connections-name" title={f.path}>
                {f.path}
              </span>
              <span className="connect-saved-host">{f.server}</span>
              <span className="connect-saved-host">
                {formatSize(f.size, 1024)}
              </span>
            </li>
          ))}
        </ul>
      )}
      <div className="connect-buttons">
        <button type="button" className="connect-button" onClick={clearAll}>
          Clear cache
        </button>
        <button
          ref={firstRef}
          type="button"
          className="connect-button connect-button-main"
          onClick={cleanUp}
        >
          Clean up cache
        </button>
      </div>
      <p className="palette-footer">
        <span>Cached copies of remote files; safe to clear at any time</span>
        <span>Esc closes</span>
      </p>
    </dialog>
  );
}
