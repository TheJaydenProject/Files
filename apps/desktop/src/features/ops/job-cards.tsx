import {
  commands,
  type JobProgress_Serialize as JobProgress,
} from "../../bindings";
import { cancelJob, useJobs, wordOf } from "./jobs";
import { jobCard, jobEndText } from "./ops-model";
import "./ops.css";

/**
 * The live job cards (DESIGN Part II `ops.details`), one for each job not yet ended:
 * where it is, how far, the item it's on, the items it lists, Go on for a job paused
 * (a full disk) and Cancel job.
 */
export function JobCards() {
  const jobs = useJobs();
  const active = [...jobs.values()].filter((p) => jobEndText(p, "") === null);
  if (active.length === 0) return null;
  return (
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
        {progress.state === "paused" && (
          <button
            type="button"
            className="button"
            onClick={() => void commands.opsResume({ job: progress.job })}
          >
            Go on
          </button>
        )}
        <button
          type="button"
          className="button"
          onClick={() => cancelJob(progress.job)}
        >
          Cancel job
        </button>
      </div>
    </article>
  );
}
