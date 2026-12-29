// PDFs are shown and printed from memory with pdf.js (worker bundled locally): nothing is written to disk and
// nothing is loaded from the network. The legacy build is used because it also runs in WebKitGTK and Android WebView.

import * as pdfjs from "pdfjs-dist/legacy/build/pdf.mjs";
import workerUrl from "pdfjs-dist/legacy/build/pdf.worker.min.mjs?url";
import { base64ToBytes } from "./format";

pdfjs.GlobalWorkerOptions.workerSrc = workerUrl;

export type PdfDocument = pdfjs.PDFDocumentProxy;

export async function openPdf(base64: string): Promise<PdfDocument> {
  // No font, cMap or wasm URLs (the core's PDFs embed their fonts) and no wasm: the CSP allows neither fetch nor eval.
  return pdfjs.getDocument({ data: base64ToBytes(base64), useSystemFonts: true, useWasm: false, useWorkerFetch: false, disableAutoFetch: true, disableStream: true }).promise;
}

export async function renderPage(doc: PdfDocument, pageNumber: number, canvas: HTMLCanvasElement, cssWidth: number, pixelRatio = window.devicePixelRatio || 1): Promise<void> {
  const page = await doc.getPage(pageNumber);
  const base = page.getViewport({ scale: 1 });
  const viewport = page.getViewport({ scale: (cssWidth / base.width) * pixelRatio });
  canvas.width = Math.floor(viewport.width);
  canvas.height = Math.floor(viewport.height);
  const ctx = canvas.getContext("2d");
  if (!ctx) throw new Error("no canvas");
  await page.render({ canvas, canvasContext: ctx, viewport }).promise;
}

/**
 * Prints a PDF from memory: every page is rendered into an image inside a print-only container, then the
 * webview's print dialog opens. The container is removed afterwards.
 */
export async function printPdf(base64: string): Promise<void> {
  const doc = await openPdf(base64);
  const holder = document.createElement("div");
  holder.className = "print-pages";
  const urls: string[] = [];
  try {
    for (let n = 1; n <= doc.numPages; n++) {
      const canvas = document.createElement("canvas");
      await renderPage(doc, n, canvas, 794, 2.5); // A4 at 96 dpi × 2.5 ≈ 240 dpi
      const blob = await new Promise<Blob | null>((resolve) => canvas.toBlob(resolve, "image/png"));
      canvas.width = canvas.height = 0;
      if (!blob) throw new Error("no image");
      const img = document.createElement("img");
      img.alt = `Seite ${n}`;
      img.src = URL.createObjectURL(blob);
      urls.push(img.src);
      await img.decode().catch(() => {});
      holder.append(img);
    }
  } finally {
    void doc.destroy();
  }
  // No page margin while a PDF prints: the PDF has its own, and a margin is where the webview draws its own
  // header and footer (title, URL, date, page numbers), which must never end up on an invoice.
  const pageStyle = document.createElement("style");
  pageStyle.textContent = "@page { size: A4; margin: 0; }";
  document.head.append(pageStyle);
  document.body.append(holder);
  document.body.classList.add("printing-pdf");
  let cleaned = false;
  let timer: ReturnType<typeof setTimeout> | undefined;
  const cleanup = () => {
    if (cleaned) return;
    cleaned = true;
    clearTimeout(timer);
    document.body.classList.remove("printing-pdf");
    pageStyle.remove();
    holder.remove();
    urls.forEach((u) => URL.revokeObjectURL(u));
    window.removeEventListener("afterprint", cleanup);
  };
  window.addEventListener("afterprint", cleanup);
  window.print();
  // Webviews without the afterprint event: clean up a little later anyway.
  if (!cleaned) timer = setTimeout(cleanup, 120000);
}

/** Browser-only fallback for "PDF speichern unter …": offers the bytes as a download. */
export function downloadPdf(base64: string, filename: string): void {
  const url = URL.createObjectURL(new Blob([base64ToBytes(base64) as BlobPart], { type: "application/pdf" }));
  const a = document.createElement("a");
  a.href = url;
  a.download = filename;
  document.body.append(a);
  a.click();
  a.remove();
  setTimeout(() => URL.revokeObjectURL(url), 10000);
}
