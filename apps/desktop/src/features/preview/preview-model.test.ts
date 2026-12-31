import { expect, test } from "bun:test";
import { asksBeforeReading, nextShown, onlineOnlyNote } from "./preview-model";

test("an online-only file asks before its preview reads it (13A fix X4)", () => {
  // Reading an online-only OneDrive file downloads it: the person asks first.
  expect(asksBeforeReading({ cloud: "onlineOnly", isDir: false })).toBe(true);
  expect(asksBeforeReading({ cloud: "onThisPc", isDir: false })).toBe(false);
  expect(asksBeforeReading({ cloud: "alwaysKept", isDir: false })).toBe(false);
  expect(asksBeforeReading({ cloud: null, isDir: false })).toBe(false);
  expect(asksBeforeReading({ cloud: "onlineOnly", isDir: true })).toBe(false);
  expect(onlineOnlyNote(3 * 1024 * 1024)).toBe(
    "This file is online only; previewing downloads it (3.00 MB).",
  );
});

import {
  decodeText,
  mediaProblem,
  nextZoom,
  previewKind,
  TEXT_LIMIT,
  textNote,
  whyPictureFailed,
} from "./preview-model";

const MB = 1024 * 1024;

test("a picture that doesn't show gives Rust's reason when it has one", async () => {
  const answering = (status: number, body: string) =>
    (async () => new Response(body, { status })) as unknown as typeof fetch;
  // A locked PDF: Rust's 415 says why.
  expect(
    await whyPictureFailed(
      "http://files-file.localhost/t",
      "pdf",
      answering(415, "This PDF opens only with its password."),
    ),
  ).toBe("This PDF opens only with its password.");
  // No reason given: Files' words, for a PDF or a picture.
  expect(await whyPictureFailed("u", "pdf", answering(404, ""))).toBe(
    "This PDF's first page couldn't be shown.",
  );
  expect(await whyPictureFailed("u", "picture", answering(500, ""))).toBe(
    "This picture couldn't be shown.",
  );
  const offline = (async () => {
    throw new TypeError("Failed to fetch");
  }) as unknown as typeof fetch;
  expect(await whyPictureFailed("u", "picture", offline)).toBe(
    "This picture couldn't be shown.",
  );
});

test("text and pictures preview; other kinds say why not", () => {
  expect(previewKind("notes.txt", 2_000)).toBe("text");
  expect(previewKind("shot.PNG", 300_000)).toBe("picture");
  expect(previewKind("report.docx", 40_000)).toEqual({
    unsupported: "No preview for .docx files yet.",
  });
  // Text files often have no extension: Makefile, LICENSE. They're read to see.
  expect(previewKind("LICENSE", 1_000)).toBe("text");
});

test("a PDF previews as its first page", () => {
  expect(previewKind("manual.PDF", 40 * MB)).toBe("pdf");
});

/** A WebView2 that plays what Chromium plays: MP4 (H.264, AAC), WebM, MP3, WAV, FLAC. */
const chromium = (mime: string) =>
  ["video/mp4", "video/webm", "audio/mpeg", "audio/wav", "audio/flac"].includes(
    mime,
  )
    ? "maybe"
    : "";

test("a file still being written keeps playing as it grows (13A fix X24)", () => {
  const playing = { kind: "media", path: "C:\\rec.mp4", reload: 0, url: "a" };
  // Read again because it changed: the same file, not asked again, keeps its player.
  const grown = { ...playing, url: "b" };
  expect(nextShown(playing, grown)).toBe(playing);
  // "Show the previewed file again", another file, or another kind: the new one.
  const asked = { ...grown, reload: 1 };
  expect(nextShown(playing, asked)).toBe(asked);
  const other = { ...grown, path: "C:\\other.mp4" };
  expect(nextShown(playing, other)).toBe(other);
  const text = { kind: "text" };
  expect(nextShown<{ kind: string }>(playing, text)).toBe(text);
});

test("a .mov is tried as the MP4 it usually holds (13A fix X24)", () => {
  // WebView2 says "" for video/quicktime yet plays the H.264 a .mov usually holds; one
  // it can't decode fails as it loads and says so then.
  expect(chromium("video/quicktime")).toBe("");
  expect(mediaProblem("clip.mov", chromium)).toBeNull();
});

test("mp4 and mp3 play (B-27)", () => {
  expect(previewKind("recording.mp4", 900 * MB)).toBe("video");
  expect(previewKind("song.MP3", 8 * MB)).toBe("audio");
  expect(previewKind("voice.m4a", MB)).toBe("audio");
  expect(previewKind("clip.webm", MB)).toBe("video");
  // Whatever the size: the player reads parts as it plays.
  expect(previewKind("film.mp4", 40_000 * MB)).toBe("video");
  expect(mediaProblem("recording.mp4", chromium)).toBeNull();
  expect(mediaProblem("song.mp3", chromium)).toBeNull();
});

test("an unsupported codec explains", () => {
  expect(previewKind("film.mkv", MB)).toBe("video");
  expect(mediaProblem("film.mkv", chromium)).toBe(
    "WebView2 can't play .mkv files.",
  );
  expect(mediaProblem("talk.wma", chromium)).toBe(
    "WebView2 can't play .wma files.",
  );
});

test("a big text file shows its first 1 MB, and says so", () => {
  expect(previewKind("server.log", 5 * MB)).toBe("text");
  expect(TEXT_LIMIT).toBe(MB);
  expect(textNote(5 * MB)).toBe("Showing the first 1 MB of 5.00 MB.");
  expect(textNote(MB)).toBeNull();
});

test("text is read as UTF-8 or by its byte-order mark; bytes that aren't text say so", () => {
  const utf8 = new TextEncoder().encode("héllo");
  expect(decodeText(utf8)).toBe("héllo");
  expect(decodeText(new Uint8Array([0xef, 0xbb, 0xbf, 0x68, 0x69]))).toBe("hi");
  expect(decodeText(new Uint8Array([0xff, 0xfe, 0x68, 0x00, 0x69, 0x00]))).toBe(
    "hi",
  );
  expect(decodeText(new Uint8Array([0xfe, 0xff, 0x00, 0x68, 0x00, 0x69]))).toBe(
    "hi",
  );
  expect(decodeText(new Uint8Array([0x4d, 0x5a, 0x00, 0x00, 0x03]))).toBeNull();
});

test("zoom steps in and out from fit, and stops at the ends", () => {
  expect(nextZoom(null, "in", 0.5)).toBe(0.75);
  expect(nextZoom(null, "out", 0.5)).toBe(0.25);
  expect(nextZoom(1, "in", 1)).toBe(1.5);
  expect(nextZoom(8, "in", 1)).toBe(8);
  expect(nextZoom(0.1, "out", 1)).toBe(0.1);
});
