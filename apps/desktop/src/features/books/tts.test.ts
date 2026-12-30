import { describe, expect, test } from "bun:test";
import {
  type BlockSource,
  ReadAloud,
  type SpeechEngine,
  ssmlText,
  type Utterance,
} from "./tts";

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
});
