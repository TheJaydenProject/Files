import { Fragment, useEffect, useRef, useState } from "react";
import {
  commands,
  type Items_Deserialize,
  type PropertiesDto_Serialize as PropertiesDto,
} from "../../bindings";
import { useModalDialog } from "../../components/use-modal-dialog";
import { activePane } from "../panes/active-pane";
import { propertiesRows, propertiesTitle } from "./ops-model";
import "./ops.css";

type Shown =
  | { kind: "counting"; items: Items_Deserialize }
  | { kind: "counted"; items: Items_Deserialize; properties: PropertiesDto }
  | { kind: "failed"; items: Items_Deserialize | null; message: string };

/**
 * Properties (DESIGN Part II `shell.props`): where the selection is, its size, what its
 * folders hold and one item's dates, "Counting…" until Rust has walked it, with the
 * walk's caps said plainly; Windows' own sheet is a button away.
 */
export function PropertiesDialog({ onClose }: { onClose(): void }) {
  const dialogRef = useRef<HTMLDialogElement>(null);
  const closeRef = useRef<HTMLButtonElement>(null);
  const [shown, setShown] = useState<Shown | null>(null);
  useModalDialog(dialogRef, closeRef);

  useEffect(() => {
    let isCurrent = true;
    void (async () => {
      const pane = activePane();
      if (pane === null) return;
      // What Rust counts is the selection as it stands after every change made so far.
      await pane.whenSelected();
      const items = pane.chosenItems();
      if (!isCurrent) return;
      if (items === null) {
        setShown({
          kind: "failed",
          items: null,
          message: "Nothing is selected.",
        });
        return;
      }
      setShown({ kind: "counting", items });
      const result = await commands.propertiesGet({ items });
      if (!isCurrent) return;
      setShown(
        result.status === "ok"
          ? { kind: "counted", items, properties: result.data }
          : { kind: "failed", items, message: result.error.message },
      );
    })();
    return () => {
      isCurrent = false;
    };
  }, []);

  const properties = shown?.kind === "counted" ? shown.properties : null;
  const items = shown?.items ?? null;
  return (
    <dialog
      ref={dialogRef}
      className="job-question properties"
      aria-labelledby="properties-title"
      // The dialog is modal: the window's own keys wait for it.
      onKeyDown={(e) => e.stopPropagation()}
      onCancel={(e) => {
        e.preventDefault();
        onClose();
      }}
    >
      <h2 id="properties-title" className="job-question-title">
        {properties === null ? "Properties" : propertiesTitle(properties)}
      </h2>
      {shown?.kind === "failed" && (
        <p className="job-question-message">{shown.message}</p>
      )}
      {(shown === null || shown.kind === "counting") && (
        <p className="job-question-message">Counting…</p>
      )}
      {properties !== null && (
        <dl className="job-question-sides properties-rows">
          {propertiesRows(properties).map(([label, value]) => (
            <Fragment key={label}>
              <dt>{label}</dt>
              <dd>
                {value}
                {label === "Address" && (
                  <button
                    type="button"
                    className="button properties-copy"
                    onClick={() =>
                      void commands.clipboardCopyPaths({
                        items: { kind: "paths", paths: [value] },
                      })
                    }
                  >
                    Copy
                  </button>
                )}
              </dd>
            </Fragment>
          ))}
        </dl>
      )}
      {properties?.stopped && (
        <p className="job-question-message">{properties.stopped}</p>
      )}
      <div className="job-question-buttons">
        <button
          type="button"
          className="button"
          disabled={items === null}
          onClick={() => {
            if (items !== null) void commands.propertiesWindows({ items });
          }}
        >
          Windows properties
        </button>
        <button
          ref={closeRef}
          type="button"
          className="button"
          data-default
          aria-keyshortcuts="Escape"
          onClick={onClose}
        >
          Close
        </button>
      </div>
    </dialog>
  );
}
