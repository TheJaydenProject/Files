import { useEffect, useRef, useState } from "react";
import {
  commands,
  type JobId,
  type JobProgress_Serialize as JobProgress,
} from "../../bindings";
import { cancelJob, useJobs, wordOf } from "./jobs";
import {
  jobCard,
  jobCardButtons,
  jobEndText,
  jobsStartedText,
} from "./ops-model";
import "./ops.css";

const BUTTON_LABELS = {
  pause: "Pause",
  goOn: "Go on",
  cancel: "Cancel job",
} as const;

function press(button: keyof typeof BUTTON_LABELS, job: JobId): void {
  if (button === "pause") void commands.opsPause({ job });
  else if (button === "goOn") void commands.opsResume({ job });
  else cancelJob(job);
}

/**
 * The live job cards (DESIGN Part II `ops.details`), one for each job not yet ended:
 * where it is, how far, the item it's on, the items it lists, Go on for a job paused
 * (a full disk) and Cancel job. A screen reader hears each job start here; its end
 * speaks through the notes.
 */
export function JobCards() {
  const jobs = useJobs();
  const active = [...jobs.values()].filter((p) => jobEndText(p, "") === null);
  const heard = useRef<ReadonlySet<JobId>>(new Set());
  const [started, setStarted] = useState("");
  const ids = active.map((p) => p.job).join(" ");
  useEffect(() => {
    const now = ids === "" ? [] : ids.split(" ").map(Number);
    const said = jobsStartedText(heard.current, now, wordOf);
    heard.current = new Set(now);
    if (said !== null) setStarted(said);
  }, [ids]);
  return (
    <>
      <p className="name-map-hidden" role="status">
        {started}
      </p>
      {active.length > 0 && (
        <section className="job-cards" aria-label="Jobs">
          {active.map((progress) => (
            <JobCard
              key={progress.job}
              progress={progress}
              // A prop, not read inside: the compiler keeps a card while its props stay.
              word={wordOf(progress.job)}
            />
          ))}
        </section>
      )}
    </>
  );
}

function JobCard({ progress, word }: { progress: JobProgress; word: string }) {
  const card = jobCard(progress);
  return (
    <article className="job-card" aria-label={`${word}: ${card.state}`}>
      <p className="job-card-title">
        <strong>{word}</strong> {card.state}
      </p>
      {card.counts !== null && <p className="job-card-line">{card.counts}</p>}
      {progress.current !== null && (
        <p className="job-card-line job-card-current">{progress.current}</p>
      )}
      {progress.listed.length > 0 && (
        <details className="job-card-items">
          <summary>Items</summary>
          <ul>
            {progress.listed.map((name, at) => (
              // biome-ignore lint/suspicious/noArrayIndexKey: the list never changes order, and two sources may share a name.
              <li key={`${at}:${name}`}>{name}</li>
            ))}
          </ul>
          {card.more !== null && <p className="job-card-line">{card.more}</p>}
        </details>
      )}
      <div className="job-card-buttons">
        {jobCardButtons(progress, word).map((button) => (
          <button
            key={button}
            type="button"
            className="button"
            onClick={() => press(button, progress.job)}
          >
            {BUTTON_LABELS[button]}
          </button>
        ))}
      </div>{" "}
    </article>
  );
}
