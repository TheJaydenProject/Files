// Files' own types for comic-book.js.
import type { FoliateBook } from "./book";

export declare function makeComicBook(
  loader: {
    entries: { filename: string }[];
    loadBlob(name: string, type?: string): Promise<Blob | null>;
    getSize(name: string): number;
  },
  file: { name: string },
): FoliateBook;
