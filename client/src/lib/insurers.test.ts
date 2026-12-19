import { describe, expect, it } from "vitest";
import { CARRIERS, isKnownInsurer, KFAS } from "./insurers";

describe("insurers", () => {
  it("has unique values that fit the field", () => {
    const all = [...CARRIERS, ...KFAS].map((i) => i.value);
    expect(new Set(all).size).toBe(18);
    expect(all.every((v) => v.length <= 100 && v === v.trim())).toBe(true);
  });
  it("treats everything else as free text", () => {
    expect(isKnownInsurer("ÖGK")).toBe(true);
    expect(isKnownInsurer("Private Versicherung")).toBe(false);
    expect(isKnownInsurer("")).toBe(false);
  });
});
