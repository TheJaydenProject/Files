// The Link window's video (DESIGN 7.9): the host's H.264 access units (Annex B) decoded
// by WebCodecs and painted on a canvas as they come, with the decoder's own numbers for
// the delay details.

/** Where each NAL unit's header byte is, after a 3- or 4-byte start code. */
function nalStarts(au: Uint8Array): number[] {
  const starts: number[] = [];
  for (let at = 0; at + 3 < au.length; at++) {
    if (au[at] === 0 && au[at + 1] === 0 && au[at + 2] === 1) {
      starts.push(at + 3);
      at += 2;
    }
  }
  return starts;
}

/** The NAL unit types in an access unit, in order (7 SPS, 8 PPS, 5 IDR, 1 slice). */
export function nalTypes(au: Uint8Array): number[] {
  return nalStarts(au).map((at) => (au[at] ?? 0) & 0x1f);
}

const hex = (value: number) => value.toString(16).padStart(2, "0");

/** The codec string WebCodecs takes, from the SPS's profile, constraints and level
 * (`avc1.PPCCLL`); null when the access unit carries no SPS. */
export function codecOf(au: Uint8Array): string | null {
  for (const at of nalStarts(au)) {
    if (((au[at] ?? 0) & 0x1f) === 7 && at + 3 < au.length) {
      return `avc1.${hex(au[at + 1] ?? 0)}${hex(au[at + 2] ?? 0)}${hex(au[at + 3] ?? 0)}`;
    }
  }
  return null;
}

/** Base64 (as the Link events carry access units) back to bytes. */
export function base64ToBytes(text: string): Uint8Array {
  const binary = atob(text);
  const bytes = new Uint8Array(binary.length);
  for (let i = 0; i < binary.length; i++) bytes[i] = binary.charCodeAt(i);
  return bytes;
}

/** The largest picture painted: 8K. A host claiming more gets no canvas that size. */
const MOST_PIXELS = { width: 7680, height: 4320 };

/** Whether a picture `width` by `height` is painted. */
export function fitsCanvas(width: number, height: number): boolean {
  return width <= MOST_PIXELS.width && height <= MOST_PIXELS.height;
}

/** Units waiting for the decoder before video waits for the next key frame. */
export const MOST_WAITING = 30;

/**
 * Whether the next unit goes to the decoder, given how many wait there and whether video
 * is already waiting for a key frame: a decoder that far behind drops units, rather than
 * hold more and more of them, until it catches up and a key frame comes (K12).
 */
export function keepsUnit(
  waiting: number,
  keyframe: boolean,
  isDropping: boolean,
): { keep: boolean; isDropping: boolean } {
  if (waiting > MOST_WAITING) return { keep: false, isDropping: true };
  if (isDropping && !keyframe) return { keep: false, isDropping: true };
  return { keep: true, isDropping: false };
}

/** Decodes the host's stream into `canvas`. Until a key frame comes (and with it the
 * SPS that names the codec), access units wait for nothing: they are dropped. */
export class StreamDecoder {
  private decoder: VideoDecoder | null = null;
  private isDropping = false;
  /** Units taken (decoded or dropped) since the last stats: Files counts what it sent
   * against them, so video never piles up on the way to a window that falls behind. */
  private handled = 0;
  /** When each frame went to the decoder, by its timestamp. */
  private readonly sent = new Map<number, number>();
  private shown = 0;
  private decodeMs = 0;
  private readonly canvas: HTMLCanvasElement;
  private readonly onTrouble: (message: string) => void;
  private readonly onSize: (width: number, height: number) => void;

  constructor(
    canvas: HTMLCanvasElement,
    onTrouble: (message: string) => void,
    onSize: (width: number, height: number) => void,
  ) {
    this.canvas = canvas;
    this.onTrouble = onTrouble;
    this.onSize = onSize;
  }

  push(au: Uint8Array, keyframe: boolean, ts: number): void {
    this.handled += 1;
    if (this.decoder === null || this.decoder.state === "closed") {
      const codec = keyframe ? codecOf(au) : null;
      if (codec === null) return;
      this.decoder = new VideoDecoder({
        output: (frame) => this.paint(frame),
        error: (e) => {
          this.onTrouble(`The picture couldn't be decoded: ${e.message}`);
          this.decoder = null;
        },
      });
      this.decoder.configure({ codec, optimizeForLatency: true });
    }
    const next = keepsUnit(
      this.decoder.decodeQueueSize,
      keyframe,
      this.isDropping,
    );
    this.isDropping = next.isDropping;
    if (!next.keep) return;
    if (this.sent.size > 120) this.sent.clear();
    this.sent.set(ts, performance.now());
    this.decoder.decode(
      new EncodedVideoChunk({
        type: keyframe ? "key" : "delta",
        timestamp: ts,
        data: au,
      }),
    );
  }

  private paint(frame: VideoFrame): void {
    const { displayWidth: width, displayHeight: height } = frame;
    if (!fitsCanvas(width, height)) {
      frame.close();
      this.onTrouble(
        `The other PC's picture is ${width} by ${height}: larger than Files shows.`,
      );
      return;
    }
    if (this.canvas.width !== width || this.canvas.height !== height) {
      this.canvas.width = width;
      this.canvas.height = height;
      this.onSize(width, height);
    }
    this.canvas.getContext("2d")?.drawImage(frame, 0, 0);
    const began = this.sent.get(frame.timestamp);
    if (began !== undefined) {
      this.decodeMs = performance.now() - began;
      this.sent.delete(frame.timestamp);
    }
    this.shown += 1;
    frame.close();
  }

  /** Its numbers since the last call `elapsedMs` ago: ms a frame, frames a second, and
   * units taken. */
  takeStats(elapsedMs: number): {
    decodeMs: number;
    fps: number;
    handled: number;
  } {
    const fps = elapsedMs > 0 ? Math.round((this.shown * 1000) / elapsedMs) : 0;
    const handled = this.handled;
    this.shown = 0;
    this.handled = 0;
    return { decodeMs: this.decodeMs, fps, handled };
  }

  close(): void {
    if (this.decoder !== null && this.decoder.state !== "closed") {
      this.decoder.close();
    }
    this.decoder = null;
  }
}
