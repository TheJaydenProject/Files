// Files' own types for the parts of mobi.js it calls.
import type { FoliateBook, SliceableFile } from "./book";

export declare function isMOBI(file: SliceableFile): Promise<boolean>;

export declare class MOBI {
  constructor(options: {
    unzlib: (data: Uint8Array) => Promise<Uint8Array> | Uint8Array;
  });
  open(file: SliceableFile): Promise<FoliateBook>;
}
