import { describe, expect, it } from "vitest";
import { linkifySettings, resolveSettingsPath } from "./errlinks";

describe("linkifySettings", () => {
  it("turns explicit settings references into direct links", () => {
    const parts = linkifySettings("Der E-Mail-Versand ist noch nicht eingerichtet (Einstellungen → E-Mail).");
    expect(parts).toEqual([
      { text: "Der E-Mail-Versand ist noch nicht eingerichtet (" },
      { text: "Einstellungen → E-Mail", path: "/einstellungen/versand" },
      { text: ")." },
    ]);
  });

  it("maps nested settings paths accurately", () => {
    expect(resolveSettingsPath("Einstellungen → Sitzungen → Dienstleistungen")).toBe("/einstellungen/sitzungen/arten");
    expect(resolveSettingsPath("Einstellungen → Geräte und Synchronisierung")).toBe("/einstellungen/geraete");
    expect(resolveSettingsPath("Einstellungen → Rechnungen → E-Mail-Vorlagen")).toBe("/einstellungen/rechnungen/vorlagen");
    expect(resolveSettingsPath("Einstellungen → Kalender")).toBe("/einstellungen/kalender");
    expect(resolveSettingsPath("Einstellungen → Finanzen")).toBe("/einstellungen/finanzen");
  });

  it("adds fallback settings links for SMTP/Sync/IBAN errors without explicit phrase", () => {
    const parts = linkifySettings("Verbindung zum Mailserver fehlgeschlagen.");
    expect(parts.some((p) => p.path === "/einstellungen/versand")).toBe(true);
  });
});
