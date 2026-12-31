import { JobCards } from "../ops/job-cards";
import { PoppedNote } from "./notes-view";

/**
 * The running jobs' cards, then the newest note, at the window's corner. Its own
 * component so the test reads the same markup the window shows against what a preview
 * handler steps aside for (13A second round, Y3).
 */
export function WindowCorner() {
  return (
    <div className="window-corner">
      <JobCards />
      <PoppedNote />
    </div>
  );
}
