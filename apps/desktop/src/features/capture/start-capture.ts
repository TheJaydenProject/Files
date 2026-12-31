import type { CaptureStartKind } from "../../bindings";

/** What starting a capture needs; the app passes Files' own. */
export interface StartDeps {
  start(
    kind: CaptureStartKind,
  ): Promise<
    | { status: "ok"; data: null }
    | { status: "error"; error: { code: string; message: string } }
  >;
  /** A yes-or-no question; true for yes. */
  ask(message: string): Promise<boolean>;
  notify(message: string): void;
}

/** The pick each "last region again" falls back to. */
const PICK_INSTEAD: Partial<Record<CaptureStartKind, CaptureStartKind>> = {
  lastRegion: "region",
  recordLastRegionMp4: "recordMp4",
  recordLastRegionGif: "recordGif",
};

/**
 * Starts a capture. When the monitors changed and the last region isn't wholly on one
 * any more, Rust asks back (B-35): yes picks a new region the same way; no does nothing.
 */
export async function startCapture(
  kind: CaptureStartKind,
  deps: StartDeps,
): Promise<void> {
  const result = await deps.start(kind);
  if (result.status === "ok") return;
  const instead = PICK_INSTEAD[kind];
  if (result.error.code !== "needsAnswer" || instead === undefined) {
    deps.notify(result.error.message);
    return;
  }
  if (!(await deps.ask(result.error.message))) return;
  const picked = await deps.start(instead);
  if (picked.status === "error") deps.notify(picked.error.message);
}
