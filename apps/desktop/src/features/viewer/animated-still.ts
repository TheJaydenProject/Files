// Animated stills (GIF, animated WebP and PNG, AVIF) through WebCodecs' ImageDecoder:
// frames are decoded one at a time, as they're shown, so a long GIF never fills memory.

/** By extension: the kinds ImageDecoder may find frames in. */
const TYPES: Record<string, string> = {
  gif: "image/gif",
  webp: "image/webp",
  png: "image/png",
  apng: "image/apng",
  avif: "image/avif",
};

/** A picture with more than one frame. */
export interface Animation {
  frameCount: number;
  width: number;
  height: number;
  /** Draws frame `index` on `canvas`; how long it stays, in microseconds. */
  draw(index: number, canvas: HTMLCanvasElement): Promise<number>;
  close(): void;
}

function extensionOf(name: string): string {
  const dot = name.lastIndexOf(".");
  return dot > 0 ? name.slice(dot + 1).toLowerCase() : "";
}

/**
 * The frames of the picture at `url`; null when it has one frame, isn't a kind with
 * frames, or this WebView2 has no ImageDecoder for it (then the <img> shows it still).
 */
export async function openAnimation(
  url: string,
  name: string,
): Promise<Animation | null> {
  const type = TYPES[extensionOf(name)];
  if (type === undefined || typeof ImageDecoder === "undefined") return null;
  try {
    if (!(await ImageDecoder.isTypeSupported(type))) return null;
    const response = await fetch(url);
    if (!response.ok || response.body === null) return null;
    const decoder = new ImageDecoder({ data: response.body, type });
    await decoder.tracks.ready;
    const track = decoder.tracks.selectedTrack;
    if (track === null || !track.animated) {
      decoder.close();
      return null;
    }
    // Every frame is known once the whole file has been read.
    await decoder.completed;
    if (track.frameCount < 2) {
      decoder.close();
      return null;
    }
    const first = await decoder.decode({ frameIndex: 0 });
    const width = first.image.displayWidth;
    const height = first.image.displayHeight;
    first.image.close();
    return {
      frameCount: track.frameCount,
      width,
      height,
      draw: async (index, canvas) => {
        const { image } = await decoder.decode({ frameIndex: index });
        canvas.width = image.displayWidth;
        canvas.height = image.displayHeight;
        canvas.getContext("2d")?.drawImage(image, 0, 0);
        const duration = image.duration ?? 0;
        image.close();
        return duration;
      },
      close: () => decoder.close(),
    };
  } catch {
    return null;
  }
}
