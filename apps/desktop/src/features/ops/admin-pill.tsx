import { useNow } from "../../lib/use-now";
import { activePane } from "../panes/active-pane";
import { adminPillText, toggleAdmin, useAdminUntil } from "./admin-mode";

/**
 * The Admin pill (DESIGN Part II "Toolbars", slot 950): shown while admin mode is on, with
 * the time it has left; a click turns it off, as Ctrl+Shift+A does.
 */
export function AdminPill() {
  const until = useAdminUntil();
  return until === null ? null : <Countdown until={until} />;
}

/** Ticks each second, but only while admin mode is on. */
function Countdown({ until }: { until: number }) {
  const now = useNow(1000);
  const text = adminPillText(until, now);
  return (
    <button
      type="button"
      className="toolbar-pill"
      title="Click or Ctrl+Shift+A to turn off"
      aria-label={`${text}: admin mode is on. Click to turn it off.`}
      aria-keyshortcuts="Control+Shift+A"
      tabIndex={-1}
      // The list keeps the keyboard focus, as with the other toolbar buttons.
      onMouseDown={(e) => e.preventDefault()}
      onClick={() =>
        void toggleAdmin().then((problem) => {
          if (problem !== null) activePane()?.notice(problem);
        })
      }
    >
      {text}
    </button>
  );
}
