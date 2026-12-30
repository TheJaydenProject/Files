// Read aloud (DESIGN FR-13): foliate-js's TTS module splits the chapter into blocks of
// SSML with a mark before each word; a voice says each block, and the word being said is
// shown, which turns the page when it's on the next one. At a chapter's end the reader
// goes on to the next. The voice is an engine: Windows' through speechSynthesis in the
// app, a silent fake in the tests.
import type { View } from "./vendor/foliate-js/view.js";

/** One block to say, and what to do as it's said. */
export interface Utterance {
  text: string;
  lang?: string;
  /** A word starts at this index of `text`. */
  onBoundary(charIndex: number): void;
  onEnd(): void;
  /** The voice failed, with speechSynthesis's error code ("interrupted" after a stop). */
  onError(code: string): void;
}

/** The most a voice takes in one utterance: Chromium's limit. */
export const VOICE_MAX = 32767;

export interface SpeechEngine {
  speak(utterance: Utterance): void;
  stop(): void;
}

/** A chapter's blocks as foliate-js's TTS gives them, as SSML. */
export interface BlockSource {
  /** The first block from where the reader is; undefined when there's none. */
  first(): string | undefined;
  next(): string | undefined;
  /** Shows the word with this mark (foliate-js scrolls or turns to it). */
  setMark(name: string): void;
}

const ENTITIES: Record<string, string> = {
  amp: "&",
  lt: "<",
  gt: ">",
  quot: '"',
  apos: "'",
};

function unescapeXml(text: string): string {
  return text.replace(
    /&(#x[0-9a-f]+|#\d+|[a-z]+);/gi,
    (whole, name: string) => {
      if (name.startsWith("#x") || name.startsWith("#X")) {
        return String.fromCodePoint(Number.parseInt(name.slice(2), 16));
      }
      if (name.startsWith("#")) {
        return String.fromCodePoint(Number.parseInt(name.slice(1), 10));
      }
      return ENTITIES[name.toLowerCase()] ?? whole;
    },
  );
}

/**
 * A block's plain text, as a voice says it, and where each word's mark falls in it.
 * The SSML is foliate-js's, written by XMLSerializer: tags and escaped text only.
 */
export function ssmlText(ssml: string): {
  text: string;
  marks: [number, string][];
} {
  let text = "";
  const marks: [number, string][] = [];
  for (const [part] of ssml.matchAll(/<[^>]*>|[^<]+/g)) {
    if (!part.startsWith("<")) {
      text += unescapeXml(part);
      continue;
    }
    const mark = /^<mark\b[^>]*\bname="([^"]*)"/.exec(part);
    if (mark !== null) marks.push([text.length, unescapeXml(mark[1] ?? "")]);
    else if (/^<break\b/.test(part)) text += " ";
  }
  return { text, marks };
}

/** The mark of the word starting at or before `charIndex`. */
function markAt(marks: readonly [number, string][], charIndex: number) {
  let found: string | null = null;
  for (const [at, name] of marks) {
    if (at > charIndex) break;
    found = name;
  }
  return found;
}

/** A part of a block short enough for the voice, its marks counted from its start. */
interface Part {
  text: string;
  marks: [number, string][];
}

/**
 * A block's text in parts of at most `max` characters, each ending between words where
 * it can; a part's marks start with the word it starts in (final review B-10: a chapter
 * that is one big element passed Chromium's limit, and the voice stopped silently).
 */
function partsOf(
  text: string,
  marks: readonly [number, string][],
  max: number,
): Part[] {
  const parts: Part[] = [];
  let start = 0;
  while (start < text.length) {
    let end = Math.min(text.length, start + max);
    if (end < text.length) {
      const space = text.lastIndexOf(" ", end - 1);
      if (space >= start) end = space + 1;
    }
    const inside = marks
      .filter(([at]) => at >= start && at < end)
      .map(([at, name]): [number, string] => [at - start, name]);
    const before = markAt(marks, start);
    if (before !== null && inside[0]?.[0] !== 0) inside.unshift([0, before]);
    parts.push({ text: text.slice(start, end), marks: inside });
    start = end;
  }
  return parts;
}

/** Reads the book aloud from where the reader is, chapter after chapter. */
export class ReadAloud {
  #engine: SpeechEngine;
  #sourceOf: () => Promise<BlockSource>;
  #nextChapter: () => Promise<boolean>;
  #source: BlockSource | null = null;
  /** Counts each start and stop, so an old utterance's end can't carry on reading. */
  #run = 0;
  isReading = false;
  lang: string | undefined;
  /** Told when reading stops by itself, at the book's end. */
  onEnd: (() => void) | null = null;
  /** Told why, when the voice fails and reading stops. */
  onFailed: ((why: string) => void) | null = null;

  /**
   * `sourceOf` gives the blocks of the chapter shown now; `nextChapter` turns to the
   * next chapter's first page, false at the book's end.
   */
  constructor(
    engine: SpeechEngine,
    sourceOf: () => Promise<BlockSource>,
    nextChapter: () => Promise<boolean>,
  ) {
    this.#engine = engine;
    this.#sourceOf = sourceOf;
    this.#nextChapter = nextChapter;
  }

  async start(): Promise<void> {
    this.stop();
    const run = ++this.#run;
    this.isReading = true;
    this.#source = await this.#sourceOf();
    if (run !== this.#run) return;
    await this.#say(run, this.#source.first());
  }

  stop(): void {
    this.#run += 1;
    if (this.isReading) this.#engine.stop();
    this.isReading = false;
    this.#source = null;
  }

  async #say(run: number, block: string | undefined): Promise<void> {
    if (run !== this.#run) return;
    if (block === undefined) {
      await this.#chapterDone(run);
      return;
    }
    const { text, marks } = ssmlText(block);
    this.#sayParts(run, this.#source, partsOf(text, marks, VOICE_MAX), 0);
  }

  /** Says a block's parts from `at` on, then the next block. */
  #sayParts(
    run: number,
    source: BlockSource | null,
    parts: readonly Part[],
    at: number,
  ): void {
    const part = parts[at];
    if (part === undefined) {
      void this.#say(run, source?.next());
      return;
    }
    this.#engine.speak({
      text: part.text,
      lang: this.lang,
      onBoundary: (charIndex) => {
        const mark = markAt(part.marks, charIndex);
        if (run === this.#run && mark !== null) source?.setMark(mark);
      },
      onEnd: () => {
        if (run === this.#run) this.#sayParts(run, source, parts, at + 1);
      },
      onError: (code) => {
        // A stop's own "interrupted" or "canceled" comes after its run has ended.
        if (run !== this.#run) return;
        this.stop();
        this.onFailed?.(`Reading aloud stopped: the voice failed (${code}).`);
      },
    });
  }

  async #chapterDone(run: number): Promise<void> {
    const moved = await this.#nextChapter();
    if (run !== this.#run) return;
    if (!moved) {
      this.isReading = false;
      this.#source = null;
      this.onEnd?.();
      return;
    }
    this.#source = await this.#sourceOf();
    if (run !== this.#run) return;
    await this.#say(run, this.#source.first());
  }
}

/**
 * The blocks of the chapter the view shows, from foliate-js's TTS: from the page shown,
 * or the chapter's start. A sentence is shown as it's read.
 */
export async function chapterBlocks(
  view: View,
  fromShown: boolean,
): Promise<BlockSource> {
  await view.initTTS("sentence");
  const tts = view.tts;
  const range = fromShown ? view.lastLocation?.range : undefined;
  if (tts === null) {
    return { first: () => undefined, next: () => undefined, setMark: () => {} };
  }
  return {
    first: () => (range === undefined ? tts.start() : tts.from(range)),
    next: () => tts.next(),
    setMark: (mark) => tts.setMark(mark),
  };
}

/** Turns to the next chapter's first page; false when there's none. */
export async function nextChapter(view: View): Promise<boolean> {
  const before = view.renderer.getContents()[0]?.index;
  await view.renderer.nextSection?.();
  const after = view.renderer.getContents()[0]?.index;
  return after !== undefined && after !== before;
}

/** Windows' own voices, through the browser's speechSynthesis. */
export function windowsVoice(): SpeechEngine {
  return {
    speak: (utterance) => {
      const spoken = new SpeechSynthesisUtterance(utterance.text);
      if (utterance.lang !== undefined) spoken.lang = utterance.lang;
      spoken.onboundary = (e) => utterance.onBoundary(e.charIndex);
      spoken.onend = () => utterance.onEnd();
      spoken.onerror = (e) => utterance.onError(e.error);
      speechSynthesis.speak(spoken);
    },
    stop: () => speechSynthesis.cancel(),
  };
}
