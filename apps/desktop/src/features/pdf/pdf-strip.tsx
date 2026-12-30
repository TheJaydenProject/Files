import type { PDFDocumentProxy } from "pdfjs-dist";
import { useEffect, useRef } from "react";
import { stripPages } from "./pdf-grid";

/** One page drawn small, once it's in the strip. */
function PageThumb(props: {
  doc: PDFDocumentProxy;
  page: number;
  size: number;
}) {
  const { doc, page, size } = props;
  const canvasRef = useRef<HTMLCanvasElement>(null);
  useEffect(() => {
    const canvas = canvasRef.current;
    if (canvas === null) return;
    let isCurrent = true;
    let cancel = () => {};
    void doc.getPage(page).then((proxy) => {
      if (!isCurrent) return;
      const unscaled = proxy.getViewport({ scale: 1 });
      const scale = size / Math.max(unscaled.width, unscaled.height);
      const viewport = proxy.getViewport({
        scale: scale * window.devicePixelRatio,
      });
      canvas.width = Math.ceil(viewport.width);
      canvas.height = Math.ceil(viewport.height);
      const task = proxy.render({ canvas, viewport });
      cancel = () => task.cancel();
      task.promise.catch(() => {});
    });
    return () => {
      isCurrent = false;
      cancel();
    };
  }, [doc, page, size]);
  return <canvas ref={canvasRef} className="pdf-thumb-canvas" />;
}

/** The thumbnail strip (`T`): the pages around the one shown, the shown one lit. */
export function PdfStrip(props: {
  doc: PDFDocumentProxy;
  page: number;
  size: number;
  onChoose: (page: number) => void;
}) {
  const { doc, page, size, onChoose } = props;
  const [first, last] = stripPages(page, doc.numPages);
  const pages = Array.from({ length: last - first + 1 }, (_, i) => first + i);
  return (
    <div className="viewer-strip" role="listbox" aria-label="Pages">
      {pages.map((n) => (
        <button
          key={n}
          type="button"
          role="option"
          aria-selected={n === page}
          aria-label={`Page ${n}`}
          title={`Page ${n}`}
          className="viewer-thumb"
          style={{ width: size, height: size }}
          onClick={() => onChoose(n)}
        >
          <PageThumb doc={doc} page={n} size={size - 8} />
        </button>
      ))}
    </div>
  );
}
