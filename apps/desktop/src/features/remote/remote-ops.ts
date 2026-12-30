// Remote panes behave like folders (review F8): F7, F8 and Del start jobs between a
// server and this PC, whose progress, questions and Cancel show on the job cards.
import { commands, type NetOpSpec_Deserialize } from "../../bindings";
import { startJobWith, whenJobEnds } from "../ops/jobs";

/** Starts a remote job; once it ends, `after` runs (a server folder reads again). */
export async function startRemoteJob(
  spec: NetOpSpec_Deserialize,
  onRefused: (message: string) => void,
  after: () => void,
): Promise<void> {
  const word =
    spec.kind === "delete" ? "Delete" : spec.mode === "move" ? "Move" : "Copy";
  const job = await startJobWith(
    word,
    (channel) => commands.netOpsStart({ spec }, channel),
    onRefused,
  );
  if (job === null) return;
  await whenJobEnds(job);
  after();
}
