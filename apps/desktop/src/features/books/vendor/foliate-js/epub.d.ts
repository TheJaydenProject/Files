// Files' own types for the parts of epub.js it calls.
import type { FoliateBook } from "./book";

export declare class EPUB {
  constructor(loader: {
    loadText(name: string): Promise<string | null>;
    loadBlob(name: string, type?: string): Promise<Blob | null>;
    getSize(name: string): number;
  });
  init(): Promise<FoliateBook>;
}
