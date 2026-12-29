import type { Algo, ReadWhich } from "../bindings";
import { registerCommand } from "./registry";

/** What the checksum commands ask of the window. */
export interface ChecksumControls {
  /** The active tab's columns; null without a pane. */
  columns(): readonly string[] | null;
  /** The pane shows a folder on this PC's own drives. */
  showsLocalFolder(): boolean;
  /** A row is under the cursor. */
  hasRow(): boolean;
  /** A checksum job this window started is running. */
  isReading(): boolean;
  /** Reads `algos`: the checksum columns shown, each file read once for all of them. */
  read(which: ReadWhich, algos: readonly Algo[]): void;
  stop(): void;
  /** Copies one checksum of what is chosen, or (null) all six. */
  copy(algo: Algo | null): void;
  findDuplicates(): void;
}

/** Part II's checksum columns, in its order, with the titles people write them by. */
const ALGOS: readonly [Algo, string][] = [
  ["sha256", "SHA-256"],
  ["md5", "MD5"],
  ["sha1", "SHA-1"],
  ["crc32", "CRC32"],
  ["blake3", "BLAKE3"],
  ["sha512", "SHA-512"],
];

/**
 * Checksums (DESIGN FR-9, Part II's checksum columns) and Find duplicates (B-16).
 * Reading starts on demand (`checksums.first`) once a checksum column is shown, and
 * stops on `checksums.stop`; the row menu copies a shown column's checksum, or all six.
 */
export function registerChecksumCommands(controls: ChecksumControls): void {
  const shownAlgos = () =>
    ALGOS.map(([algo]) => algo).filter(
      (algo) => controls.columns()?.includes(algo) ?? false,
    );
  const hasChecksumColumn = () => shownAlgos().length > 0;
  const reading = (group: string, order: number) => [
    { area: "header" as const, group, order },
    { area: "pane" as const, group, order: 700 + order },
  ];
  registerCommand({
    id: "checksums.first",
    on: "tab",
    areas: ["main"],
    title: "Read the checksums",
    menus: reading("checksums", 60),
    when: hasChecksumColumn,
    run: () => controls.read("notRead", shownAlgos()),
  });
  registerCommand({
    id: "checksums.check",
    on: "tab",
    areas: ["main"],
    title: "Check the files against their checksums",
    menus: reading("checksums", 61),
    when: hasChecksumColumn,
    run: () => controls.read("kept", shownAlgos()),
  });
  registerCommand({
    id: "checksums.stop",
    on: "window",
    areas: ["main"],
    title: "Stop reading the checksums",
    menus: reading("checksums", 62),
    when: () => controls.isReading(),
    run: () => controls.stop(),
  });
  ALGOS.forEach(([algo, title], i) => {
    registerCommand({
      id: `checksums.copy.${algo}`,
      on: "tab",
      areas: ["main"],
      title: `Copy ${title}`,
      menus: [{ area: "row", group: "checksums", order: 60 + i }],
      when: () => controls.columns()?.includes(algo) ?? false,
      enabled: () => controls.hasRow(),
      run: () => controls.copy(algo),
    });
  });
  registerCommand({
    id: "checksums.copy",
    on: "tab",
    areas: ["main"],
    title: "Copy the checksums",
    menus: [{ area: "row", group: "checksums", order: 66 }],
    when: () => controls.showsLocalFolder(),
    enabled: () => controls.hasRow(),
    run: () => controls.copy(null),
  });
  registerCommand({
    id: "index.duplicates",
    on: "tab",
    areas: ["main"],
    title: "Find duplicates…",
    menus: [
      { area: "main", group: "sizes", order: 60 },
      { area: "pane", group: "sizes", order: 760 },
    ],
    when: () => controls.showsLocalFolder(),
    run: () => controls.findDuplicates(),
  });
}
