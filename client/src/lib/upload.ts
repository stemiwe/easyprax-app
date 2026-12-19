// What every file upload goes through (0.3; client files, medical confirmation, session files, trainings; not logo and
// signature): photos are shrunk before they are stored, because a phone photo of 5 MB makes every sync and every
// backup slower for nothing. Only JPEG, PNG and WebP above 500 KB are touched; they are scaled to at most 2400 px on
// the long side and written as JPEG (quality 0.85), and only when that is really smaller. Orientation is kept (the
// browser applies EXIF when it decodes). PNGs and WebPs with transparency stay as they are, so do PDFs, Word files
// and everything else. A file that cannot be decoded is uploaded unchanged.
import { bytesToBase64 } from "./format";

export const COMPRESS_OVER = 500 * 1024;
export const MAX_SIDE = 2400;
export const QUALITY = 0.85;
/** Larger inputs are not decoded (memory): they go up unchanged, and the 20 MB limit decides. */
const DECODE_LIMIT = 80 * 1024 * 1024;
const PHOTOS = ["image/jpeg", "image/png", "image/webp"];

export interface Prepared { name: string; mime: string; data: string; size: number }

/** Size after scaling the long side down to `max` (never up). */
export function fitSize(width: number, height: number, max: number = MAX_SIDE): { width: number; height: number } {
  const long = Math.max(width, height);
  if (long <= max) return { width, height };
  const k = max / long;
  return { width: Math.max(1, Math.round(width * k)), height: Math.max(1, Math.round(height * k)) };
}

/** "scan.png" → "scan.jpg"; a name without an extension gets one. */
export function jpegName(name: string): string {
  const dot = name.lastIndexOf(".");
  return `${dot > 0 ? name.slice(0, dot) : name}.jpg`;
}

/** Whether a file is a candidate at all (type and size). */
export function isShrinkable(mime: string, size: number): boolean {
  return PHOTOS.includes(mime) && size > COMPRESS_OVER && size <= DECODE_LIMIT;
}

function hasAlpha(ctx: CanvasRenderingContext2D, width: number, height: number): boolean {
  const px = ctx.getImageData(0, 0, width, height).data;
  for (let i = 3; i < px.length; i += 4) if (px[i] < 255) return true;
  return false;
}

/** The smaller JPEG of a photo, or null (not smaller, transparent, undecodable). */
async function shrunk(file: File): Promise<Blob | null> {
  const bitmap = await createImageBitmap(file, { imageOrientation: "from-image" });
  try {
    const { width, height } = fitSize(bitmap.width, bitmap.height);
    const canvas = document.createElement("canvas");
    canvas.width = width; canvas.height = height;
    const ctx = canvas.getContext("2d", { willReadFrequently: true });
    if (!ctx) return null;
    ctx.drawImage(bitmap, 0, 0, width, height);
    if (file.type !== "image/jpeg" && hasAlpha(ctx, width, height)) return null;
    const blob = await new Promise<Blob | null>((done) => canvas.toBlob(done, "image/jpeg", QUALITY));
    return blob && blob.size > 0 && blob.size < file.size ? blob : null;
  } finally {
    bitmap.close();
  }
}

/** The bytes to upload for a chosen file: the file itself, or its smaller JPEG version. */
export async function prepareUpload(file: File): Promise<Prepared> {
  const mime = file.type || "application/octet-stream";
  let bytes: Uint8Array | null = null;
  let name = file.name;
  let outMime = mime;
  if (isShrinkable(mime, file.size)) {
    try {
      const blob = await shrunk(file);
      if (blob) {
        bytes = new Uint8Array(await blob.arrayBuffer());
        outMime = "image/jpeg";
        if (mime !== "image/jpeg") name = jpegName(name);
      }
    } catch { /* cannot be decoded: the original goes up */ }
  }
  bytes ??= new Uint8Array(await file.arrayBuffer());
  return { name, mime: outMime, data: bytesToBase64(bytes), size: bytes.length };
}
