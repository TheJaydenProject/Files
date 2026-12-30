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
}

/** The paginated or fixed-layout renderer inside the view. */
export interface Renderer extends HTMLElement {
  setStyles?(css: string | [string, string]): void;
  getContents(): { doc: Document; index: number }[];
}

export declare class View extends HTMLElement {
  book: FoliateBook;
  renderer: Renderer;
  isFixedLayout: boolean;
  lastLocation: RelocateDetail | null;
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
