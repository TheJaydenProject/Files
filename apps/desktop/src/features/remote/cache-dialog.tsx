import { useEffect, useRef, useState } from "react";
import { commands, type NetCacheDto, type RemoteEditDto } from "../../bindings";
import { useModalDialog } from "../../components/use-modal-dialog";
import { formatSize } from "../../lib/format-size";
import { useNow } from "../../lib/use-now";
import "../palette/palette.css";
import "./remote.css";
import { deleteHere, listEdits, uploadAgain } from "./edit-actions";
import { discardQuestion, editStateWords, rowLabel } from "./edit-model";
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
      <EditedCopies />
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

/**
 * The remote edits' copies (DESIGN 8.5 `edits`): not cache, so Clear cache leaves them.
 * Upload again sends one; Delete here drops it, asking first when its changes haven't
 * gone up ("Its changes are lost").
 */
function EditedCopies() {
  const [edits, setEdits] = useState<RemoteEditDto[]>([]);
  const [asking, setAsking] = useState<string | null>(null);
  const [words, setWords] = useState("");

  useEffect(() => {
    let isDisposed = false;
    void listEdits().then((list) => {
      if (!isDisposed) setEdits(list);
    });
    return () => {
      isDisposed = true;
    };
  }, []);

  const reload = () => void listEdits().then(setEdits);
  const send = (edit: RemoteEditDto) =>
    void uploadAgain(edit).then((said) => {
      setWords(said);
      reload();
    });
  const drop = (edit: RemoteEditDto) =>
    void deleteHere(edit).then((problem) => {
      setAsking(null);
      setWords(problem ?? "");
      reload();
    });

  if (edits.length === 0) return null;
  return (
    <>
      <p className="question-title" id="edits-label">
        Edited copies
      </p>
      <ul className="connections-list" aria-labelledby="edits-label">
        {edits.map((edit) => {
          const key = `${edit.server}|${edit.path}`;
          const question = discardQuestion(edit.state);
          return (
            <li key={key} className="connections-row cache-row">
              <span className="connections-kind">edit</span>
              <span className="connections-name" title={edit.local}>
                {edit.path}
              </span>
              <span className="connect-saved-host">
                {editStateWords(edit.state, edit.tries)}
              </span>
              {edit.state !== "clean" && (
                <button
                  type="button"
                  className="connect-button"
                  aria-label={rowLabel("Upload again", edit.path)}
                  onClick={() => send(edit)}
                >
                  Upload again
                </button>
              )}
              {asking === key && (
                <span className="connect-saved-host" role="alert">
                  {question}
                </span>
              )}
              <button
                type="button"
                className="connect-button"
                aria-label={rowLabel("Delete here", edit.path)}
                onClick={() =>
                  question === null || asking === key
                    ? drop(edit)
                    : setAsking(key)
                }
              >
                Delete here
              </button>
              {asking === key && (
                <button
                  type="button"
                  className="connect-button"
                  aria-label={rowLabel("Keep", edit.path)}
                  onClick={() => setAsking(null)}
                >
                  Keep it
                </button>
              )}
            </li>
          );
        })}
      </ul>
      <p className="palette-empty" role="status">
        {words}
      </p>
    </>
  );
}
