import { describe, expect, it } from "vitest";
import { COMPRESS_OVER, fitSize, isShrinkable, jpegName, prepareUpload } from "./upload";

describe("fitSize", () => {
  it("scales the long side to 2400 and keeps the shape", () => {
    expect(fitSize(4800, 3200)).toEqual({ width: 2400, height: 1600 });
    expect(fitSize(3000, 6000)).toEqual({ width: 1200, height: 2400 });
  });
  it("never scales up", () => expect(fitSize(1200, 800)).toEqual({ width: 1200, height: 800 }));
});

describe("jpegName", () => {
  it("swaps the extension", () => {
    expect(jpegName("scan.png")).toBe("scan.jpg");
    expect(jpegName("a.b.webp")).toBe("a.b.jpg");
    expect(jpegName("foto")).toBe("foto.jpg");
  });
});

describe("isShrinkable", () => {
  it("only photos above 500 KB", () => {
    expect(isShrinkable("image/jpeg", COMPRESS_OVER + 1)).toBe(true);
    expect(isShrinkable("image/png", COMPRESS_OVER)).toBe(false);
    expect(isShrinkable("application/pdf", 9_000_000)).toBe(false);
    expect(isShrinkable("image/gif", 9_000_000)).toBe(false);
  });
});

describe("prepareUpload", () => {
  it("leaves other files untouched", async () => {
    const f = new File([new Uint8Array(900_000).fill(7)], "bericht.pdf", { type: "application/pdf" });
    const p = await prepareUpload(f);
    expect(p).toMatchObject({ name: "bericht.pdf", mime: "application/pdf", size: 900_000 });
  });
  it("uploads the original when the image cannot be decoded", async () => {
    const f = new File([new Uint8Array(COMPRESS_OVER + 10).fill(1)], "kaputt.jpg", { type: "image/jpeg" });
    const p = await prepareUpload(f);
    expect(p).toMatchObject({ name: "kaputt.jpg", mime: "image/jpeg", size: COMPRESS_OVER + 10 });
  });
});
