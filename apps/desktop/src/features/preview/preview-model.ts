// What the preview panel shows (DESIGN Part II: text or picture; other kinds say why
// not), how much of a text file it reads, and how its zoom steps.
import type { CloudBadge } from "../../bindings";
import { formatSize } from "../../lib/format-size";

/** The most of a text file the panel reads (DESIGN: text up to 1 MB shown). */
export const TEXT_LIMIT = 1024 * 1024;
/** The biggest picture shown: the protocol serves no bigger whole file. */
const PICTURE_LIMIT = 256 * 1024 * 1024;

const TEXT = new Set(
  (
    "txt text log md markdown rst adoc json jsonl ndjson json5 xml xaml csproj props " +
    "targets yaml yml toml ini cfg conf config properties env csv tsv js mjs cjs jsx " +
    "ts mts cts tsx css scss sass less html htm xhtml vue svelte astro rs py pyw pyi c " +
    "h cc cpp cxx hpp hh cs fs fsx vb java kt kts scala groovy gradle go rb php pl pm r " +
    "lua swift m mm dart ex exs erl hs ml clj sh bash zsh fish ps1 psm1 psd1 bat cmd " +
    "sql graphql gql proto cmake mk make dockerfile gitignore gitattributes editorconfig " +
    "lock diff patch srt vtt nfo tex bib reg inf url"
  ).split(" "),
);
const PICTURES = new Set(
  "png jpg jpeg jfif gif webp bmp ico svg avif".split(" "),
);

/** Video and sound by extension, as the protocol types them (B-27). */
const VIDEO = new Set("mp4 m4v webm ogv mov mkv avi wmv".split(" "));
const AUDIO = new Set("mp3 m4a aac wav ogg oga opus flac weba wma".split(" "));

/** The type each plays as, for canPlayType; a kind with none here can't play. */
const MEDIA_TYPES: Readonly<Record<string, string>> = {
  mp4: "video/mp4",
  m4v: "video/mp4",
  webm: "video/webm",
  ogv: "video/ogg",
  // WebView2 says "" for video/quicktime, yet plays the H.264 a .mov usually holds; one
  // it can't decode fails as it loads and says so then (13A fix X24).
  mov: "video/mp4",
  mkv: "video/x-matroska",
  mp3: "audio/mpeg",
  m4a: "audio/mp4",
  aac: "audio/aac",
  wav: "audio/wav",
  ogg: "audio/ogg",
  oga: "audio/ogg",
  opus: "audio/ogg",
  flac: "audio/flac",
  weba: "audio/webm",
};

export type PreviewKind =
  "text" | "picture" | "pdf" | "video" | "audio" | { unsupported: string };

/**
 * Why a picture's URL didn't show: Rust's own reason when its answer gives one (a PDF
 * that needs its password, or is damaged), else Files' words for the kind (final review
 * A-M5: a locked PDF said "This picture couldn't be shown").
 */
export async function whyPictureFailed(
  url: string,
  kind: "picture" | "pdf",
  fetcher: typeof fetch = fetch,
): Promise<string> {
  const fallback =
    kind === "pdf"
      ? "This PDF's first page couldn't be shown."
      : "This picture couldn't be shown.";
  try {
    const answer = await fetcher(url);
    if (answer.ok) return fallback;
    const reason = (await answer.text()).trim();
    return reason === "" ? fallback : reason;
  } catch {
    return fallback;
  }
}

/** The extension, lower case, without the dot; "" for none (a leading dot isn't one). */
function extensionOf(name: string): string {
  const dot = name.lastIndexOf(".");
  return dot > 0 ? name.slice(dot + 1).toLowerCase() : "";
}

/**
 * How a file previews. A name with no extension (Makefile, LICENSE, .gitignore) is
 * read as text, and says so if its bytes aren't.
 */
export function previewKind(name: string, sizeBytes: number): PreviewKind {
  const extension = extensionOf(name);
  if (extension === "" || TEXT.has(extension)) return "text";
  if (PICTURES.has(extension)) {
    return sizeBytes > PICTURE_LIMIT
      ? { unsupported: "Pictures over 256 MB aren't previewed." }
      : "picture";
  }
  // Its first page, drawn by Windows: only that page is read, whatever the size.
  if (extension === "pdf") return "pdf";
  // Played as it's read, a part at a time, whatever the size (B-27).
  if (VIDEO.has(extension)) return "video";
  if (AUDIO.has(extension)) return "audio";
  return { unsupported: `No preview for .${extension} files yet.` };
}

/**
 * Why the WebView can't play `name`; null when it can. `canPlayType` is
 * HTMLMediaElement's: "" for no, "maybe" or "probably" for yes. A kind with no type the
 * WebView knows (.wma) can't play.
 */
export function mediaProblem(
  name: string,
  canPlayType: (mime: string) => string,
): string | null {
  const extension = extensionOf(name);
  const mime = MEDIA_TYPES[extension];
  if (mime !== undefined && canPlayType(mime) !== "") return null;
  return `WebView2 can't play .${extension} files.`;
}

/**
 * What the panel shows next: a player already playing the file stays, unless "Show the
 * previewed file again" asked (its `reload` count rose). A file still being written
 * changes on every write, and a new address each time restarted the player (13A fix
 * X24).
 */
export function nextShown<T extends { kind: string }>(prev: T, next: T): T {
  const playing = prev as { kind: string; path?: string; reload?: number };
  const read = next as { kind: string; path?: string; reload?: number };
  const isSamePlayer =
    playing.kind === "media" &&
    read.kind === "media" &&
    playing.path === read.path &&
    playing.reload === read.reload;
  return isSamePlayer ? prev : next;
}

/**
 * Whether the preview asks before reading the file: reading an online-only cloud file
 * downloads it, so resting the cursor on one must not (13A fix X4).
 */
export function asksBeforeReading(target: {
  cloud: CloudBadge | null | undefined;
  isDir: boolean;
}): boolean {
  return target.cloud === "onlineOnly" && !target.isDir;
}

/** Said in place of an online-only file's preview, above the button that reads it. */
export function onlineOnlyNote(sizeBytes: number): string {
  return `This file is online only; previewing downloads it (${formatSize(sizeBytes, 1024)}).`;
}

/** Said under a text file bigger than what the panel reads. */
export function textNote(sizeBytes: number): string | null {
  return sizeBytes > TEXT_LIMIT
    ? `Showing the first 1 MB of ${formatSize(sizeBytes, 1024)}.`
    : null;
}

/** How far into a file a NUL byte means it isn't text. */
const SNIFF = 8000;

/**
 * A file's first bytes as text: by its byte-order mark (UTF-8, UTF-16 either way),
 * else UTF-8; null when they hold a NUL byte, as programs and pictures do.
 */
export function decodeText(bytes: Uint8Array): string | null {
  const [a, b, c] = bytes;
  if (a === 0xef && b === 0xbb && c === 0xbf) {
    return new TextDecoder("utf-8").decode(bytes.subarray(3));
  }
  if (a === 0xff && b === 0xfe) {
    return new TextDecoder("utf-16le").decode(bytes.subarray(2));
  }
  if (a === 0xfe && b === 0xff) {
    // Swapped to little-endian, which every decoder reads.
    const swapped = new Uint8Array(bytes.length - 2 - (bytes.length % 2));
    for (let i = 0; i < swapped.length; i += 2) {
      swapped[i] = bytes[i + 3] ?? 0;
      swapped[i + 1] = bytes[i + 2] ?? 0;
    }
    return new TextDecoder("utf-16le").decode(swapped);
  }
  if (bytes.subarray(0, SNIFF).includes(0)) return null;
  return new TextDecoder("utf-8").decode(bytes);
}

/** The zoom steps, as fractions of the picture's own size. */
const ZOOMS = [0.1, 0.25, 0.5, 0.75, 1, 1.5, 2, 3, 4, 6, 8];

/**
 * The zoom after Zoom in or out: the next step past the zoom now, which is `fitted`
 * (the fraction Fit shows the picture at) while it fits; it stays at either end.
 */
export function nextZoom(
  zoom: number | null,
  way: "in" | "out",
  fitted: number,
): number {
  const now = zoom ?? fitted;
  const next =
    way === "in"
      ? ZOOMS.find((step) => step > now)
      : [...ZOOMS].reverse().find((step) => step < now);
  return next ?? now;
}
