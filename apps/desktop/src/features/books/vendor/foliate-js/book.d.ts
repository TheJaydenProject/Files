// Files' own types for the books foliate-js makes (its "book" interface).

export interface TocItem {
  label: string;
  href: string;
  subitems?: TocItem[] | null;
}

export interface BookSection {
  id: unknown;
  size?: number;
  linear?: string;
  load?(): Promise<string>;
  createDocument?(): Promise<Document>;
}

export interface FoliateBook {
  metadata?: {
    title?: string | Record<string, string>;
    author?: unknown;
    language?: string | string[];
  };
  sections: BookSection[];
  toc?: TocItem[];
  dir?: string;
  rendition?: { layout?: string };
  /** The loader's events: EPUB and KF8 books only. */
  transformTarget?: EventTarget;
  destroy?(): void;
}

/** What a book is read from in parts: a `File`, or Files' own range reader. */
export interface SliceableFile {
  size: number;
  slice(start?: number, end?: number): { arrayBuffer(): Promise<ArrayBuffer> };
}
