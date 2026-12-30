import { describe, expect, test } from "bun:test";
import {
  type BlockSource,
  chapterBlocks,
  nextChapter,
  ReadAloud,
  type SpeechEngine,
  ssmlText,
  type Utterance,
  VOICE_MAX,
} from "./tts";
import type { View } from "./vendor/foliate-js/view.js";

const ssml = (body: string) =>
  `<speak xmlns="http://www.w3.org/2001/10/synthesis" xml:lang="en">${body}</speak>`;

/** A voice that says nothing: the test raises its word and end events itself. */
class FakeVoice implements SpeechEngine {
  spoken: string[] = [];
  stops = 0;
  #now: Utterance | null = null;
  speak(utterance: Utterance): void {
    this.spoken.push(utterance.text);
    this.#now = utterance;
  }
  stop(): void {
    this.stops += 1;
    this.#now = null;
  }
  /** What it's saying now. */
  get current(): Utterance | null {
    return this.#now;
  }
  boundary(charIndex: number): void {
    this.#now?.onBoundary(charIndex);
  }
  /** The utterance ends; what it starts next is awaited. */
  async end(): Promise<void> {
    const now = this.#now;
    this.#now = null;
    now?.onEnd();
    await Bun.sleep(0);
  }
  /** The voice fails with this code, as speechSynthesis's error event gives it. */
  fail(code: string): void {
    const now = this.#now;
    this.#now = null;
    now?.onError(code);
  }
}

/** A chapter's blocks, read one after another. */
function blocksOf(blocks: string[]): () => Promise<BlockSource> {
  let at = -1;
  return async () => ({
    first: () => blocks[++at],
    next: () => blocks[++at],
    setMark: () => {},
  });
}

describe("reading aloud", () => {
  test("a block's words are found by where they start", () => {
    expect(
      ssmlText(
        ssml(
          `<mark name="0"/>One <mark name="1"/>two &amp; <emphasis><mark name="2"/>three</emphasis>.<break/>`,
        ),
      ),
    ).toEqual({
      text: "One two & three. ",
      marks: [
        [0, "0"],
        [4, "1"],
        [10, "2"],
      ],
    });
  });

  test("reading_advances_to_next_page_at_page_end", async () => {
    // Two chapters as foliate-js gives their blocks: two in the first, one in the second.
    const chapters = [
      [
        ssml(`<mark name="0"/>One <mark name="1"/>two.`),
        ssml(`<mark name="0"/>Three.`),
      ],
      [ssml(`<mark name="0"/>Four.`)],
    ];
    let chapter = 0;
    const marked: string[] = [];
    const sourceOf = async (): Promise<BlockSource> => {
      const blocks = chapters[chapter] ?? [];
      let at = -1;
      const here = chapter;
      return {
        first: () => blocks[++at],
        next: () => blocks[++at],
        setMark: (name) => marked.push(`${here}:${name}`),
      };
    };
    const turned: number[] = [];
    const nextChapter = async () => {
      if (chapter + 1 >= chapters.length) return false;
      chapter += 1;
      turned.push(chapter);
      return true;
    };
    const voice = new FakeVoice();
    const reading = new ReadAloud(voice, sourceOf, nextChapter);
    let ended = 0;
    reading.onEnd = () => {
      ended += 1;
    };
    await reading.start();
    expect(reading.isReading).toBe(true);
    expect(voice.spoken).toEqual(["One two."]);
    // Each word spoken is shown: foliate-js turns the page when it's on the next one.
    voice.boundary(0);
    voice.boundary(4);
    expect(marked).toEqual(["0:0", "0:1"]);
    await voice.end();
    expect(voice.spoken.at(-1)).toBe("Three.");
    // The chapter's last block read: the next page, the next chapter's, is read on.
    await voice.end();
    expect(turned).toEqual([1]);
    expect(voice.spoken.at(-1)).toBe("Four.");
    voice.boundary(0);
    expect(marked.at(-1)).toBe("1:0");
    // The book's end: reading stops by itself, and says so.
    expect(ended).toBe(0);
    await voice.end();
    expect(reading.isReading).toBe(false);
    expect(ended).toBe(1);
    expect(voice.spoken).toHaveLength(3);
  });

  test("stopping stops the voice, and an end it reports after is ignored", async () => {
    const voice = new FakeVoice();
    const blocks = [ssml("One."), ssml("Two.")];
    let at = -1;
    const reading = new ReadAloud(
      voice,
      async () => ({
        first: () => blocks[++at],
        next: () => blocks[++at],
        setMark: () => {},
      }),
      async () => false,
    );
    await reading.start();
    reading.stop();
    expect(voice.stops).toBe(1);
    expect(reading.isReading).toBe(false);
    await voice.end();
    expect(voice.spoken).toEqual(["One."]);
  });

  test("a voice that fails stops the reading and says why", async () => {
    const voice = new FakeVoice();
    const reading = new ReadAloud(
      voice,
      blocksOf([ssml("One."), ssml("Two.")]),
      async () => false,
    );
    const failures: string[] = [];
    reading.onFailed = (why) => failures.push(why);
    await reading.start();
    voice.fail("synthesis-failed");
    expect(reading.isReading).toBe(false);
    expect(failures).toEqual([
      "Reading aloud stopped: the voice failed (synthesis-failed).",
    ]);
    expect(voice.spoken).toEqual(["One."]);
    // Stopping makes the voice report "interrupted": that's no failure.
    await reading.start();
    const said = voice.current;
    reading.stop();
    said?.onError("interrupted");
    expect(failures).toHaveLength(1);
  });

  test("a block longer than a voice takes is said in parts, its words still shown", async () => {
    const words = 9000;
    const body = Array.from(
      { length: words },
      (_, i) => `<mark name="${i}"/>word${i % 10} `,
    ).join("");
    const marked: string[] = [];
    const voice = new FakeVoice();
    const reading = new ReadAloud(
      voice,
      async () => {
        let at = -1;
        const blocks = [ssml(body)];
        return {
          first: () => blocks[++at],
          next: () => blocks[++at],
          setMark: (name) => marked.push(name),
        };
      },
      async () => false,
    );
    await reading.start();
    const [first = ""] = voice.spoken;
    expect(first.length).toBeLessThanOrEqual(VOICE_MAX);
    // Each part ends between words.
    expect(first.endsWith(" ")).toBe(true);
    voice.boundary(0);
    await voice.end();
    const second = voice.spoken[1] ?? "";
    expect(second.length).toBeGreaterThan(0);
    // The second part's first word is the word after the first part's last.
    voice.boundary(0);
    const firstWords = first.trim().split(" ").length;
    expect(marked).toEqual(["0", String(firstWords)]);
    await voice.end();
    expect(voice.spoken.join("")).toBe(ssmlText(ssml(body)).text);
    expect(reading.isReading).toBe(false);
  });

  test("a chapter's blocks start from the page shown, or from its start", async () => {
    const calls: string[] = [];
    const tts = {
      start: () => {
        calls.push("start");
        return "from the start";
      },
      from: (range: unknown) => {
        calls.push(`from ${String(range)}`);
        return "from the page";
      },
      next: () => "next",
      setMark: (mark: string) => calls.push(`mark ${mark}`),
    };
    const view = {
      initTTS: async (granularity: string) => {
        calls.push(`init ${granularity}`);
      },
      tts,
      lastLocation: { range: "the page's range" },
    } as unknown as View;
    const shown = await chapterBlocks(view, true);
    expect(shown.first()).toBe("from the page");
    const fromStart = await chapterBlocks(view, false);
    expect(fromStart.first()).toBe("from the start");
    expect(fromStart.next()).toBe("next");
    shown.setMark("3");
    expect(calls).toEqual([
      "init sentence",
      "from the page's range",
      "init sentence",
      "start",
      "mark 3",
    ]);
    // A view whose speech couldn't start has nothing to read.
    const silent = await chapterBlocks(
      {
        initTTS: async () => {},
        tts: null,
        lastLocation: null,
      } as unknown as View,
      true,
    );
    expect(silent.first()).toBeUndefined();
  });

  test("the next chapter is turned to, and the book's end says so", async () => {
    let index = 0;
    const view = {
      renderer: {
        getContents: () => [{ index }],
        nextSection: async () => {
          if (index < 2) index += 1;
        },
      },
    } as unknown as View;
    expect(await nextChapter(view)).toBe(true);
    expect(await nextChapter(view)).toBe(true);
    expect(index).toBe(2);
    expect(await nextChapter(view)).toBe(false);
  });
});
