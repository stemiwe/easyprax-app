// Zeitbestätigung, ärztliche Bestätigung and "Informationen für Klient:in" in the mock (it must behave like the core,
// client/crates/core/tests/letters.rs). Made-up data only.
import { beforeEach, describe, expect, it } from "vitest";
import { call, get, list, save } from "./api";
import type { ApiError, Client } from "./api";
import { confirmationSentence, mockConfig, mockReset } from "./mock";

async function failure(p: Promise<unknown>): Promise<ApiError> {
  try {
    await p;
  } catch (e) {
    return e as ApiError;
  }
  throw new Error("call did not fail");
}

beforeEach(async () => {
  Object.assign(mockConfig, { delay: 0, unlockDelay: 0, pairingDelay: 0, joinDelay: 0, syncDelay: 0 });
  mockReset();
  const info = await call("setup_begin", { practice_name: "Praxis Test", passphrase: "korrekt pferd batterie 9", device_label: "Laptop" });
  await call("setup_confirm", { answers: Object.fromEntries(info.confirm.map((i) => [i, info.groups[i]])) });
});

const client = (extra: Partial<Client> = {}) => save("client", { first_name: "Anna", last_name: "Beispiel", gender: "F", ...extra });

describe("letters", () => {
  it("words the Zeitbestätigung like the core", () => {
    const c = { first_name: "Anna", last_name: "Beispiel", title_pre: "", title_post: "", gender: "F" } as Client;
    expect(confirmationSentence(c, "2026-11-12", "10:00", 50))
      .toBe("Hiermit bestätige ich, dass Frau Anna Beispiel am 12.11.2026 von 10:00 bis 10:50 Uhr einen Termin in meiner Praxis wahrgenommen hat.");
    expect(confirmationSentence({ ...c, gender: "M" }, "2026-11-12", "", 50)).toContain("Herr Anna Beispiel am 12.11.2026 einen Termin (Dauer: 50 Minuten) in");
    expect(confirmationSentence({ ...c, gender: "" }, "2026-11-12", "09:05", null)).toContain("dass Anna Beispiel am 12.11.2026 um 09:05 Uhr einen");
    expect(confirmationSentence(c, "2026-11-12", "23:30", 50)).toContain("von 23:30 bis 00:20 Uhr");
  });

  it("attaches the Zeitbestätigung to the session", async () => {
    const c = await client();
    const s = await save("session", { client_id: c.id, date: "2026-11-12", minutes: 50 });
    expect((await failure(call("session_time_confirmation", { session_id: s.id, start: "25:00" }))).code).toBe("invalid");
    const made = await call("session_time_confirmation", { session_id: s.id, start: "10:00" });
    expect(made.session.files.map((f) => f.name)).toEqual(["Zeitbestätigung-2026-11-12.pdf"]);
    expect(made.file.mime).toBe("application/pdf");
    expect((await call("blob_get", { id: made.file.id })).data).toBe(made.pdf);
    expect((await get("session", s.id)).files).toHaveLength(1);
  });

  it("knows whether a medical confirmation is there", async () => {
    const c = await client();
    expect([c.medical, c.medical_seen, c.medical_files]).toEqual([false, false, []]);
    expect((await save("client", { medical_seen: true }, c.id)).medical).toBe(true);
    const f = await call("blob_put", { name: "Befund.pdf", mime: "application/pdf", data: "JVBERi0=", purpose: "file" });
    const both = await save("client", { medical_seen: false, medical_files: [f] }, c.id);
    expect([both.medical, both.medical_uploaded, both.medical_files[0].name, both.files[0].name, both.files[0].label]).toEqual([true, true, "Befund.pdf", "Befund.pdf", "Ärztliche Bestätigung"]);
    const relabeled = await save("client", { files: [{ ...f, label: "Befund" }] }, c.id);
    expect([relabeled.medical, relabeled.medical_uploaded, relabeled.files[0].label]).toEqual([false, false, "Befund"]);
    const labeledMed = await save("client", { files: [{ ...f, label: "Ärztliche Bestätigung" }] }, c.id);
    expect([labeledMed.medical, labeledMed.medical_uploaded]).toEqual([true, true]);
    expect((await save("client", { files: [], medical: true } as Partial<Client>, c.id)).medical).toBe(false);
  });

  it("sends the information like an invoice and logs it", async () => {
    const c = await client({ email: "anna@example.at" });
    expect((await failure(call("client_info_send", { client_id: c.id }))).code).toBe("invalid");
    await save("client", { client_info: "Absagen bitte 24 Stunden vorher.  " }, c.id);
    expect((await get("client", c.id)).client_info).toBe("Absagen bitte 24 Stunden vorher.");
    await save("practice", { smtp_host: "" });
    expect((await failure(call("client_info_send", { client_id: c.id }))).code).toBe("smtp_not_configured");
    await save("practice", { smtp_host: "mail.example.at", sender_email: "praxis@example.at" });
    expect((await call("client_info_send", { client_id: c.id })).to).toBe("anna@example.at");
    expect((await call("client_info_pdf", { client_id: c.id })).filename).toBe("Informationen.pdf");
    const opened = await call("client_info_mail_open", { client_id: c.id });
    expect(opened.to).toBe("anna@example.at");
    const log = await list("mail_log");
    expect(log.slice(0, 2).map((m) => [m.kind, m.via])).toEqual([["info", "program"], ["info", ""]]);
  });
});
