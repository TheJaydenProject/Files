// The questions a remote place asks (DESIGN Part II net.dialog, which doubles as the
// question queue): each waits its turn; the dialog opens for the first and closes after
// the last is answered.
import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";
import { useSyncExternalStore } from "react";
import {
  commands,
  events,
  type NetAnswerDto,
  type NetQuestionDto,
} from "../../bindings";

export interface NetAsk {
  id: number;
  question: NetQuestionDto;
}

let asks: NetAsk[] = [];
/**
 * Questions that stopped waiting, so one fetched after its end isn't shown (review G30).
 * SIMPLIFICATION: never emptied; one number per question asked this run, and Rust never
 * gives an id twice.
 */
const ended = new Set<number>();
const listeners = new Set<() => void>();

function changed(): void {
  for (const listener of listeners) listener();
}

/** A question from a connect, or a remote edit's upload, joins the queue, once: a
 * loading window both fetches what waits and hears it told. */
export function pushQuestion(ask: NetAsk): void {
  if (ended.has(ask.id) || asks.some((a) => a.id === ask.id)) return;
  asks = [...asks, ask];
  changed();
}

/** The question shown now; null when none waits. */
export function currentQuestion(): NetAsk | null {
  return asks[0] ?? null;
}

export function useCurrentQuestion(): NetAsk | null {
  return useSyncExternalStore((listener) => {
    listeners.add(listener);
    return () => {
      listeners.delete(listener);
    };
  }, currentQuestion);
}

/**
 * Where a question's focus starts: the answer a stray Enter or a held key can't hurt
 * with. An upload clash starts on Download theirs and compare (never Overwrite theirs), a
 * new host key on Cancel (never Accept), a question with fields in its first field.
 */
export function safeFocus(
  question: NetQuestionDto,
): "downloadTheirsAndCompare" | "cancel" | "field" {
  if (question.kind === "uploadClash") return "downloadTheirsAndCompare";
  if (question.kind === "hostKey") return "cancel";
  return "field";
}

/** Whether Enter answers with the dialog's default: only from a field of a question
 * that asks for text; on a button, Enter does what that button says. */
export function enterSubmits(press: {
  onButton: boolean;
  asksText: boolean;
}): boolean {
  return !press.onButton && press.asksText;
}

/** Takes question `id` out of the queue, answered or not, for good. */
export function dropQuestion(id: number): void {
  ended.add(id);
  asks = asks.filter((a) => a.id !== id);
  changed();
}

/** Where a window hears of questions: Tauri's events and the pending list in the app,
 * fakes in tests. Each listen resolves once it hears. */
export interface QuestionSource {
  listenAsked(heard: (ask: NetAsk) => void): Promise<unknown>;
  listenEnded(heard: (id: number) => void): Promise<unknown>;
  /** The questions waiting now; null when they couldn't be fetched. */
  pending(): Promise<NetAsk[] | null>;
}

/**
 * Hears questions, then fetches what waits (review G30): fetched first, a question told
 * before the listeners were in place would be missed. One fetched after it ended stays
 * out, since its end was heard first.
 */
export async function startQuestions(source: QuestionSource): Promise<void> {
  await Promise.all([
    source.listenAsked(pushQuestion),
    source.listenEnded(dropQuestion),
  ]);
  for (const ask of (await source.pending()) ?? []) pushQuestion(ask);
}

let isListening = false;

/**
 * Questions this window asked, and the edit watch's, join the queue; one answered in
 * another window, or no longer waited for, leaves it. What waits already (a window
 * loading, or loading again) is fetched. Once per window.
 */
export function listenToQuestions(): void {
  if (isListening) return;
  isListening = true;
  void startQuestions({
    // Through this window: another window's questions never arrive here.
    listenAsked: (heard) =>
      events
        .netQuestionEvent(getCurrentWebviewWindow())
        .listen((e) => heard(e.payload)),
    listenEnded: (heard) =>
      events.netQuestionClosed.listen((e) => heard(e.payload.id)),
    pending: async () => {
      const result = await commands.netPendingQuestions();
      return result.status === "ok" ? result.data : null;
    },
  });
}

/** Answers question `id` and shows the next. */
export function answerQuestion(id: number, answer: NetAnswerDto): void {
  dropQuestion(id);
  void commands.netAnswer({ id, answer });
}

export function resetQuestionsForTests(): void {
  asks = [];
  ended.clear();
  changed();
}

export function waitingIdsForTests(): number[] {
  return asks.map((a) => a.id);
}

/** A file's own name from its full path. */
function fileName(path: string): string {
  return path.split(/[\\/]/).pop() ?? path;
}

/** The dialog's words for a question, and whether it asks for typed text. */
export function questionWords(q: NetQuestionDto): {
  title: string;
  detail: string;
  asksText: boolean;
} {
  switch (q.kind) {
    case "hostKey":
      return {
        title: `${q.port === 22 ? q.host : `${q.host}:${q.port}`} is a server Files hasn't met before`,
        detail: `Its ${q.keyType} key's fingerprint is ${q.fingerprint}. Accept it only if it matches the server's own.`,
        asksText: false,
      };
    case "password":
      return {
        title: `Password for ${q.user} on ${q.host}`,
        detail: q.wrong ? "Wrong password. Try again." : "",
        asksText: true,
      };
    case "passphrase":
      return {
        title: `Passphrase for ${fileName(q.keyFile)}`,
        detail: q.wrong ? "Wrong passphrase. Try again." : "",
        asksText: true,
      };
    case "prompts":
      return {
        title: q.name === "" ? `${q.host} asks` : q.name,
        detail: q.instructions,
        asksText: true,
      };
    case "uploadClash":
      return {
        title: `${q.name} changed on the server while you edited it`,
        detail: "Overwrite theirs, keep both, or download theirs and compare.",
        asksText: false,
      };
  }
}
