import { describe, expect, it } from "vitest";
import { searchSettings } from "./settings-search";

describe("searchSettings", () => {
  it("returns empty for blank query", () => {
    expect(searchSettings("   ")).toEqual([]);
  });

  it("finds SMTP, IBAN, calendar, finance, and spellcheck settings", () => {
    expect(searchSettings("smtp").some((r) => r.path === "/einstellungen/versand")).toBe(true);
    expect(searchSettings("iban").some((r) => r.path === "/einstellungen/rechnungen")).toBe(true);
    expect(searchSettings("kalender").some((r) => r.path === "/einstellungen/kalender")).toBe(true);
    expect(searchSettings("finanzen").some((r) => r.path === "/einstellungen/finanzen")).toBe(true);
    expect(searchSettings("rechtschreibung").some((r) => r.path === "/einstellungen/oberflaeche")).toBe(true);
    expect(searchSettings("ects").some((r) => r.path === "/einstellungen/ausbildungen")).toBe(true);
  });
});
