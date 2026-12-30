// Files' own types for the parts of view.js (the <foliate-view> element) it calls.
import type { FoliateBook, TocItem } from "./book";

/** Where the reader is: the detail of the element's "relocate" event. */
export interface RelocateDetail {
  /** How far through the book, 0 to 1. */
  fraction: number;
  section?: { current: number; total: number };
  location?: { current: number; next: number; total: number };
  tocItem?: TocItem | null;
  pageItem?: { label?: string } | null;
  cfi: string;
  /** What's shown, in the chapter's document. */
  range?: Range;
}

/** foliate-js's read-aloud module over one chapter: its blocks as SSML. */
export interface Tts {
  doc: Document;
  start(): string | undefined;
  next(paused?: boolean): string | undefined;
  from(range: Range): string | undefined;
  setMark(mark: string): void;
}

/** The paginated or fixed-layout renderer inside the view. */
export interface Renderer extends HTMLElement {
  setStyles?(css: string | [string, string]): void;
  getContents(): { doc: Document; index: number }[];
  nextSection?(): Promise<void>;
}

export declare class View extends HTMLElement {
  book: FoliateBook;
  renderer: Renderer;
  isFixedLayout: boolean;
  /** Undefined until the first page shows. */
  lastLocation?: RelocateDetail | null;
  language: { canonical?: string };
  tts: Tts | null;
  initTTS(
    granularity?: "word" | "sentence",
    highlight?: (range: Range) => void,
  ): Promise<void>;
  history: {
    back(): void;
    forward(): void;
    readonly canGoBack: boolean;
    readonly canGoForward: boolean;
  };
  open(book: FoliateBook): Promise<void>;
  close(): void;
  init(options: {
    lastLocation?: string | null;
    showTextStart?: boolean;
  }): Promise<void>;
  goTo(target: string | number): Promise<unknown>;
  goToFraction(fraction: number): Promise<void>;
  prev(distance?: number): Promise<void>;
  next(distance?: number): Promise<void>;
  goLeft(): Promise<void>;
  goRight(): Promise<void>;
}
