import { useEffect, useState } from "react";
import { commands, type Inspection_Serialize } from "../../bindings";
import { inspectorRows } from "./inspector-model";

/**
 * The inspector (Alt+I, Part II "Text editor"): what the file's first 1 MB looks like:
 * its format, encoding guesses, frequent words, PGP armor, and protobuf when
 * `[editor] protobuf_descriptors` names descriptors. Read again after each save.
 */
export function Inspector(props: {
  path: string | null;
  savedAt: unknown;
  hasDescriptors: boolean;
  onClose: () => void;
}) {
  const { path, savedAt, hasDescriptors, onClose } = props;
  const [found, setFound] = useState<Inspection_Serialize | null>(null);
  const [problem, setProblem] = useState<string | null>(null);

  useEffect(() => {
    void savedAt;
    setFound(null);
    setProblem(null);
    if (path === null) return;
    let isCurrent = true;
    void commands.editorInspect({ path }).then((result) => {
      if (!isCurrent) return;
      if (result.status === "error") setProblem(result.error.message);
      else setFound(result.data);
    });
    return () => {
      isCurrent = false;
    };
  }, [path, savedAt]);

  return (
    <aside className="editor-inspector" aria-label="Inspector" tabIndex={-1}>
      <div className="editor-inspector-head">
        <span className="editor-folder-title">INSPECTOR</span>
        <button
          type="button"
          className="editor-icon"
          aria-label="Close the inspector (Alt+I)"
          title="Close the inspector (Alt+I)"
          onClick={onClose}
        >
          ×
        </button>
      </div>
      {path === null ? (
        <p className="editor-inspector-note">
          Save the text first: the inspector reads the file.
        </p>
      ) : problem !== null ? (
        <p className="editor-inspector-note" role="alert">
          {problem}
        </p>
      ) : found === null ? (
        <p className="editor-inspector-note">Reading…</p>
      ) : (
        <>
          <p className="editor-inspector-note">
            The file's first 1 MB, as saved.
          </p>
          <dl className="editor-inspector-rows">
            {inspectorRows(found, hasDescriptors).map((row) => (
              <div key={row.label}>
                <dt>{row.label}</dt>
                <dd>
                  {row.label === "Protobuf" && found.protobuf !== null ? (
                    <pre>{row.value}</pre>
                  ) : (
                    row.value
                  )}
                </dd>
              </div>
            ))}
          </dl>
          {found.problems.length > 0 && (
            <ul className="editor-inspector-problems" role="alert">
              {found.problems.map((text) => (
                <li key={text}>{text}</li>
              ))}
            </ul>
          )}
        </>
      )}
    </aside>
  );
}
