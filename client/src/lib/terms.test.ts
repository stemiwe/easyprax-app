import { beforeEach, describe, expect, it } from "vitest";
import { TERMS, TERMS_VERSION, accept, acceptedAt } from "./terms";

const store = new Map<string, string>();
beforeEach(() => {
  store.clear();
  (globalThis as { localStorage?: unknown }).localStorage = {
    getItem: (k: string) => store.get(k) ?? null,
    setItem: (k: string, v: string) => void store.set(k, v),
  };
});

describe("terms", () => {
  it("asks until accepted", () => {
    expect(acceptedAt()).toBe("");
    accept();
    expect(acceptedAt()).not.toBe("");
  });
  it("asks again after a new version, not for a later one", () => {
    store.set("easyprax.terms", JSON.stringify({ version: "2000-01-01", at: "2000-01-01T00:00:00Z" }));
    expect(acceptedAt()).toBe("");
    store.set("easyprax.terms", JSON.stringify({ version: "9999-12-31", at: "2026-01-01T00:00:00Z" }));
    expect(acceptedAt()).toBe("2026-01-01T00:00:00Z");
  });
  it("survives junk", () => {
    store.set("easyprax.terms", "{nope");
    expect(acceptedAt()).toBe("");
  });
  it("has a dated version and text", () => {
    expect(TERMS_VERSION).toMatch(/^\d{4}-\d{2}-\d{2}$/);
    expect(TERMS.every((s) => s.points.length > 0)).toBe(true);
  });
});
