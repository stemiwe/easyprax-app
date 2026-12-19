import { beforeEach, describe, expect, it } from "vitest";
import { call, get, list, remove, save } from "./api";
import type { ApiError, Client, Invoice, RecoveryInfo } from "./api";
import { addDays, base64ToBytes, today } from "./format";
import { MOCK_PASSPHRASE, MOCK_RECOVERY_KEY, mockCall, mockConfig, mockReset, wordPattern } from "./mock";

const PASS = "korrekt pferd batterie 9";

/** The {code, message} a failing call throws. */
async function failure(p: Promise<unknown>): Promise<ApiError> {
  try {
    await p;
  } catch (e) {
    expect(typeof (e as ApiError).code).toBe("string");
    expect((e as ApiError).message.length).toBeGreaterThan(5);
    return e as ApiError;
  }
  throw new Error("call did not fail");
}

beforeEach(() => {
  Object.assign(mockConfig, { delay: 0, unlockDelay: 0, pairingDelay: 0, joinDelay: 0, syncDelay: 0 });
  mockReset();
});

async function setup(): Promise<RecoveryInfo> {
  const info = await call("setup_begin", { practice_name: "Praxis Test", passphrase: PASS, device_label: "Laptop" });
  const answers = Object.fromEntries(info.confirm.map((i) => [i, info.groups[i]]));
  expect((await call("setup_confirm", { answers })).stage).toBe("unlocked");
  return info;
}

describe("vault", () => {
  it("saves the rows of a session field (Zeilen) and refuses values outside 3 to 60", async () => {
    await setup();
    const f = await save("session_field", { label: "Rows", rows: 20 });
    expect(((await list("session_field")).find((x) => x.id === f.id))?.rows).toBe(20);
    expect((await save("session_field", { rows: 8 }, f.id)).rows).toBe(8);
    expect((await failure(save("session_field", { rows: 2 }, f.id))).code).toBe("invalid");
  });

  it("setup -> confirm -> lock -> unlock", async () => {
    expect((await call("app_state", {})).stage).toBe("new");
    expect((await failure(call("list", { type: "client" }))).code).toBe("locked");

    const info = await call("setup_begin", { practice_name: "Praxis Test", passphrase: PASS, device_label: "Laptop" });
    expect(info.groups).toHaveLength(14);
    expect(info.groups.every((g) => /^[0-9A-HJKMNP-TV-Z]{4}$/.test(g))).toBe(true);
    expect(info.confirm).toHaveLength(2);
    expect(new Set(info.confirm).size).toBe(2);
    expect((await call("app_state", {})).stage).toBe("setup_pending");
    expect(await call("setup_info", {})).toEqual(info);
    expect((await call("recovery_key_check", { recovery_key: info.groups.join("-") })).ok).toBe(true);

    const sheet = await call("setup_recovery_sheet", {});
    expect(new TextDecoder("latin1").decode(base64ToBytes(sheet.pdf)).startsWith("%PDF-1.")).toBe(true);

    const wrong = Object.fromEntries(info.confirm.map((i) => [i, "0000"]));
    expect((await failure(call("setup_confirm", { answers: wrong }))).code).toBe("recovery_mismatch");
    expect((await call("app_state", {})).stage).toBe("setup_pending");

    const answers = Object.fromEntries(info.confirm.map((i) => [i, info.groups[i].toLowerCase()]));
    const state = await call("setup_confirm", { answers });
    expect(state).toMatchObject({ stage: "unlocked", practice_name: "Praxis Test", device_label: "Laptop" });
    expect((await get("practice")).name).toBe("Praxis Test");
    expect((await list("client")).length).toBeGreaterThan(2);

    const locked = await call("lock", {});
    expect(locked).toMatchObject({ stage: "locked", practice_name: "" });
    expect((await failure(get("practice"))).code).toBe("locked");
    expect((await failure(call("unlock", { passphrase: "falsch falsch falsch" }))).code).toBe("wrong_passphrase");
    expect((await call("unlock", { passphrase: PASS })).stage).toBe("unlocked");
  });

  it("refuses weak passphrases and can cancel a setup", async () => {
    expect((await failure(call("setup_begin", { practice_name: "P", passphrase: "kurz", device_label: "L" }))).code).toBe("weak_passphrase");
    expect(await call("passphrase_strength", { passphrase: "kurz" })).toMatchObject({ ok: false, score: 0 });
    expect((await call("passphrase_strength", { passphrase: "aaaaaaaaaaaaaaaa" })).ok).toBe(false);
    expect((await call("passphrase_strength", { passphrase: PASS })).ok).toBe(true);
    await call("setup_begin", { practice_name: "P", passphrase: PASS, device_label: "L" });
    expect((await call("setup_cancel", {})).stage).toBe("new");
  });

  it("changes the passphrase and locks itself after the idle time", async () => {
    await setup();
    expect((await failure(call("change_passphrase", { old: "nicht die alte", new: PASS + "!" }))).code).toBe("wrong_passphrase");
    await call("change_passphrase", { old: PASS, new: "eine ganz neue Passphrase" });
    await call("lock", {});
    expect((await failure(call("unlock", { passphrase: PASS }))).code).toBe("wrong_passphrase");
    expect((await call("unlock", { passphrase: "eine ganz neue Passphrase" })).stage).toBe("unlocked");

    expect((await call("set_auto_lock", { minutes: 5 })).auto_lock_minutes).toBe(5);
    const realNow = Date.now;
    try {
      Date.now = () => realNow() + 4 * 60000;
      expect((await call("app_state", {})).stage).toBe("unlocked");
      await call("touch", {});
      Date.now = () => realNow() + 8 * 60000;
      expect((await call("app_state", {})).stage).toBe("unlocked");
      Date.now = () => realNow() + 10 * 60000;
      expect((await call("app_state", {})).stage).toBe("locked");
    } finally {
      Date.now = realNow;
    }
  });

  it("checks recovery keys per group and restores with one", async () => {
    const groups = MOCK_RECOVERY_KEY.split("-");
    expect(await call("recovery_key_check", { recovery_key: MOCK_RECOVERY_KEY })).toEqual({ ok: true, bad_group: null });
    expect(await call("recovery_key_check", { recovery_key: groups.slice(0, 3).join("-") })).toEqual({ ok: false, bad_group: 3 });
    expect((await call("recovery_key_check", { recovery_key: ["ABCD", "UUUU", "EFGH"].join("-") })).bad_group).toBe(1);
    const typo = [...groups];
    typo[5] = typo[5] === "0000" ? "1111" : "0000";
    expect(await call("recovery_key_check", { recovery_key: typo.join("-") })).toEqual({ ok: false, bad_group: null });

    const args = { server_url: "http://127.0.0.1:8787", device_label: "Neu", passphrase: PASS };
    expect((await failure(call("recover", { ...args, recovery_key: typo.join("-") }))).code).toBe("bad_recovery_key");
    expect((await call("recover", { ...args, recovery_key: MOCK_RECOVERY_KEY.toLowerCase().replace(/-/g, " ") })).stage).toBe("unlocked");
    expect((await call("sync_status", {})).state).toBe("idle");
  });
});

describe("records", () => {
  beforeEach(setup);

  const newClient = (extra: Partial<Client> = {}) =>
    save("client", { first_name: "Vera", last_name: "Versuch", email: "vera@example.at", started_on: today(), ...extra });

  it("create client -> session -> invoice draft -> finalize -> set paid", async () => {
    const practice = await get("practice");
    const client = await newClient({ diagnosis: "f32.1; F41.1" });
    expect(client).toMatchObject({ full_name: "Vera Versuch", salutation_text: "Guten Tag Vera Versuch", unit_fee: practice.default_fee, fee: null, session_count: 0, diagnosis: "F32.1, F41.1" });
    expect(client.invoice_password).toMatch(/^[a-z2-9]{4}-[a-z2-9]{4}-[a-z2-9]{4}$/);

    const [field] = await list("session_field");
    const kinds = await list("session_kind");
    const session = await save("session", { client_id: client.id, date: today(), minutes: 100, kind_id: kinds[0].id, entries: { [field.id]: { label: "x", text: "Notiz" } } });
    expect(session.texts?.[0]).toEqual({ label: field.label, text: "Notiz" });
    expect(session.invoice_id).toBeNull();
    expect((await get("client", client.id)).session_count).toBe(1);

    const defaults = await call("invoice_defaults", { client_id: client.id, session_id: session.id });
    expect(defaults).toMatchObject({ kind: "T", units: 2, amount: (Number(practice.default_fee) * 2).toFixed(2), payment_method: "U", due_on: addDays(today(), practice.payment_term_days) });

    const draft = await save("invoice", { client_id: client.id, session_id: session.id, ...defaults });
    expect(draft).toMatchObject({ number: null, status: "entwurf", locked: false, client_name: "Versuch Vera" });
    expect(String(draft.provisional_number)).toMatch(new RegExp(`^${today().slice(0, 4)}\\d{3}$`));
    expect((await get("session", session.id)).invoice_id).toBe(draft.id);
    expect((await list("invoice", { filter: "draft" })).some((i) => i.id === draft.id)).toBe(true);

    const edited = await save("invoice", { amount: "150.5", remarks: "Sondertarif" }, draft.id);
    expect(edited).toMatchObject({ amount: "150.50", remarks: "Sondertarif" });

    const preview = await call("invoice_mail_preview", { id: draft.id });
    expect(preview).toMatchObject({ to: "vera@example.at", attachment: `${draft.provisional_number}.pdf` });
    expect(preview.subject).toContain(String(draft.provisional_number));
    expect(preview.body).toContain("Guten Tag Vera Versuch");
    const pdf = await call("invoice_pdf", { id: draft.id });
    expect(new TextDecoder("latin1").decode(base64ToBytes(pdf.pdf))).toMatch(/^%PDF-1\.[\s\S]*%%EOF\n$/);

    const final = await call("invoice_finalize", { id: draft.id });
    expect(final).toMatchObject({ number: draft.provisional_number, locked: true, status: "offen", is_open: true, not_sent: false, sent_at: null });
    expect(final.finalized_at).not.toBeNull();

    const paid = await call("invoice_set_paid", { id: draft.id, paid_on: today() });
    expect(paid).toMatchObject({ status: "bezahlt", is_open: false, paid_on: today(), last_paid_on: today() });
    const reopened = await call("invoice_set_paid", { id: draft.id, paid_on: null });
    expect(reopened).toMatchObject({ status: "offen", paid_on: null, last_paid_on: today() });
    expect((await failure(call("invoice_set_paid", { id: draft.id, paid_on: addDays(today(), 1) }))).code).toBe("invalid");
  });

  it("decimal units, kind labels, sittings and unit totals", async () => {
    const practice = await get("practice");
    const fee = Number(practice.default_fee);
    const kinds = await list("session_kind");
    expect(kinds.map((k) => [k.label, k.counts_session])).toEqual([["Psychotherapie", true], ["Erstgespräch", true], ["Ausfall", false], ["Telefonat", true]]);
    const cancel = kinds.find((k) => k.key === "A")!;
    expect((await failure(save("session_kind", { label: "x".repeat(61) }, cancel.id))).code).toBe("invalid");

    // durations: 1,25 allowed, unique, at most two decimals
    const d = await save("session_duration", { units: 1.25, minutes: 60 });
    expect(d.units).toBe(1.25);
    expect((await failure(save("session_duration", { units: 1.25, minutes: 70 }))).code).toBe("invalid");
    expect((await failure(save("session_duration", { units: 1.255, minutes: 70 }))).code).toBe("invalid");

    const client = await newClient();
    expect((await call("invoice_defaults", { client_id: client.id, units: 1.5 })).amount).toBe((fee * 1.5).toFixed(2));
    expect((await call("invoice_defaults", { client_id: client.id, units: 1.25 })).amount).toBe((Math.round(fee * 125) / 100).toFixed(2));
    const s1 = await save("session", { client_id: client.id, date: today(), units: 1.5, kind_id: kinds[0].id });
    expect([s1.units, s1.minutes]).toEqual([1.5, Math.round(1.5 * practice.minutes_per_unit)]);
    await save("session", { client_id: client.id, date: today(), units: 1, kind_id: cancel.id });
    await save("session", { client_id: client.id, date: today(), minutes: practice.minutes_per_unit, kind_id: null });
    const c = await get("client", client.id);
    expect([c.sitting_count, c.unit_total]).toEqual([2, 2.5]);
    const inv = await save("invoice", { client_id: client.id, units: 1.25 });
    expect(inv.units).toBe(1.25);
    expect((await failure(save("invoice", { units: 0 }, inv.id))).code).toBe("invalid");

    const imp = await call("import_preview", { kind: "sessions", text: `Kürzel\tDatum\tEinheiten\n${c.kuerzel}\t01.03.2025\t1,5\n` });
    expect(imp.rows[0].values.units).toBe("1.5");
  });

  it("a locked invoice refuses edits and deletion", async () => {
    const client = await newClient();
    const draft = await save("invoice", { client_id: client.id, date: today() });
    await call("invoice_finalize", { id: draft.id });
    expect((await failure(save("invoice", { amount: "1.00" }, draft.id))).code).toBe("invoice_locked");
    expect((await failure(save("invoice", { remarks: "x" }, draft.id))).code).toBe("invoice_locked");
    expect((await failure(remove("invoice", draft.id))).code).toBe("invoice_locked");
    expect((await failure(call("invoice_finalize", { id: draft.id }))).code).toBe("invoice_locked");
    const same = await get("invoice", draft.id);
    expect(same).toMatchObject({ amount: draft.amount, remarks: "", locked: true });
    // the client can no longer be deleted either
    const e = await failure(remove("client", client.id));
    expect(e.code).toBe("has_invoices");
    expect(e.message).toContain("Rechnung");
  });

  it("numbers are continuous and a deleted draft frees its provisional number", async () => {
    const client = await newClient();
    const a = await save("invoice", { client_id: client.id, date: today() });
    const b = await save("invoice", { client_id: client.id, date: today() });
    expect(b.provisional_number).toBe(a.provisional_number);
    const first = await call("invoice_finalize", { id: b.id });
    expect((await get("invoice", a.id)).provisional_number).toBe(first.number! + 1);
    await remove("invoice", a.id);
    expect((await failure(get("invoice", a.id))).code).toBe("not_found");
  });

  it("sends by mail, logs it, and keeps a failed send as final but not sent", async () => {
    const ok = await newClient();
    const d1 = await save("invoice", { client_id: ok.id, date: today() });
    const sent = await call("invoice_send", { id: d1.id });
    expect(sent).toMatchObject({ locked: true, sent_to: "vera@example.at", not_sent: false });
    expect(sent.sent_at).not.toBeNull();
    expect((await list("mail_log"))[0]).toMatchObject({ invoice_id: d1.id, ok: true, kind: "rechnung", recipient: "vera@example.at" });

    const bad = await newClient({ email: "fehler@example.at" });
    const d2 = await save("invoice", { client_id: bad.id, date: today() });
    expect((await failure(call("invoice_send", { id: d2.id }))).code).toBe("smtp_failed");
    const after = await get("invoice", d2.id);
    expect(after).toMatchObject({ locked: true, not_sent: true, sent_at: null });
    expect((await list("mail_log"))[0]).toMatchObject({ invoice_id: d2.id, ok: false });

    const none = await newClient({ email: "" });
    const d3 = await save("invoice", { client_id: none.id, date: today() });
    expect((await failure(call("invoice_send", { id: d3.id }))).code).toBe("no_email");
    expect((await get("invoice", d3.id)).locked).toBe(false);
  });

  it("cash invoices have no due date and count as paid", async () => {
    const client = await newClient({ pays_cash: true, fee: "80.00" });
    const d = await call("invoice_defaults", { client_id: client.id, kind: "E", units: 3 });
    expect(d).toMatchObject({ payment_method: "B", due_on: null, amount: "80.00" });
    const inv = await call("invoice_finalize", { id: (await save("invoice", { client_id: client.id, ...d })).id });
    expect(inv).toMatchObject({ status: "bar", cash: true, is_open: false });
    expect((await failure(call("invoice_set_paid", { id: inv.id, paid_on: today() }))).code).toBe("invalid");
  });

  it("validates clients and filters the list", async () => {
    expect((await failure(save("client", { first_name: "", last_name: "X", started_on: today() }))).code).toBe("invalid");
    const plain = await save("client", { first_name: "Anna", last_name: "Beck" });
    expect([plain.started_on, plain.start, plain.kuerzel]).toEqual(["", null, "AnBe"]);
    expect((await failure(save("client", { first_name: "A", last_name: "B", started_on: "gestern" as never }))).code).toBe("invalid");
    await remove("client", plain.id);
    expect((await failure(newClient({ diagnosis: "Depression" }))).message).toContain("ICD-10");
    const ended = await newClient({ closed: true });
    expect((await list("client", { filter: "ended" })).some((c) => c.id === ended.id)).toBe(true);
    expect((await list("client", { filter: "active" })).some((c) => c.id === ended.id)).toBe(false);
    await remove("client", ended.id);
    expect((await failure(get("client", ended.id))).code).toBe("not_found");
  });

  it("training status: own service, no SVNR by default; SVNR split and completed", async () => {
    const c = await newClient({ svnr: "1234 050390", birth_date: null });
    expect(c).toMatchObject({ svnr: "1234", birth_date: "1990-03-05", svnr_full: "1234 050390" });
    expect(await newClient({ svnr: "1234 051390", birth_date: "1990-12-05" })).toMatchObject({ svnr: "1234 051390", svnr_full: "1234 051390" });
    const before = (await list("session_kind")).length;
    await save("practice", { status: "training" });
    const kinds = await list("session_kind");
    expect(kinds.length).toBe(before + 1);
    expect(kinds[before]).toMatchObject({ label: "Psychotherapie in Ausbildung unter Supervision", counts: false, key: "S" });
    expect((await call("invoice_defaults", { client_id: c.id })).print_svnr).toBe(false);
    await save("practice", { status: "registered" });
    await remove("session_kind", kinds[before].id);
  });

  it("keeps texts of deleted session fields and protects kinds in use", async () => {
    const client = await newClient();
    const extra = await save("session_field", { label: "Träume" });
    const kind = await save("session_kind", { name: "Krisengespräch", counts: false, key: "K" });
    const session = await save("session", { client_id: client.id, date: today(), kind_id: kind.id, entries: { [extra.id]: { label: "", text: "bleibt" } } });
    expect((await get("client", client.id)).session_count).toBe(0);
    await remove("session_field", extra.id);
    const texts = (await get("session", session.id)).texts ?? [];
    expect(texts[texts.length - 1]).toEqual({ label: "Träume", text: "bleibt" });
    expect((await failure(remove("session_kind", kind.id))).code).toBe("in_use");
    await remove("session", session.id);
    await remove("session_kind", kind.id);
  });

  it("sessions carry their own counting flags, older ones follow their kind", async () => {
    const client = await save("client", { first_name: "Zora", last_name: "Zählt", started_on: "" });
    const kind = await save("session_kind", { name: "Zähltest", counts: true, counts_session: true, key: "Z" });
    const counts = async () => { const c = await get("client", client.id); return [c.session_count, c.sitting_count]; };
    const old = await save("session", { client_id: client.id, date: "2026-11-02", kind_id: kind.id });
    expect([old.counts, old.counts_session]).toEqual([true, true]);
    const own = await save("session", { client_id: client.id, date: "2026-11-03", kind_id: kind.id, counts: false, counts_session: false });
    expect([own.counts, own.counts_session]).toEqual([false, false]);
    expect(await counts()).toEqual([1, 1]);
    await save("session", { counts_session: true }, own.id);
    expect(await counts()).toEqual([1, 2]);
    await save("session_kind", { counts: false, counts_session: false }, kind.id);
    expect(await counts()).toEqual([0, 1]);
    expect((await get("session", old.id)).counts).toBe(false);
    await save("session", { counts: null, counts_session: null }, own.id);
    expect(await counts()).toEqual([0, 0]);
    expect((await failure(save("session", { counts: "ja" as unknown as boolean }, own.id))).code).toBe("invalid");
  });

  it("has exactly one default mail template and a write-only SMTP password", async () => {
    const created = await save("mail_template", { name: "Förmlich", subject: "Rechnung ${nummer}", body: "${anrede}", body_cash: "${anrede}", is_default: true });
    const all = await list("mail_template");
    expect(all.filter((t) => t.is_default).map((t) => t.id)).toEqual([created.id]);
    expect((await failure(save("mail_template", { name: "Kaputt", subject: "x", body: "${gibtsnicht}", body_cash: "x" }))).code).toBe("invalid");
    await remove("mail_template", created.id);
    expect((await list("mail_template")).filter((t) => t.is_default)).toHaveLength(1);

    const p = await save("practice", { smtp_password: "geheim", smtp_host: "mail.example.at" });
    expect(p).toMatchObject({ smtp_password: "", smtp_password_set: true });
    expect(JSON.stringify(await get("practice"))).not.toContain("geheim");
    await call("smtp_test", { to: "ich@example.at" });
    expect((await failure(call("smtp_test", { to: "fehler@example.at" }))).code).toBe("smtp_failed");
    expect((await list("mail_log")).slice(0, 2).map((m) => [m.kind, m.ok])).toEqual([["test", false], ["test", true]]);
  });

  it("stores blobs and warns about the disk until acknowledged", async () => {
    const ref = await call("blob_put", { name: "logo.png", mime: "image/png", data: "aGk=" });
    expect(ref).toMatchObject({ name: "logo.png", mime: "image/png", size: 3 });
    expect(await call("blob_get", { id: ref.id })).toEqual({ data: "aGk=", mime: "image/png", name: "logo.png" });
    const check = await call("disk_check", {});
    expect(check.warnings.length).toBeGreaterThan(0);
    expect(check.acknowledged).toBe(false);
    expect((await call("disk_check_ack", {})).acknowledged).toBe(true);
  });
});

describe("devices and sync", () => {
  it("pairs a second device and then needs the server to finalise", async () => {
    await setup();
    expect((await call("sync_status", {})).state).toBe("off");
    expect((await failure(call("pairing_start", {}))).code).toBe("sync_off");
    expect((await call("sync_configure", { server_url: "http://127.0.0.1:8787" })).state).toBe("idle");

    const offer = await call("pairing_start", {});
    expect(offer.code.split("-")).toHaveLength(8);
    expect(offer.qr_svg.startsWith("<svg")).toBe(true);
    const state = await call("pairing_state", {});
    expect(state.state).toBe("confirm");
    expect(state.check_number).toMatch(/^\d{6}$/);
    expect((await call("pairing_confirm", { accept: true })).state).toBe("done");
    expect(await call("devices", {})).toHaveLength(2);

    const [client] = await list("client", { filter: "active" });
    const draft = await save("invoice", { client_id: client.id, date: today() });
    expect((await call("sync_status", {})).pending).toBeGreaterThan(0);
    expect((await call("sync_now", {})).pending).toBe(0);
    expect((await failure(call("sync_configure", { server_url: "http://offline.example:8787" }))).code).toBe("offline");
    expect((await call("sync_status", {})).server_url).toBe("http://127.0.0.1:8787");
    expect((await call("sync_configure", { server_url: "http://ausfall.example:8787" })).state).toBe("offline");
    const e = await failure(call("invoice_finalize", { id: draft.id }));
    expect(e).toEqual({ code: "offline_multi_device", message: "Zum Abschließen ist eine Verbindung zum Sync-Server nötig." });
    expect((await get("invoice", draft.id)).locked).toBe(false);
  });

  it("with sync configured, finalising needs the server even with one device", async () => {
    await setup();
    const [client] = await list("client", { filter: "active" });
    const draft = await save("invoice", { client_id: client.id, date: today() });
    await call("sync_configure", { server_url: "http://ausfall.example:8787" });
    expect((await failure(call("invoice_finalize", { id: draft.id }))).code).toBe("offline_multi_device");
    expect((await failure(call("invoice_send", { id: draft.id }))).code).toBe("offline_multi_device");
    await call("sync_configure", { server_url: "" });
    expect((await call("invoice_finalize", { id: draft.id })).locked).toBe(true);
    await call("invoice_export", { id: draft.id, filename: "x.pdf", encrypted: true });
  });

  it("a declined pairing ends as expired", async () => {
    await setup();
    await call("sync_configure", { server_url: "http://127.0.0.1:8787" });
    await call("pairing_start", {});
    expect((await call("pairing_confirm", { accept: false })).state).toBe("expired");
    await call("pairing_start", {});
    await call("pairing_cancel", {});
    expect((await failure(call("pairing_state", {}))).code).toBe("no_pairing");
    await call("pairing_cancel", {});
    expect(await call("devices", {})).toHaveLength(1);
  });

  it("joins an existing practice from a new device", async () => {
    const args = { server_url: "http://127.0.0.1:8787", code: "0123-4567-89AB-CDEF-GHJK-MNPQ-RSTV-WXYZ", passphrase: PASS, device_label: "Handy" };
    expect((await failure(call("pairing_join", { ...args, code: "0123-4567" }))).code).toBe("bad_pairing_code");
    mockConfig.joinDelay = 20;
    const joining = await call("pairing_join", args);
    expect(joining.state).toBe("confirm");
    expect(joining.check_number).toMatch(/^\d{6}$/);
    expect((await call("app_state", {})).stage).toBe("new");
    await new Promise((r) => setTimeout(r, 40));
    expect((await call("pairing_state", {})).state).toBe("done");
    expect(await call("app_state", {})).toMatchObject({ stage: "unlocked", device_label: "Handy" });
    expect((await call("devices", {})).filter((d) => d.this_device).map((d) => d.label)).toEqual(["Handy"]);
  });

  it("starts unlocked or locked on request and answers unknown commands with an error", async () => {
    mockReset({ stage: "locked" });
    expect((await call("app_state", {})).stage).toBe("locked");
    expect((await call("unlock", { passphrase: MOCK_PASSPHRASE })).stage).toBe("unlocked");
    const invoices: Invoice[] = await list("invoice");
    // Overdue is no status of its own: the demo's overdue invoice is "offen" with is_overdue.
    expect(new Set(invoices.map((i) => i.status))).toEqual(new Set(["entwurf", "offen", "bezahlt", "bar"]));
    expect(invoices.some((i) => i.is_overdue && i.is_open && i.status === "offen")).toBe(true);
    expect(invoices.some((i) => i.not_sent)).toBe(true);
    expect((await failure(mockCall("gibt_es_nicht", {}))).code).toBe("invalid");
  });
});

describe("data import (mock)", () => {
  it("previews without writing, keeps every row and leaves bad values out", async () => {
    await setup();
    const before = (await list("client")).length;
    const text = "Nachname;Vorname;E-Mail;Geburtsdatum\nImport;Ida;ida@example.at;5.3.83\nImport;Udo;kaputt;31.02.1990\n";
    const p = await call("import_preview", { kind: "clients", text });
    expect(p.mapping).toEqual(["last_name", "first_name", "email", "birth_date"]);
    expect([p.ok, p.failed]).toEqual([2, 0]);
    expect(p.rows[0].values.birth_date).toBe("1983-03-05");
    expect(p.rows[1].warnings.join(" ")).toMatch(/keine E-Mail-Adresse.*weggelassen.*kein Datum/);
    expect(p.rows[1].fields).toEqual(["email", "birth_date"]);
    expect((await list("client")).length).toBe(before);
    const r = await call("import_run", { kind: "clients", text });
    expect([r.created, r.skipped]).toEqual([2, 0]);
    expect((await list("client")).length).toBe(before + 2);
    expect((await call("import_preview", { kind: "clients", text })).failed).toBe(2);

    const fields = await list("session_field");
    const csv = `Kürzel\tDatum\tDauer\tNotiz\nIdIm\t01.03.2025\t50\t"Erste Zeile\nzweite"\nudim\t02.03.2025\t\tkurz\nNiemand\t03.03.2025\t\t\n`;
    const sp = await call("import_preview", { kind: "sessions", text: csv });
    expect(sp.mapping).toEqual(["client", "date", "minutes", `field:${fields[0].id}`]);
    expect(sp.rows.map((r) => r.line)).toEqual([2, 4, 5]);
    expect(sp.rows[2].errors[0]).toMatch(/nicht gefunden/);
    expect((await call("import_run", { kind: "sessions", text: csv })).created).toBe(2);
    const sessions = (await list("session")).filter((x) => x.date === "2025-03-01");
    expect(sessions[0].entries[fields[0].id].text).toBe("Erste Zeile\nzweite");

    const inv = "Klient;Rechnungsnummer;Datum;Betrag;Bezahlt am\nida@example.at;2025001;03.02.2025;95,00;10.02.2025\nImport Udo;2025002;04.02.2025;95;\n";
    expect((await call("import_preview", { kind: "invoices", text: inv })).ok).toBe(0);
    expect((await call("import_run", { kind: "invoices", text: inv.replace("ida@example.at", "Ida Import"), match_by: "name" })).created).toBe(2);
    const invoices = await list("invoice");
    const paid = invoices.find((i) => i.number === 2025001)!;
    expect([paid.finalized_at !== null, paid.paid_on]).toEqual([true, "2025-02-10"]);
    expect(invoices.find((i) => i.number === 2025002)!.paid_on).toBeNull();
  });
});

describe("data import with overwrite (mock)", () => {
  it("needs only the identifying column: clients by Kürzel, sessions by client + Nr., invoices by number", async () => {
    await setup();
    await call("import_run", { kind: "clients", text: "Nachname;Vorname;Kürzel\nImport;Ida;IDA1\n" });
    const text = "Kürzel;Telefon\nIDA1;0664 9\nXX99;1\n";
    expect((await call("import_preview", { kind: "clients", text })).problems[0]).toBe("Pflichtspalte fehlt: Nachname, Vorname");
    const p = await call("import_preview", { kind: "clients", text, overwrite: true });
    expect(p.fields.filter((f) => f.required).map((f) => f.name)).toEqual(["kuerzel"]);
    expect([p.ok, p.updated, p.failed]).toEqual([1, 1, 1]);
    expect(p.rows[1].errors[0]).toMatch(/Kürzel „XX99“ nicht gefunden.*Nachname, Vorname/);
    await call("import_run", { kind: "clients", text, overwrite: true });
    const ida = (await list("client")).find((c) => c.kuerzel === "IDA1")!;
    expect([ida.phone, ida.last_name]).toEqual(["0664 9", "Import"]);

    await call("import_run", { kind: "sessions", text: "Kürzel;Datum\nIDA1;10.02.2025\nIDA1;03.02.2025\n" });
    const sp = await call("import_preview", { kind: "sessions", text: "Kürzel;Nr;Dauer\nIDA1;2;45\nIDA1;5;50\n", overwrite: true });
    expect([sp.ok, sp.updated, sp.failed]).toEqual([1, 1, 1]);
    expect(sp.rows[1].errors[0]).toMatch(/Nr\. 5 .*nicht gefunden.*Datum/);
    await call("import_run", { kind: "sessions", text: "Kürzel;Nr;Dauer\nIDA1;2;45\n", overwrite: true });
    const mine = (await list("session")).filter((x) => x.client_id === ida.id);
    expect(mine.length).toBe(2);
    expect(mine.find((x) => x.date === "2025-02-10")!.minutes).toBe(45);

    await call("import_run", { kind: "invoices", text: "Kürzel;Rechnungsnummer;Rechnungsdatum;Betrag\nIDA1;9001;03.02.2025;90\n" });
    const r = await call("import_run", { kind: "invoices", text: "Rechnungsnummer;Bemerkung\n9001;neu\n", overwrite: true });
    expect([r.created, r.updated]).toEqual([0, 1]);
    const inv = (await list("invoice")).find((i) => i.number === 9001)!;
    expect([inv.remarks, inv.amount, inv.date, inv.finalized_at !== null]).toEqual(["neu", "90.00", "2025-02-03", true]);
  });
});

describe("word import (mock)", () => {
  it("parses patterns like the core", () => {
    const re = wordPattern("X_$kürzel_$datum[dd.mm.yyyy]") as RegExp;
    expect(re.exec("X_NiMu_05.03.2026")?.groups).toMatchObject({ short: "NiMu", day: "05", month: "03", year: "2026" });
    expect(re.exec("X_NiMu_5.3.2026")).toBeNull();
    expect(wordPattern("X_$datum")).toMatch(/\$kürzel/);
    expect(wordPattern("$kürzel*$datum")).toMatch(/fester Text/);
    expect(wordPattern("$kürzel_$datum[dd.mm]")).toMatch(/Jahr/);
  });

  it("needs a folder, previews without writing, then fills or makes sessions", async () => {
    await setup();
    const fields = await list("session_field");
    const args = { pattern: "X_$kürzel_$datum[dd.mm.yyyy]", field_id: fields[0].id };
    expect((await failure(call("import_word_preview", args))).code).toBe("invalid");
    const folder = await call("import_word_folder", {});
    expect(folder.old_format).toBe(1);
    const before = (await list("session")).length;
    const p = await call("import_word_preview", args);
    expect(p.ok).toBeGreaterThan(0);
    expect(p.rows.find((r) => r.file.endsWith(".doc"))!.errors[0]).toMatch(/docx/);
    expect((await list("session")).length).toBe(before);
    const r = await call("import_word_run", args);
    expect(r.created + r.filled).toBe(p.ok);
    expect((await call("import_word_preview", args)).ok).toBe(0);
  });
});

describe("delete all data (mock)", () => {
  it("needs the typed confirmation, keeps final invoices and their clients, resets settings on request", async () => {
    mockReset({ stage: "unlocked" });
    expect((await failure(call("delete_all_data", { confirm: "alles" }))).code).toBe("invalid");
    const invoices = await list("invoice");
    const finals = invoices.filter((i) => i.finalized_at);
    const keptClients = new Set(finals.map((i) => i.client_id));
    const clients = await list("client");
    const sessions = await list("session");
    await save("session_field", { label: "Eigenes Feld", position: 9 });
    await save("practice", { name: "Praxis Neu" });

    const r = await call("delete_all_data", { confirm: "ALLES LÖSCHEN" });
    expect(r).toEqual({
      clients: clients.length - keptClients.size, sessions: sessions.length, invoices: invoices.length - finals.length, mail_log: r.mail_log, supervisions: 3, trainings: 3,
      kept_clients: keptClients.size, kept_invoices: finals.length, settings: false,
    });
    expect(r.mail_log).toBeGreaterThan(0);
    expect(await list("session")).toHaveLength(0);
    expect((await list("invoice")).map((i) => i.id).sort()).toEqual(finals.map((i) => i.id).sort());
    expect(new Set((await list("client")).map((c) => c.id))).toEqual(keptClients);
    expect((await list("session_field")).some((f) => f.label === "Eigenes Feld")).toBe(true);

    const again = await call("delete_all_data", { confirm: "ALLES LÖSCHEN", settings: true });
    expect([again.clients, again.settings]).toEqual([0, true]);
    expect((await list("session_field")).some((f) => f.label === "Eigenes Feld")).toBe(false);
    expect((await list("session_kind")).length).toBeGreaterThan(0);
    const p = await get("practice");
    expect([p.name, p.letterhead, p.iban, p.default_fee]).toEqual(["Praxis Neu", "Praxis Neu", "", "0.00"]);
    expect((await call("app_state", {})).stage).toBe("unlocked");
  });
});

describe("session numbers, required/public fields, notes PDF (2026-12-08)", () => {
  it("numbers sessions per client, flags empty required fields and filters the notes PDF", async () => {
    await setup();
    const [first, second] = await list("session_field");
    await save("session_field", { required: true }, second.id);
    await save("session_field", { public: true }, first.id);
    const c = await save("client", { first_name: "Nina", last_name: "Muster", comment: "  vormittags " });
    expect(c.comment).toBe("vormittags");
    const late = await save("session", { client_id: c.id, date: "2026-11-20", entries: { [first.id]: { label: "", text: "OFFEN" } } });
    const early = await save("session", { client_id: c.id, date: "2026-11-05", entries: { [second.id]: { label: "", text: "GEHEIM" } } });
    expect(early.nr).toBe(1);
    expect((await get("session", late.id)).nr).toBe(2);
    expect(early.missing_fields).toEqual([]);
    expect(late.missing_fields).toEqual([second.id]);
    const all = await call("client_notes_pdf", { client_id: c.id, public_only: false });
    const pub = await call("client_notes_pdf", { client_id: c.id, public_only: true });
    const text = (b64: string) => new TextDecoder().decode(base64ToBytes(b64));
    expect(text(all.pdf)).toContain("GEHEIM");
    expect(text(pub.pdf)).toContain("OFFEN");
    expect(text(pub.pdf)).not.toContain("GEHEIM");
  });
});

describe("invoices and sessions (mock, 2026-12-08)", () => {
  beforeEach(setup);

  it("takes the invoice kind from the session kind, links sessions to drafts, counts overdue as open", async () => {
    const client = await save("client", { first_name: "Vera", last_name: "Versuch", email: "vera@example.at", started_on: today() });
    const other = await save("client", { first_name: "Paul", last_name: "Probe", started_on: today() });
    const kinds = await list("session_kind");
    expect(kinds.map((k) => [k.key, k.invoice_kind])).toEqual([["P", "T"], ["E", "E"], ["A", "A"], ["T", "T"]]);
    const phone = kinds.find((k) => k.key === "T")!;
    expect((await save("session_kind", { invoice_kind: "A" }, phone.id)).invoice_kind).toBe("A");
    expect((await failure(save("session_kind", { invoice_kind: "X" as never }, phone.id))).code).toBe("invalid");

    const session = await save("session", { client_id: client.id, date: today(), minutes: 50, kind_id: phone.id });
    expect((await call("invoice_defaults", { client_id: client.id, session_id: session.id, kind: "T" })).kind).toBe("A");
    const draft = await save("invoice", { client_id: client.id });
    expect(draft).toMatchObject({ kind: "T", session_id: null, session_kind_label: null });
    const linked = await save("invoice", { session_id: session.id }, draft.id);
    expect(linked).toMatchObject({ kind: "A", session_id: session.id, session_kind_label: "Telefonat" });
    expect(linked).toMatchObject({ service: "Telefonat / Sonstiges", extra_text: "", print_svnr: false, print_address: true, service_label: "Telefonat / Sonstiges" });
    // Since 0.2.2 a later change of the kind leaves the invoice alone (self-contained).
    await save("session_kind", { invoice_kind: "E", name: "Anders" }, phone.id);
    expect(await get("invoice", draft.id)).toMatchObject({ kind: "A", service: "Telefonat / Sonstiges" });
    const theirs = await save("session", { client_id: other.id, date: today(), minutes: 50 });
    expect((await failure(save("invoice", { session_id: theirs.id }, draft.id))).code).toBe("invalid");
    const second = await save("invoice", { client_id: client.id });
    expect((await failure(save("invoice", { session_id: session.id }, second.id))).code).toBe("invalid");
    expect((await save("invoice", { session_id: null }, draft.id))).toMatchObject({ kind: "A", session_id: null });
    // Linked again: prefilled anew from the session's kind; what the same save sets wins.
    expect(await save("invoice", { session_id: session.id, extra_text: "Eigener Text" }, draft.id))
      .toMatchObject({ kind: "E", service: "Anders", extra_text: "Eigener Text" });
    expect((await failure(save("invoice", { extra_text: "${unbekannt}" }, draft.id))).code).toBe("invalid");
    // Without a session: the built-in wording of the kind.
    expect(await call("invoice_defaults", { client_id: client.id, kind: "A" })).toMatchObject({ service: "Ausfallhonorar", extra_text: "" });

    const old = await save("invoice", { client_id: client.id, date: addDays(today(), -60), due_on: addDays(today(), -46) });
    const fin = await call("invoice_finalize", { id: old.id });
    expect(fin).toMatchObject({ status: "offen", is_open: true, is_overdue: true });
    expect((await list("invoice", { filter: "open" })).map((i) => i.id)).toContain(old.id);
  });

  it("'Als Mail öffnen' finalises and counts as sent", async () => {
    const client = await save("client", { first_name: "Vera", last_name: "Versuch", email: "vera@example.at", started_on: today() });
    const draft = await save("invoice", { client_id: client.id });
    const opened = await call("invoice_mail_open", { id: draft.id });
    expect(opened).toMatchObject({ locked: true, sent_to: "vera@example.at", not_sent: false });
    expect(opened.sent_at).not.toBeNull();
    const [log] = await list("mail_log");
    expect(log).toMatchObject({ invoice_id: draft.id, kind: "rechnung", ok: true, via: "program" });
    expect((await failure(call("invoice_mail_open", { id: draft.id }))).code).toBe("already_sent");
    await call("invoice_mail_open", { id: draft.id, again: true });
    expect((await list("mail_log")).filter((l) => l.invoice_id === draft.id)).toHaveLength(2);
  });

  it("sends again only with 'again', takes the edited text, appends the signature", async () => {
    await save("practice", { mail_signature: "Maria Muster\r\nPsychotherapeutin\n" });
    const client = await save("client", { first_name: "Vera", last_name: "Versuch", email: "vera@example.at", started_on: today() });
    const draft = await save("invoice", { client_id: client.id });
    const preview = await call("invoice_mail_preview", { id: draft.id });
    expect(preview.body.endsWith("\n\n-- \nMaria Muster\nPsychotherapeutin")).toBe(true);
    expect((await failure(call("invoice_send", { id: draft.id, subject: " ", body: "x" }))).code).toBe("invalid");
    const sent = await call("invoice_send", { id: draft.id, subject: "Ihre Rechnung", body: "Hallo" });
    expect((await list("mail_log"))[0]).toMatchObject({ subject: "Ihre Rechnung", ok: true });
    expect((await failure(call("invoice_send", { id: draft.id }))).code).toBe("already_sent");
    const again = await call("invoice_send", { id: draft.id, again: true });
    expect(again.number).toBe(sent.number);
    expect((await list("mail_log")).filter((l) => l.invoice_id === draft.id)).toHaveLength(2);
    expect((await call("invoice_mail_preview", { id: draft.id })).body).toBe(preview.body);
    await save("practice", { mail_signature: "" });
  });
});

describe("running number over all sessions", () => {
  it("total_nr counts the whole practice, oldest first, and is not stored", async () => {
    await setup();
    const mk = async (n: string) => (await save("client", { first_name: n, last_name: "Test" })).id;
    const [a, b] = [await mk("A"), await mk("B")];
    const s3 = await save("session", { client_id: a, date: "2026-03-01" });
    const s1 = await save("session", { client_id: b, date: "2026-01-01" });
    const s2 = await save("session", { client_id: a, date: "2026-02-01" });
    const all = await Promise.all([s1, s2, s3].map((x) => get("session", x.id)));
    expect(all.map((x) => x.total_nr)).toEqual([1, 2, 3]);
    expect((await get("session", s3.id)).total_nr).toBe(3);
    expect((await save("session", { total_nr: 99 } as never, s3.id)).total_nr).toBe(3);
  });
});

describe("optional modules: supervisions and trainings (mock)", () => {
  it("is off by default, checks the settings and keeps the records when switched off", async () => {
    mockReset({ stage: "unlocked" });
    const p = await get("practice");
    expect([p.supervision_active, p.training_active, p.supervision_period, p.supervision_hours]).toEqual([false, false, "year", null]);
    expect((await failure(save("practice", { supervision_period: "x" as never }))).code).toBe("invalid");
    expect((await failure(save("practice", { trainings_needed: 3, trainings_until: null }))).code).toBe("invalid");
    expect((await failure(save("practice", { trainings_until: "2027-01-01", trainings_from: "2028-01-01" }))).code).toBe("invalid");
    const on = await save("practice", { supervision_active: true, supervision_hours: 37.5, training_active: true, trainings_needed: 4, trainings_until: "2027-06-30" });
    expect([on.supervision_hours, on.trainings_needed]).toEqual([37.5, 4]);
    const off = await save("practice", { supervision_active: false, training_active: false });
    expect([off.supervision_hours, off.trainings_until]).toEqual([37.5, "2027-06-30"]);
    expect((await list("supervision")).length).toBe(3);
  });

  it("validates supervisions and lets them outlive their session", async () => {
    mockReset({ stage: "unlocked" });
    const [session] = await list("session");
    const sup = await save("supervision", { supervisor: " Dr. Test ", date: "2026-12-01", hours: 1.5, session_id: session.id });
    expect([sup.supervisor, sup.hours, sup.session_id, sup.session_date]).toEqual(["Dr. Test", 1.5, session.id, session.date]);
    expect(sup.client_name).toBeTruthy();
    for (const bad of [{ supervisor: " " }, { hours: 0 }, { hours: 25 }, { hours: 1.255 }, { date: "x" }, { session_id: "gibts-nicht" }]) {
      expect((await failure(save("supervision", { supervisor: "X", date: "2026-12-01", ...bad } as never))).code, JSON.stringify(bad)).toBe("invalid");
    }
    await remove("session", session.id);
    const kept = await get("supervision", sup.id);
    expect([kept.session_id, kept.session_date, kept.hours]).toEqual([null, null, 1.5]);
    await remove("supervision", sup.id);
    expect((await failure(remove("supervision", sup.id))).code).toBe("not_found");
  });

  it("trainings need a title, keep their files and are listed newest first", async () => {
    mockReset({ stage: "unlocked" });
    expect((await failure(save("training", { title: " " }))).code).toBe("invalid");
    expect((await failure(save("training", { title: "X", ects: 0 }))).code).toBe("invalid");
    const file = await call("blob_put", { name: "z.pdf", mime: "application/pdf", data: "aGFsbG8=", purpose: "file" });
    const t = await save("training", { title: "Kurs", date: "2026-12-05", ects: 2.5, files: [file] });
    expect([t.ects, t.files[0].name]).toEqual([2.5, "z.pdf"]);
    const dates = (await list("training")).map((x) => x.date);
    expect(dates).toEqual([...dates].sort().reverse());
    expect((await save("training", { files: [] }, t.id)).files).toEqual([]);
  });
});

describe("final invoices: editing and retention (as the core)", () => {
  const client = (extra: object = {}) => save("client", { first_name: "Nina", last_name: "Geheim", email: "nina@example.at", ...extra });
  const final = async (fields: object): Promise<Invoice> => call("invoice_finalize", { id: (await save("invoice", fields)).id });

  it("edits a final invoice until it is sent and keeps every PDF", async () => {
    await setup();
    const c = await client();
    const i = await final({ client_id: c.id, date: "2026-03-05" });
    expect(i.versions).toEqual([]);
    const before = (await call("invoice_pdf", { id: i.id })).pdf;
    const e = await call("invoice_edit", { id: i.id, fields: { amount: "80.00" } });
    expect([e.amount, e.number, e.locked, e.imported, e.versions?.map((v) => v.current)]).toEqual(["80.00", i.number, true, false, [false, true]]);
    expect((await call("blob_get", { id: e.versions![0].id })).data).toBe(before);
    expect((await failure(call("invoice_edit", { id: i.id, fields: { date: "2025-03-05" } }))).code).toBe("invalid");
    expect((await failure(save("invoice", { amount: "1.00" }, i.id))).code).toBe("invoice_locked");
    await save("practice", { smtp_host: "mail.example.at", sender_email: "praxis@example.at" });
    const sent = await call("invoice_send", { id: i.id });
    expect(sent.versions?.map((v) => v.sent)).toEqual([false, true]);
    expect((await failure(call("invoice_edit", { id: i.id, fields: {} }))).code).toBe("already_sent");
  });

  it("destroys a client 10 years after the last session and keeps the invoices anonymised", async () => {
    await setup();
    const c = await client();
    const before = (await list("invoice")).length;
    const x = await save("session", { client_id: c.id, date: addDays(today(), -366 * 10) });
    const i = await final({ client_id: c.id, session_id: x.id, remarks: "privat" });
    const young = await save("session", { client_id: c.id, date: addDays(today(), -365 * 9) });
    const args = { client_id: c.id, confirm: "VERNICHTEN" };
    expect((await get("client", c.id)).retention_over).toBe(false);
    expect((await failure(call("client_destroy", args))).code).toBe("retention");
    await remove("session", young.id);
    expect((await get("client", c.id)).retention_over).toBe(true);
    expect((await failure(call("client_destroy", { ...args, confirm: "ja" }))).code).toBe("invalid");
    expect(await call("client_destroy", args)).toEqual({ sessions: 1, invoices: 1, drafts: 0, mail_log: 0 });
    expect((await list("client")).some((y) => y.id === c.id)).toBe(false);
    const left = (await list("invoice")).find((y) => y.id === i.id)!;
    expect((await list("invoice")).length).toBe(before + 1);
    expect([left.client_name, left.client_id, left.remarks, left.number, left.amount, left.anonymized]).toEqual(["anonymisiert", "", "", i.number, i.amount, true]);
    expect((await failure(call("invoice_pdf", { id: i.id }))).code).toBe("anonymized");
  });
});
