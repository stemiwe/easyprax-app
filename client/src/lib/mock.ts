// In-browser stand-in for the Rust core: every command of `Commands` (api.ts), in memory only, so the whole UI
// runs with `npm run dev` in a plain browser. Nothing is stored anywhere; a reload starts again at stage "new"
// (or at `?mock=unlocked` / `?mock=locked` with the demo passphrase below). Errors are thrown as {code, message}
// like the real core does.
//
// Demo switches (mock only):
// - a client e-mail or test address containing "fehler" makes the SMTP send fail,
// - a sync server URL containing "offline" is refused as unreachable; one containing "ausfall" is accepted and then down,
// - any complete pairing code is accepted; recovery keys need a valid checksum (MOCK_RECOVERY_KEY always works).
// - `?update=0.2.0` offers that version as an update ("Nach Updates suchen"); `?update=offline` makes the check fail.

import type {
  ApiError, Appointment, AppState, BlobRef, Client, DeleteAllResult, Device, DiskCheck, DiskWarning, Id, ImportMatchBy, ImportPreview, ImportRow, Invoice, InvoiceDefaults, InvoiceKind,
  MeetRoom, PaymentPreview, PaymentRow, WordPreview, WordRow,
  MailLog, MailPreview, MailTemplate, PairingOffer, PairingState, PaymentMethod, Practice, RecordType, RecoveryInfo,
  Session, SessionDuration, SessionField, SessionKind, Supervision, Training, SyncStatus, UpdateChannel, UpdateCheck, UpdateStatus, DestroyResult, InvoiceVersion
} from "./api";
import { addDays, bytesToBase64, formatDate, formatMoney, today } from "./format";
import { GROUP_LENGTH, PAIRING_GROUPS, RECOVERY_GROUPS, normalizeKeyText } from "./recovery";
import woerterRaw from "../../crates/core/src/woerter.txt?raw";
import { INVOICE_KINDS, PAYMENT_METHODS, cleanIcd, derivedKuerzel, fill, unknownVariables, NAMES, PASSWORD_NAMES } from "./texts";
import { dictationCall } from "./mock-dictation";
import { compareVersions } from "./update";
import { formatUnits, hasTwoPlaces, parseUnits, timesUnits, unitsHundredths, unitsMinutes } from "./units";

export const MOCK_PASSPHRASE = "demo-passphrase-2026";
export const MOCK_VERSION = "0.1.0-mock";

/** Timings in ms; tests set them to 0. */
export const mockConfig = { delay: 40, unlockDelay: 700, pairingDelay: 5000, joinDelay: 4000, syncDelay: 600 };

// ---------- small helpers ----------

function fail(code: string, message: string): never {
  const e: ApiError = { code, message };
  throw e;
}

function randomBytes(n: number): Uint8Array {
  const out = new Uint8Array(n);
  crypto.getRandomValues(out);
  return out;
}

let lastMs = 0;
/** UUIDv7: 48 bit time, then random; strictly increasing within this page. */
function uuid7(): Id {
  let ms = Date.now();
  if (ms <= lastMs) ms = lastMs + 1;
  lastMs = ms;
  const b = randomBytes(16);
  for (let i = 5; i >= 0; i--) { b[i] = ms % 256; ms = Math.floor(ms / 256); }
  b[6] = (b[6] & 0x0f) | 0x70;
  b[8] = (b[8] & 0x3f) | 0x80;
  const h = [...b].map((x) => x.toString(16).padStart(2, "0")).join("");
  return `${h.slice(0, 8)}-${h.slice(8, 12)}-${h.slice(12, 16)}-${h.slice(16, 20)}-${h.slice(20)}`;
}

const nowIso = () => new Date().toISOString();
const sleep = (ms: number) => (ms > 0 ? new Promise<void>((r) => setTimeout(r, ms)) : Promise.resolve());
const clone = <T>(v: T): T => (v === undefined ? v : (JSON.parse(JSON.stringify(v)) as T));
const money = (n: number) => n.toFixed(2);
/** A number of units with at most two decimals between 0.01 and `max`. */
const validUnits = (u: unknown, max: number): u is number => typeof u === "number" && hasTwoPlaces(u) && u >= 0.005 && u <= max + 0.005;

// ---------- Crockford Base32 with a 3-byte checksum (shape of the real recovery key; the checksum is the mock's own) ----------

const B32 = "0123456789ABCDEFGHJKMNPQRSTVWXYZ";

function b32encode(bytes: Uint8Array): string {
  let bits = 0, value = 0, out = "";
  for (const byte of bytes) {
    value = (value << 8) | byte; bits += 8;
    while (bits >= 5) { out += B32[(value >>> (bits - 5)) & 31]; bits -= 5; }
    value &= (1 << bits) - 1;
  }
  if (bits) out += B32[(value << (5 - bits)) & 31];
  return out;
}

function b32decode(text: string): Uint8Array | null {
  let bits = 0, value = 0;
  const out: number[] = [];
  for (const c of text) {
    const v = B32.indexOf(c);
    if (v < 0) return null;
    value = (value << 5) | v; bits += 5;
    if (bits >= 8) { out.push((value >>> (bits - 8)) & 255); bits -= 8; }
    value &= (1 << bits) - 1;
  }
  return new Uint8Array(out);
}

function checksum(bytes: Uint8Array): Uint8Array {
  let h = 0x811c9dc5;
  for (const b of bytes) { h ^= b; h = Math.imul(h, 0x01000193) >>> 0; }
  return new Uint8Array([h >>> 16 & 255, h >>> 8 & 255, h & 255]);
}

function keyGroups(key: Uint8Array): string[] {
  const text = b32encode(new Uint8Array([...key, ...checksum(key)]));
  const out: string[] = [];
  for (let i = 0; i < text.length; i += GROUP_LENGTH) out.push(text.slice(i, i + GROUP_LENGTH));
  return out;
}

/** A recovery key the mock always accepts (key bytes 0…31). */
export const MOCK_RECOVERY_KEY = keyGroups(Uint8Array.from({ length: 32 }, (_, i) => i)).join("-");
export const MOCK_PRACTICE_ID = "018f3a2e-7c1b-7d4e-9a6f-3b2c1d0e4f5a";

function checkRecoveryKey(input: string): { ok: boolean; bad_group: number | null } {
  const text = normalizeKeyText(input);
  for (let g = 0; g < RECOVERY_GROUPS; g++) {
    const group = text.slice(g * GROUP_LENGTH, (g + 1) * GROUP_LENGTH);
    if (group.length < GROUP_LENGTH || [...group].some((c) => !B32.includes(c))) return { ok: false, bad_group: g };
  }
  if (text.length !== RECOVERY_GROUPS * GROUP_LENGTH) return { ok: false, bad_group: null };
  const bytes = b32decode(text);
  if (!bytes || bytes.length !== 35) return { ok: false, bad_group: null };
  const sum = checksum(bytes.subarray(0, 32));
  return { ok: sum.every((b, i) => b === bytes[32 + i]), bad_group: null };
}

// ---------- a small valid PDF (one or more A4 pages of text, Helvetica) ----------

interface PdfLine { text: string; size?: number; bold?: boolean; gap?: number; x?: number }

function pdfString(text: string): string {
  let out = "";
  for (const ch of text) {
    let code = ch.charCodeAt(0);
    if (ch === "€") code = 0x80;
    else if (ch === "–") code = 0x96;
    else if (ch === "„") code = 0x84;
    else if (ch === "“") code = 0x93;
    else if (ch === "…") code = 0x85;
    if (ch === "(" || ch === ")" || ch === "\\") out += `\\${ch}`;
    else if (code >= 32 && code < 127) out += ch;
    else if (code < 256) out += `\\${code.toString(8).padStart(3, "0")}`;
    else out += "?";
  }
  return out;
}

export function mockPdf(lines: PdfLine[]): string {
  const pages: string[] = [];
  let y = 790, content = "";
  for (const line of lines) {
    const size = line.size ?? 11;
    y -= (line.gap ?? 0) + size * 1.15 + 4;
    if (y < 60) { pages.push(content); content = ""; y = 790 - size * 1.15 - 4; }
    content += `BT /${line.bold ? "F2" : "F1"} ${size} Tf ${line.x ?? 60} ${y.toFixed(1)} Td (${pdfString(line.text)}) Tj ET\n`;
  }
  pages.push(content);
  const objects: string[] = [];
  const kids = pages.map((_, i) => `${5 + i * 2} 0 R`).join(" ");
  objects[1] = "<< /Type /Catalog /Pages 2 0 R >>";
  objects[2] = `<< /Type /Pages /Kids [${kids}] /Count ${pages.length} >>`;
  objects[3] = "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>";
  objects[4] = "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica-Bold /Encoding /WinAnsiEncoding >>";
  pages.forEach((stream, i) => {
    objects[5 + i * 2] = `<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Contents ${6 + i * 2} 0 R /Resources << /Font << /F1 3 0 R /F2 4 0 R >> >> >>`;
    objects[6 + i * 2] = `<< /Length ${stream.length} >>\nstream\n${stream}endstream`;
  });
  let pdf = "%PDF-1.4\n";
  const offsets: number[] = [];
  for (let n = 1; n < objects.length; n++) { offsets[n] = pdf.length; pdf += `${n} 0 obj\n${objects[n]}\nendobj\n`; }
  const xref = pdf.length;
  pdf += `xref\n0 ${objects.length}\n0000000000 65535 f \n`;
  for (let n = 1; n < objects.length; n++) pdf += `${String(offsets[n]).padStart(10, "0")} 00000 n \n`;
  pdf += `trailer\n<< /Size ${objects.length} /Root 1 0 R >>\nstartxref\n${xref}\n%%EOF\n`;
  return bytesToBase64(Uint8Array.from(pdf, (c) => c.charCodeAt(0)));
}

function fakeQr(seed: string): string {
  // Looks like a QR code, is none: the real one comes from the core.
  let h = 2166136261;
  const next = () => { h ^= h << 13; h ^= h >>> 17; h ^= h << 5; h >>>= 0; return h; };
  for (const c of seed) { h ^= c.charCodeAt(0); h = Math.imul(h, 16777619) >>> 0; }
  const n = 29;
  let rects = "";
  const finder = (x: number, y: number) =>
    `<rect x="${x}" y="${y}" width="7" height="7"/><rect x="${x + 1}" y="${y + 1}" width="5" height="5" fill="#fff"/><rect x="${x + 2}" y="${y + 2}" width="3" height="3"/>`;
  const inFinder = (x: number, y: number) => (x < 8 && y < 8) || (x >= n - 8 && y < 8) || (x < 8 && y >= n - 8);
  for (let y = 0; y < n; y++) for (let x = 0; x < n; x++) if (!inFinder(x, y) && next() % 2) rects += `<rect x="${x}" y="${y}" width="1" height="1"/>`;
  return `<svg xmlns="http://www.w3.org/2000/svg" viewBox="-2 -2 ${n + 4} ${n + 4}" shape-rendering="crispEdges"><rect x="-2" y="-2" width="${n + 4}" height="${n + 4}" fill="#fff"/><g fill="#000">${rects}${finder(0, 0)}${finder(n - 7, 0)}${finder(0, n - 7)}</g></svg>`;
}

// ---------- state ----------

type Stored<T> = T & { _send_failed?: boolean; _imported?: boolean };
type Tables = {
  session_field: Map<Id, SessionField>; session_kind: Map<Id, SessionKind>; session_duration: Map<Id, SessionDuration>; mail_template: Map<Id, MailTemplate>;
  client: Map<Id, Client>; session: Map<Id, Session>; invoice: Map<Id, Stored<Invoice>>; appointment: Map<Id, Appointment>; meet_room: Map<Id, MeetRoom>;
  mail_log: Map<Id, MailLog>; supervision: Map<Id, Supervision>; training: Map<Id, Training>;
};

interface MockState {
  stage: AppState["stage"];
  passphrase: string;
  device_label: string;
  auto_lock_minutes: number;
  last_touch: number;
  practice_id: Id;
  recovery: string[] | null;
  confirm: number[];
  pending_practice_name: string;
  practice: Practice | null;
  smtp_password: string;
  t: Tables;
  blobs: Map<Id, { data: string; mime: string; name: string }>;
  refs: Map<Id, BlobRef>;
  devices: Device[];
  epoch: number;
  last_backup: string | null;
  meet_enabled: boolean;
  sync: { server_url: string; last_sync: string | null; pending: number; syncing: boolean };
  pairing: { state: PairingState["state"]; check_number: string; expires: number; timer: ReturnType<typeof setTimeout> | null } | null;
  disk: DiskCheck;
  clipboard_timer: ReturnType<typeof setTimeout> | null;
}

const DISK_WARNINGS: DiskWarning[] = [
  {
    kind: "swap",
    title: "Die Auslagerungsdatei (Swap) ist nicht verschlüsselt",
    detail: "Teile des Arbeitsspeichers können unverschlüsselt auf der Festplatte landen. Swap auf ein verschlüsseltes Laufwerk legen oder zram verwenden (Demo-Hinweis des Mock-Kerns).",
  },
  {
    kind: "hibernation",
    title: "Ruhezustand schreibt den Arbeitsspeicher unverschlüsselt auf die Festplatte",
    detail: "Den Ruhezustand (Hibernate) abschalten oder ein verschlüsseltes Swap-Laufwerk dafür einrichten. Bereitschaft (Standby) ist davon nicht betroffen.",
  },
];

function emptyTables(): Tables {
  return { session_field: new Map(), session_kind: new Map(), session_duration: new Map(), mail_template: new Map(), client: new Map(), session: new Map(), invoice: new Map(), appointment: new Map(), meet_room: new Map(), mail_log: new Map(), supervision: new Map(), training: new Map() };
}

function freshState(): MockState {
  return {
    stage: "new", passphrase: "", device_label: "", auto_lock_minutes: 15, last_touch: Date.now(), practice_id: "",
    recovery: null, confirm: [], pending_practice_name: "", practice: null, smtp_password: "", t: emptyTables(),
    blobs: new Map(), refs: new Map(), devices: [], epoch: 1, last_backup: null, meet_enabled: false,
    sync: { server_url: "", last_sync: null, pending: 0, syncing: false }, pairing: null,
    disk: { warnings: clone(DISK_WARNINGS), acknowledged: false, supported: true }, clipboard_timer: null,
  };
}

let s: MockState = freshState();
/** Word import (mock): whether a folder was "chosen"; its files are made up from the demo clients. */
let wordFolder = false;

/** Start again; `stage` "unlocked" or "locked" skips the setup with demo data and MOCK_PASSPHRASE. */
export function mockReset(opts: { stage?: "new" | "locked" | "unlocked" } = {}): void {
  mockUpdate.offer = null;
  mockUpdate.rcOffer = null;
  mockUpdate.channel = "stable";
  mockAppVersion = MOCK_VERSION;
  mockUpdate.fail = "";
  mockUpdate.installable = true;
  upd = { phase: "idle", downloaded: 0, total: null, error: "" };
  updPending = null;
  if (s.pairing?.timer) clearTimeout(s.pairing.timer);
  if (s.clipboard_timer) clearTimeout(s.clipboard_timer);
  s = freshState();
  if (opts.stage && opts.stage !== "new") {
    s.passphrase = MOCK_PASSPHRASE;
    s.device_label = "Laptop Praxis";
    s.practice_id = MOCK_PRACTICE_ID;
    seed("Praxis Muster");
    s.stage = opts.stage;
  }
}

function seed(practiceName: string): void {
  const t = today();
  s.practice = {
    id: uuid7(), name: practiceName,
    letterhead: `${practiceName}\nMag.a Maria Muster\nPsychotherapeutin (Systemische Familientherapie)\nMusterstraße 1/2, 1020 Wien\npraxis@example.at`,
    registration_note: "Eingetragen in die Psychotherapeut:innenliste des Bundesministeriums", status: "registered",
    therapy_method: "Systemische Familientherapie",
    vat_note: "Diese Leistung ist gemäß § 6 Abs. 1 Z 19 UStG steuerbefreit.",
    account_holder: "Maria Muster", iban: "AT00 0000 0000 0000 0000", bic: "XXXXATWW",
    minutes_per_unit: 50, default_fee: "90.00", terminology: "K", logo: null, signature: null,
    signature_align: "left", invoice_font: "DejaVu Sans", session_measure: "units",
    page_size_clients: 100, page_size_sessions: 100, page_size_invoices: 100,
    text_transfer: "Bitte überweisen Sie den Betrag nach Erhalt der Rechnung auf folgendes Konto:",
    text_cash: "Betrag dankend erhalten.", invoice_text: "", invoice_password_pattern: "", payment_term_days: 14,
    show_diagnosis: true, invoice_qr: false, show_due_date: true, uid: "", sender_name: practiceName, sender_email: "rechnungen@example.at", mail_copy: false,
    smtp_host: "mail.example.at", smtp_port: 587, smtp_security: "starttls", smtp_user: "rechnungen@example.at", smtp_password: "",
    mail_signature: "",
    supervision_active: false, supervision_hours: null, supervision_period: "year",
    training_active: false, trainings_needed: null, trainings_until: null, trainings_from: null,
  };
  s.smtp_password = "demo";
  s.devices = [{ id: uuid7(), label: s.device_label || "Dieses Gerät", role: "admin", this_device: true, added_at: nowIso(), revoked: false, version: mockAppVersion, outdated: false }];

  const field = (label: string, position: number, extra: Partial<SessionField> = {}) => { const f: SessionField = { id: uuid7(), label, position, public: false, required: false, ...extra }; s.t.session_field.set(f.id, f); return f; };
  // Defaults of a new practice as in the Django app and the core: four fields, four kinds.
  // Demo only: one public and one required field, so the notes PDF and the documentation check have something to show.
  field("Thema / Anliegen", 1, { public: true });
  const f1 = field("Verlauf", 2, { required: true }), f2 = field("Interventionen", 3), f3 = field("Vereinbarungen / nächste Schritte", 4);
  const kind = (name: string, label: string, counts: boolean, counts_session: boolean, position: number, key: string) => {
    const k: SessionKind = { id: uuid7(), name, label, counts, counts_session, position, key, invoice_text: "", invoice_diagnosis: false, invoice_kind: kindOfName(name) };
    s.t.session_kind.set(k.id, k); return k;
  };
  const kTherapy = kind("Psychotherapie", "Psychotherapie", true, true, 1, "P"), kFirst = kind("Erstgespräch", "Erstgespräch", false, true, 2, "E");
  const kCancel = kind("Ausfall / Absage", "Ausfall", false, false, 3, "A");
  kind("Telefonat / Sonstiges", "Telefonat", false, true, 4, "T");
  for (const [i, [units, minutes]] of [[1, 50], [2, 100]].entries()) {
    const d: SessionDuration = { id: uuid7(), units, minutes, fee: null, position: i + 1 };
    s.t.session_duration.set(d.id, d);
  }

  const template = (name: string, informal: boolean, is_default: boolean, body: string, body_cash: string) => {
    const m: MailTemplate = { id: uuid7(), name, subject: "Rechnung {nummer} vom {datum}", body, body_cash, informal, is_default };
    s.t.mail_template.set(m.id, m);
    return m;
  };
  template("Sie", false, true,
    "{anrede},\n\nanbei erhalten Sie die Honorarnote für die Therapieeinheit vom {datum}.\nIch bitte Sie, den Rechnungsbetrag nach Erhalt per Überweisung zu begleichen. Bitte geben Sie die Rechnungsnummer an, damit Ihre Zahlung eindeutig zugeordnet werden kann.\n\nHerzlichen Dank.\n\nViele Grüße",
    "{anrede},\n\nim Anhang finden Sie die Rechnung für die Einheit vom {datum}.\n\nBetrag dankend erhalten.\n\nViele Grüße");
  const du = template("Du", true, false,
    "{anrede},\n\nanbei die Honorarnote für unsere Einheit vom {datum}.\nBitte überweise den Betrag nach Erhalt und gib die Rechnungsnummer an, damit ich die Zahlung zuordnen kann.\n\nDanke und liebe Grüße",
    "{anrede},\n\nim Anhang die Rechnung für unsere Einheit vom {datum}.\n\nBetrag dankend erhalten.\n\nLiebe Grüße");

  const client = (c: Partial<Client>) => {
    const full: Client = {
      id: uuid7(), first_name: "", last_name: "", title_pre: "", title_post: "", gender: "", salutation: "", email: "",
      street: "", zip_code: "", city: "", phone: "", occupation: "", birth_date: null, svnr: "", insurer: "", diagnosis: "",
      invoice_diagnosis: "", fee: null, pays_cash: false, mail_template_id: null, started_on: addDays(t, -200), closed: false, files: [],
      invoice_password: randomPassword(), created_at: nowIso(), kuerzel: "", comment: "", medical_files: [], medical_seen: false, client_info: "", ...c,
    };
    if (!full.kuerzel) full.kuerzel = derivedKuerzel(full.first_name, full.last_name);
    s.t.client.set(full.id, full);
    return full;
  };
  const nina = client({ first_name: "Nina", last_name: "Muster", title_pre: "Mag.", gender: "F", email: "nina.muster@example.at", street: "Beispielgasse 3/7", zip_code: "1070", city: "Wien", phone: "+43 660 0000001", occupation: "Lehrerin", birth_date: "1990-03-05", svnr: "1234", insurer: "ÖGK", diagnosis: "F32.1, F41.1", medical_seen: true,
    client_info: "Absagen bitte bis 24 Stunden vorher, sonst wird der Termin verrechnet.\n\nIn Krisen: Telefonseelsorge 142 (rund um die Uhr)." });
  const paul = client({ first_name: "Paul", last_name: "Beispiel", gender: "M", email: "paul.beispiel@example.at", city: "Wien", zip_code: "1020", fee: "110.00", insurer: "BVAEB", diagnosis: "F43.2", mail_template_id: du.id, started_on: addDays(t, -120), comment: "Bevorzugt Termine am Vormittag." });
  const kim = client({ first_name: "Kim", last_name: "Probe", gender: "N", phone: "+43 660 0000003", pays_cash: true, fee: "80.00", started_on: addDays(t, -60) });
  const ada = client({ first_name: "Ada", last_name: "Vorlage", gender: "F", email: "ada.vorlage@example.at", insurer: "SVS", started_on: addDays(t, -500), closed: true });

  const session = (c: Client, daysAgo: number, k: SessionKind | null, texts: [SessionField, string][]) => {
    const at = nowIso();
    const x: Session = {
      id: uuid7(), client_id: c.id, date: addDays(t, -daysAgo), minutes: 50, units: 1, kind_id: k?.id ?? null, files: [],
      entries: Object.fromEntries(texts.map(([f, text]) => [f.id, { label: f.label, text }])), created_at: at, updated_at: at,
    };
    s.t.session.set(x.id, x);
    return x;
  };
  session(nina, 44, kFirst, [[f1, "Erstgespräch: Anliegen und Rahmen besprochen (erfundener Demo-Text)."]]);
  const sNina1 = session(nina, 30, kTherapy, [[f1, "Schlaf weiterhin unruhig, Stimmung etwas stabiler (erfundener Demo-Text)."], [f2, "Ressourcenarbeit, Skalierungsfrage."], [f3, "Schlafprotokoll bis zum nächsten Termin."]]);
  session(nina, 16, kTherapy, [[f1, "Rückblick auf das Schlafprotokoll (erfundener Demo-Text)."], [f2, "Genogramm begonnen."]]);
  const sNina3 = session(nina, 2, kTherapy, [[f1, "Konflikt in der Arbeit im Vordergrund (erfundener Demo-Text)."]]);
  session(paul, 20, kTherapy, [[f1, "Belastung nach Umzug, erste Entlastung spürbar (erfundener Demo-Text)."]]);
  const sPaul2 = session(paul, 6, kTherapy, [[f1, "Tagesstruktur besprochen (erfundener Demo-Text)."], [f3, "Zwei Spaziergänge pro Woche."]]);
  session(paul, 13, kCancel, []);
  const sKim = session(kim, 9, kTherapy, [[f1, "Zweite Einheit, Zielklärung (erfundener Demo-Text)."]]);
  session(ada, 95, kTherapy, [[f1, "Abschlussgespräch (erfundener Demo-Text)."]]);

  // Demo rows of the optional modules (shown once Einstellungen → Supervisionen / Ausbildungen is switched on).
  const supervision = (daysAgo: number, supervisor: string, hours: number, sessionId: Id | null) => {
    const at = nowIso();
    const x: Supervision = { id: uuid7(), supervisor, date: addDays(t, -daysAgo), hours, session_id: sessionId, created_at: at, updated_at: at };
    s.t.supervision.set(x.id, x);
  };
  supervision(40, "Dr. Beispiel", 1.5, sNina1.id);
  supervision(12, "Dr. Beispiel", 1, null);
  supervision(5, "Mag.a Vorlage", 2, sPaul2.id);
  const training = (daysAgo: number, title: string, ects: number | null, remarks = "") => {
    const at = nowIso();
    const x: Training = { id: uuid7(), title, date: addDays(t, -daysAgo), remarks, ects, files: [], created_at: at, updated_at: at };
    s.t.training.set(x.id, x);
  };
  training(200, "Grundlagen der Systemischen Familientherapie", 6, "Wochenendseminar (erfundener Demo-Text)");
  training(90, "Traumatherapie, Teil 1", 4.5);
  training(20, "Ethik und Recht in der Psychotherapie", null);

  const invoice = (c: Client, daysAgo: number, i: Partial<Stored<Invoice>>, final = true) => {
    const date = addDays(t, -daysAgo);
    const method: PaymentMethod = i.payment_method ?? (c.pays_cash ? "B" : "U");
    const x: Stored<Invoice> = {
      id: uuid7(), client_id: c.id, number: null, date, units: 1, amount: unitFee(c), payment_method: method,
      due_on: method === "U" ? addDays(date, 14) : null, show_diagnosis: "", remarks: "", session_id: null, paid_on: null,
      last_paid_on: null, finalized_at: null, sent_at: null, sent_to: "", created_at: nowIso(),
      ...prefillOf(c, i.session_id ?? undefined, i.kind), ...i,
    };
    if (final) {
      x.number = nextNumber(Number(date.slice(0, 4)));
      x.finalized_at = new Date(Date.now() - daysAgo * 86400000).toISOString();
      if (c.email && !x._send_failed) { x.sent_at = x.finalized_at; x.sent_to = c.email; }
    }
    if (x.paid_on) x.last_paid_on = x.paid_on;
    s.t.invoice.set(x.id, x);
    return x;
  };
  // Oldest first, so the numbers of a year are continuous (around New Year the older ones belong to last year).
  const inYear = (daysAgo: number) => daysAgo;
  invoice(nina, inYear(44), { kind: "E", paid_on: addDays(t, -inYear(38)) });
  invoice(nina, inYear(30), { session_id: sNina1.id });
  invoice(paul, inYear(20), { paid_on: addDays(t, -inYear(12)) });
  invoice(kim, inYear(9), { session_id: sKim.id });
  invoice(paul, inYear(6), { session_id: sPaul2.id, _send_failed: true });
  invoice(nina, 2, { session_id: sNina3.id }, false);
  const log = (inv: Stored<Invoice>, ok: boolean, error = "") => {
    const c = s.t.client.get(inv.client_id)!;
    const m: MailLog = { id: uuid7(), at: inv.finalized_at ?? nowIso(), client_id: c.id, invoice_id: inv.id, recipient: c.email, kind: "rechnung", subject: `Rechnung ${inv.number} vom ${formatDate(inv.date)}`, ok, error, copy: false, via: "" };
    s.t.mail_log.set(m.id, m);
  };
  for (const inv of s.t.invoice.values()) if (inv.finalized_at && s.t.client.get(inv.client_id)!.email) log(inv, !inv._send_failed, inv._send_failed ? "Verbindung zum Mailserver fehlgeschlagen (Demo)" : "");
}

// ---------- record logic ----------

const PASSWORD_ALPHABET = "abcdefghijkmnpqrstuvwxyz23456789";
function randomChars(n: number): string {
  return [...randomBytes(n)].map((b) => PASSWORD_ALPHABET[b % PASSWORD_ALPHABET.length]).join("");
}
function randomPassword(): string {
  const c = randomChars(12);
  return `${c.slice(0, 4)}-${c.slice(4, 8)}-${c.slice(8)}`;
}

const WOERTER = woerterRaw.split("\n").filter(Boolean);
function randomWords(n: number): string {
  const out: string[] = [];
  while (out.length < n) out.push(WOERTER[crypto.getRandomValues(new Uint32Array(1))[0] % WOERTER.length]);
  return out.join("-");
}

function invoicePassword(c: Client): string {
  const pattern = practice().invoice_password_pattern;
  if (!pattern) return randomPassword();
  const born = c.birth_date;
  const vals: Record<string, string> = {
    vorname: c.first_name, nachname: c.last_name, initialen: c.first_name.slice(0, 1) + c.last_name.slice(0, 1),
    kuerzel: shortOf(c),
    geburtsdatum: born ? born.slice(8, 10) + born.slice(5, 7) + born.slice(0, 4) : "", geburtsjahr: born ? born.slice(0, 4) : "",
    beginnjahr: c.started_on ? c.started_on.slice(0, 4) : today().slice(0, 4), zufall: randomChars(4), woerter: randomWords(4),
  };
  const used = [...pattern.matchAll(/\$\{([A-Za-z_]+)\}/g)].map((m) => m[1]);
  if (used.some((n) => !vals[n])) return randomPassword();
  return fill(pattern, vals, false).trim() || randomPassword();
}

function practice(): Practice {
  if (!s.practice) fail("locked", "Die Anwendung ist gesperrt.");
  return s.practice;
}

function unitFee(c: Client): string {
  return c.fee ?? s.practice!.default_fee;
}

function fullName(c: Client): string {
  return [c.title_pre, c.first_name, c.last_name, c.title_post].filter(Boolean).join(" ");
}

function templateOf(c: Client): MailTemplate | null {
  const all = [...s.t.mail_template.values()];
  return (c.mail_template_id && s.t.mail_template.get(c.mail_template_id)) || all.find((m) => m.is_default) || all[0] || null;
}

function anrede(c: Client): string {
  if (c.salutation) return c.salutation;
  if (templateOf(c)?.informal) return `${c.gender === "F" ? "Liebe" : c.gender === "M" ? "Lieber" : "Hallo"} ${c.first_name}`;
  const last = [c.title_pre, c.last_name].filter(Boolean).join(" ");
  if (c.gender === "F") return `Sehr geehrte Frau ${last}`;
  if (c.gender === "M") return `Sehr geehrter Herr ${last}`;
  return `Guten Tag ${c.first_name} ${c.last_name}`;
}

/** "zählt als Behandlung": the session's own value, else its kind's (older sessions); a session without kind counts. */
function sessionCounts(x: Session): boolean {
  if (typeof x.counts === "boolean") return x.counts;
  return !x.kind_id || (s.t.session_kind.get(x.kind_id)?.counts ?? true);
}


function shortOf(c: Client): string {
  return c.kuerzel || derivedKuerzel(c.first_name, c.last_name);
}

/** "zählt als Sitzung": the session's own value, else its kind's; a session without kind (or with a kind from before the flag) counts. */
function sessionIsSitting(x: Session): boolean {
  if (typeof x.counts_session === "boolean") return x.counts_session;
  return !x.kind_id || (s.t.session_kind.get(x.kind_id)?.counts_session ?? true);
}

function outKind(k: SessionKind): SessionKind {
  return { ...clone(k), label: k.label ?? "", counts_session: k.counts_session ?? true, invoice_kind: invoiceKindOf(k) };
}

const TRAINING_KIND = "Psychotherapie in Ausbildung unter Supervision";
/** Defaults of "Bezeichnung" and "Kürzel", as in the core: the service on one line; its first letter no other kind has. */
const defaultLabel = (name: string): string => [...name.split(/\s+/).filter(Boolean).join(" ")].slice(0, 60).join("").trimEnd();
function freeKey(name: string, id: Id): string {
  const used = new Set([...s.t.session_kind.values()].filter((k) => k.id !== id).map((k) => k.key.toUpperCase()));
  return [...name].filter((c) => /\p{L}/u.test(c)).map((c) => c.toUpperCase()).concat([..."ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789"]).find((k) => [...k].length === 1 && !used.has(k)) ?? "";
}

/** The old guess from the name, for kinds without "Abrechnung als" (as `kind_of_session_kind` in the core). */
function kindOfName(name: string): InvoiceKind {
  const n = name.toLowerCase();
  if (n.includes("erstgespr")) return "E";
  if (n.includes("ausfall") || n.includes("absage")) return "A";
  return "T";
}

function invoiceKindOf(k: SessionKind): InvoiceKind {
  return ["T", "E", "A"].includes(k.invoice_kind) ? k.invoice_kind : kindOfName(k.name);
}

/** The built-in "Dienstleistung" wording of a print layout kind (`easyprax_docs::default_service`). */
const DEFAULT_SERVICE: Record<InvoiceKind, string> = {
  T: "Psychotherapie\n(Einzelpsychotherapie)", E: "Psychotherapeutisches Informations- und Orientierungsgespräch", A: "Ausfallhonorar",
};

type Prefill = Pick<Invoice, "kind"> & { service: string; extra_text: string; print_diagnosis: boolean; print_svnr: boolean; print_address: boolean };

/** What an invoice takes over once from its session's kind (as `prefill` in the core): layout kind, service text, extra
 *  text, diagnosis (kind's "Diagnose auf Rechnung", else psychotherapy as client / practice say), SVNR on psychotherapy only, address on. */
function prefillOf(c: Client, sessionId?: Id, kind?: InvoiceKind): Prefill {
  const x = sessionId ? s.t.session.get(sessionId) : undefined;
  const k = x?.kind_id ? s.t.session_kind.get(x.kind_id) : undefined;
  const layout: InvoiceKind = k ? invoiceKindOf(k) : x ? "T" : kind && ["T", "E", "A"].includes(kind) ? kind : "T";
  const rule = c.invoice_diagnosis ? c.invoice_diagnosis === "J" : practice().show_diagnosis;
  return {
    kind: layout, service: k?.name.trim() || DEFAULT_SERVICE[layout], extra_text: k?.invoice_text ?? "",
    print_diagnosis: !!k?.invoice_diagnosis || (layout === "T" && rule), print_svnr: layout === "T" && practice().status !== "training", print_address: true,
  };
}

/** The SVNR field holds 4 digits; a whole number is cut when its rest is the birth date (as `split_svnr` in the core). */
function splitSvnr(c: { svnr: string; birth_date: string | null }): void {
  if (/[^\d\s./-]/.test(c.svnr)) return;
  const digits = c.svnr.replace(/\D/g, "");
  if (digits.length < 4) return;
  const rest = digits.slice(4);
  if (rest) {
    if (rest.length !== 6 && rest.length !== 8) return;
    const yy = rest.slice(4);
    const year = yy.length === 4 ? yy : `${Number(yy) > Number(today().slice(2, 4)) ? 19 : 20}${yy}`;
    const born = `${year}-${rest.slice(2, 4)}-${rest.slice(0, 2)}`;
    if (!isDate(born) || born > today() || (c.birth_date && c.birth_date !== born)) return;
    c.birth_date = born;
  }
  c.svnr = digits.slice(0, 4);
}

function svnrFull(c: Client): string {
  const d = c.birth_date;
  return d && /^\d{4}$/.test(c.svnr) ? `${c.svnr} ${d.slice(8, 10)}${d.slice(5, 7)}${d.slice(2, 4)}` : c.svnr;
}

function outClient(c: Client): Client {
  const own = [...s.t.session.values()].filter((x) => x.client_id === c.id);
  const counting = own.filter(sessionCounts);
  const sittings = own.filter(sessionIsSitting);
  const unitTotal = sittings.reduce((sum, x) => sum + unitsHundredths(unitsOf(x) ?? 0), 0) / 100;
  const first = counting.map((x) => x.date).filter(isDate).sort()[0];
  const typed = isDate(c.started_on) ? c.started_on : undefined;
  const start = typed && first ? (typed < first ? typed : first) : typed ?? first ?? null;
  const short = shortOf(c);
  const same = [...s.t.client.values()].filter((x) => importNorm(shortOf(x)) === importNorm(short)).length;
  return {
    ...clone(c), full_name: fullName(c), svnr_full: svnrFull(c), unit_fee: unitFee(c), salutation_text: anrede(c),
    session_count: counting.length, sitting_count: sittings.length, unit_total: unitTotal, start, kuerzel: short, kuerzel_duplicate: same > 1,
    last_date: lastDate(c.id), retention_over: retentionOver(c.id),
    medical_files: clone(c.medical_files ?? []), medical_seen: !!c.medical_seen, client_info: c.client_info ?? "", medical: !!c.medical_seen || !!c.medical_files?.length,
  };
}

function outSession(x: Session): Session {
  const entries = { ...x.entries };
  const texts: { label: string; text: string }[] = [];
  for (const f of sorted(s.t.session_field)) { texts.push({ label: f.label, text: entries[f.id]?.text ?? "" }); delete entries[f.id]; }
  for (const e of Object.values(entries)) if (e.text) texts.push({ label: e.label, text: e.text });
  const all = [...s.t.invoice.values()];
  const inv = all.find((i) => i.session_id === x.id) ?? all.find((i) => !i.session_id && i.client_id === x.client_id && i.date === x.date);
  const missing = sorted(s.t.session_field).filter((f) => f.required && !(x.entries[f.id]?.text ?? "").trim()).map((f) => f.id);
  return { ...clone(x), units: unitsOf(x), counts: sessionCounts(x), counts_session: sessionIsSitting(x), nr: sessionNr(x), total_nr: totalNr(x), missing_fields: missing, invoice_id: inv?.id ?? null, texts };
}

/** Running number within the client: by date, then created_at, then id (as the core). */
function sessionNr(x: Session): number {
  const key = (y: Session) => `${y.date}\u0000${y.created_at}\u0000${y.id}`;
  const own = [...s.t.session.values()].filter((y) => y.client_id === x.client_id).map(key).sort();
  return own.indexOf(key(x)) + 1;
}

/** Running number over all sessions: by date, then created_at, then id (as the core). */
function totalNr(x: Session): number {
  const key = (y: Session) => `${y.date}\u0000${y.created_at}\u0000${y.id}`;
  return [...s.t.session.values()].map(key).sort().indexOf(key(x)) + 1;
}

/** Units as chosen, else whole units from the minutes (as the core). */
function unitsOf(x: Session): number | null {
  if (x.units) return x.units;
  return x.minutes ? Math.max(1, Math.round(x.minutes / practice().minutes_per_unit)) : null;
}

function durationOf(units: number): SessionDuration | undefined {
  return [...s.t.session_duration.values()].find((d) => unitsHundredths(d.units) === unitsHundredths(units));
}

function nextNumber(year: number): number {
  const start = year * 1000;
  let last = start;
  for (const i of s.t.invoice.values()) if (i.number && i.number > start && i.number < start + 1000) last = Math.max(last, i.number);
  return last + 1;
}

/** An invoice that still has its person, or the core's refusal. */
function named(id: Id): Stored<Invoice> {
  const i = s.t.invoice.get(id) ?? fail("not_found", "Diese Rechnung gibt es nicht (mehr).");
  if (i.anonymized) fail("anonymized", "Diese Rechnung ist anonymisiert: Die Daten der Person wurden vernichtet. Es gibt kein PDF mehr, und sie lässt sich nicht ändern oder verschicken.");
  return i;
}

/** "Bearbeiten" on a final invoice (`invoice_edit`): a new version, every earlier PDF kept. */
function editFinal(id: Id, fields: Record<string, unknown>): Invoice {
  const cur = named(id);
  if (!cur.finalized_at || cur._imported) invalid("Diese Rechnung lässt sich direkt bearbeiten.");
  if (cur.sent_at || [...s.t.mail_log.values()].some((m) => m.invoice_id === id && m.ok)) fail("already_sent", "Diese Rechnung wurde schon verschickt und lässt sich nicht mehr bearbeiten.");
  const { session_id: _, ...f } = fields;
  if ("client_id" in f && f.client_id !== cur.client_id) invalid("Zu welcher Akte die Rechnung gehört, lässt sich nach dem Abschließen nicht mehr ändern.");
  if (isDate(f.date) && f.date.slice(0, 4) !== cur.date.slice(0, 4)) invalid("Datum: Das Jahr muss gleich bleiben, weil es in der Rechnungsnummer steckt.");
  const version = (i: Stored<Invoice>, at: string): InvoiceVersion => {
    const blob = uuid7();
    s.blobs.set(blob, { data: invoicePdf(i), mime: "application/pdf", name: `${i.number}.pdf` });
    return { id: blob, at, current: true, late: false, sent: false };
  };
  const versions = cur.versions?.length ? cur.versions : [version(cur, cur.finalized_at ?? nowIso())];
  // The checks of a draft apply; an imported invoice is the one final kind `save` takes.
  cur._imported = true;
  try { saveRecord("invoice", id, f); } finally { cur._imported = false; }
  const next = s.t.invoice.get(id)!;
  next._imported = false;
  next.edited_at = nowIso();
  next.versions = [...versions.map((v) => ({ ...v, current: false })), version(next, next.edited_at)];
  return outInvoice(next);
}

const RETENTION_YEARS = 10;

/** Last session of any kind; without sessions the last invoice (as `ClientView` in the core). */
function lastDate(clientId: Id): string | null {
  const last = (rows: Iterable<Session | Invoice>) => [...rows].filter((x) => x.client_id === clientId && isDate(x.date)).map((x) => x.date).sort().at(-1) ?? null;
  return last(s.t.session.values()) ?? last(s.t.invoice.values());
}

function retentionOver(clientId: Id): boolean {
  const invoice = [...s.t.invoice.values()].filter((x) => x.client_id === clientId && isDate(x.date)).map((x) => x.date);
  const last = [lastDate(clientId) ?? "", ...invoice].sort().at(-1);
  return !!last && `${Number(last.slice(0, 4)) + RETENTION_YEARS}${last.slice(4)}` <= today();
}

/** "Daten vernichten", as `retention.rs` in the core: final invoices stay, anonymised. */
function destroyClient(id: Id, confirm: string): DestroyResult {
  practice();
  if (confirm.trim() !== "VERNICHTEN") invalid("Zur Bestätigung bitte „VERNICHTEN“ eingeben.");
  if (multiDeviceOffline()) fail("offline", "Zum Vernichten ist eine Verbindung zum Sync-Server nötig, damit der Stand aller Geräte bekannt ist.");
  const c = s.t.client.get(id) ?? fail("not_found", "Diese Akte gibt es nicht (mehr).");
  if (!retentionOver(id)) fail("retention", "Die Daten lassen sich erst 10 Jahre nach der letzten Sitzung und der letzten Rechnung vernichten.");
  const out: DestroyResult = { sessions: 0, invoices: 0, drafts: 0, mail_log: 0 };
  const drop = (refs: { id: Id }[] = []) => refs.forEach((r) => { s.blobs.delete(r.id); s.refs.delete(r.id); });
  const invoices = new Set<Id>();
  for (const i of [...s.t.invoice.values()].filter((x) => x.client_id === id)) {
    drop(i.versions);
    if (!i.finalized_at) { s.t.invoice.delete(i.id); out.drafts++; continue; }
    invoices.add(i.id); out.invoices++;
    s.t.invoice.set(i.id, {
      ...i, client_id: "", session_id: null, remarks: "", extra_text: null, sent_to: "", show_diagnosis: "",
      print_diagnosis: null, print_svnr: null, print_address: null, versions: [], anonymized: true, _send_failed: false,
    });
  }
  for (const m of [...s.t.mail_log.values()]) if (m.client_id === id || (m.invoice_id && invoices.has(m.invoice_id))) { s.t.mail_log.delete(m.id); out.mail_log++; }
  for (const x of [...s.t.session.values()].filter((y) => y.client_id === id)) {
    for (const v of s.t.supervision.values()) if (v.session_id === x.id) v.session_id = null;
    drop(x.files); s.t.session.delete(x.id); out.sessions++;
  }
  drop([...(c.files ?? []), ...(c.medical_files ?? [])]);
  s.t.client.delete(id);
  changed();
  return out;
}

function outInvoice(i: Stored<Invoice>): Invoice {
  const { _send_failed, _imported, ...rest } = i;
  const locked = !!i.finalized_at;
  const cash = i.payment_method !== "U";
  const is_open = locked && !cash && !i.paid_on;
  const due = i.due_on ?? addDays(i.date, practice().payment_term_days);
  const is_overdue = is_open && due < today();
  const c = s.t.client.get(i.client_id);
  // The linked session's kind: shown instead of the invoice kind; a draft takes its kind from it (as the core).
  const x = i.session_id ? s.t.session.get(i.session_id) : undefined;
  const k = x?.kind_id ? s.t.session_kind.get(x.kind_id) : undefined;
  // Since 0.2.2 the invoice keeps its own kind and texts; only older drafts (service null) follow the session.
  const kind = x && !locked && i.service == null ? invoiceKindOfSession(x) : i.kind;
  const session_kind_label = k ? (k.label?.trim() || k.name.split("\n")[0].trim()) : null;
  return {
    ...clone(rest), kind, locked, imported: locked && !!_imported && !i.anonymized, cash, is_open, is_overdue, session_kind_label,
    service_label: i.service != null ? (i.service.split("\n").map((l) => l.trim()).find((l) => l) ?? null) : session_kind_label,
    provisional_number: locked ? undefined : nextNumber(Number(i.date.slice(0, 4))),
    // "überfällig" is no status of its own (Stefan 2026-12-08): overdue invoices are open, `is_overdue` on top.
    status: !locked ? "entwurf" : cash ? "bar" : i.paid_on ? "bezahlt" : "offen",
    not_sent: locked && !i.sent_at && !!_send_failed,
    client_name: i.anonymized ? "anonymisiert" : c ? `${c.last_name} ${c.first_name}` : "",
    anonymized: !!i.anonymized, edited_at: i.edited_at ?? null,
    versions: (i.versions ?? []).map((v) => ({ ...v, sent: v.current && !!i.sent_at })),
  };
}

const MOCK_FONTS = ["DejaVu Sans", "Open Sans", "Source Sans 3", "Roboto", "Comfortaa", "Libertinus Serif"];

function outPractice(): Practice {
  return { ...clone(practice()), smtp_password: "", smtp_password_set: s.smtp_password !== "", fonts: [...MOCK_FONTS] };
}

function sorted<T extends { position: number; id: Id }>(m: Map<Id, T>): T[] {
  return [...m.values()].sort((a, b) => a.position - b.position || (a.id < b.id ? -1 : 1));
}

/** The session's kind decides ("Abrechnung als"); a session without kind is psychotherapy. */
function invoiceKindOfSession(x: Session): InvoiceKind {
  const k = x.kind_id ? s.t.session_kind.get(x.kind_id) : undefined;
  return k ? invoiceKindOf(k) : "T";
}

function defaults(a: { client_id: Id; session_id?: Id; kind?: InvoiceKind; units?: number }): InvoiceDefaults {
  const c = s.t.client.get(a.client_id) ?? fail("not_found", "Diese Akte gibt es nicht (mehr).");
  const p = practice();
  let kind: InvoiceKind = a.kind ?? "T";
  const valid = (u: unknown): u is number => typeof u === "number" && hasTwoPlaces(u) && u >= 0.01 && u <= 999.99;
  let units: number | null = valid(a.units) ? unitsHundredths(a.units) / 100 : null;
  if (a.session_id) {
    const x = s.t.session.get(a.session_id) ?? fail("not_found", "Diese Sitzung gibt es nicht (mehr).");
    kind = invoiceKindOfSession(x); // the session decides; a kind passed along is ignored
    if (units === null) units = unitsOf(x);
  }
  if (!valid(units)) units = 1;
  // the invoice's date is its session's date, else today
  const date = a.session_id ? s.t.session.get(a.session_id)!.date : today();
  const payment_method: PaymentMethod = c.pays_cash ? "B" : "U";
  const durationFee = durationOf(units)?.fee;
  const amount = kind === "T" && !c.fee && durationFee ? durationFee : (kind === "T" ? money(timesUnits(Math.round(Number(unitFee(c)) * 100), units) / 100) : money(Number(unitFee(c))));
  const pre = prefillOf(c, a.session_id, kind);
  return {
    date, kind, units, amount, payment_method,
    due_on: payment_method === "U" && p.payment_term_days ? addDays(date, p.payment_term_days) : null,
    service: pre.service, extra_text: pre.extra_text, print_diagnosis: pre.print_diagnosis, print_svnr: pre.print_svnr, print_address: pre.print_address,
  };
}

const isDate = (v: unknown): v is string => typeof v === "string" && /^\d{4}-\d{2}-\d{2}$/.test(v) && !Number.isNaN(Date.parse(v));
const isMoney = (v: unknown): v is string => typeof v === "string" && /^\d+(\.\d{1,2})?$/.test(v);
const invalid = (message: string) => fail("invalid", message);

function checkTexts(fields: Record<string, unknown>, names: string[], known: Set<string>, oldForm: boolean): void {
  for (const n of names) {
    const bad = typeof fields[n] === "string" ? unknownVariables(fields[n] as string, known, oldForm) : [];
    if (bad.length) invalid(`Unbekannte Variable: ${bad.map((b) => `\${${b}}`).join(", ")}`);
  }
}

function changed(): void { if (s.sync.server_url) s.sync.pending += 1; }

/** The UI's file list as stored refs: every file must have been uploaded with `blob_put`. */
function filesIn(value: unknown): BlobRef[] {
  if (!Array.isArray(value)) invalid("Ungültige Datei-Angabe.");
  const out: BlobRef[] = [];
  for (const x of value as { id?: Id }[]) {
    const ref = s.refs.get(String(x?.id)) ?? fail("not_found", "Diese Datei ist nicht (mehr) vorhanden.");
    if (!out.some((o) => o.id === ref.id)) out.push(clone(ref));
  }
  return out;
}

function saveRecord(type: RecordType, id: Id | undefined, fields: Record<string, unknown>): unknown {
  const f = clone(fields);
  delete f.id;
  switch (type) {
    case "practice": {
      const p = practice();
      for (const k of ["full_name"]) delete f[k];
      if ("name" in f && !String(f.name).trim()) invalid("Der Name der Praxis fehlt.");
      if ("default_fee" in f && !isMoney(f.default_fee)) invalid("Standardhonorar: bitte einen Betrag eingeben.");
      if ("minutes_per_unit" in f && !(Number(f.minutes_per_unit) > 0)) invalid("Minuten pro Einheit: bitte eine Zahl über 0 eingeben.");
      if ("payment_term_days" in f && !(Number(f.payment_term_days) >= 0 && Number(f.payment_term_days) <= 365)) invalid("Zahlungsziel: 0 bis 365 Tage.");
      checkTexts(f, ["vat_note", "text_transfer", "text_cash", "invoice_text"], NAMES, false);
      checkTexts(f, ["invoice_password_pattern"], PASSWORD_NAMES, false);
      if ("status" in f && !["registered", "training"].includes(String(f.status))) invalid("Status: Eingetragen oder In Ausbildung unter Supervision.");
      if ("signature_align" in f && !["left", "center", "right"].includes(String(f.signature_align))) invalid("Ausrichtung: links, mittig oder rechts.");
      if ("invoice_font" in f && !MOCK_FONTS.includes(String(f.invoice_font))) invalid("Schrift: bitte eine Schrift aus der Liste wählen.");
      if ("session_measure" in f && !["units", "minutes"].includes(String(f.session_measure))) invalid("Dauer anzeigen in: Einheiten oder Minuten.");
      for (const k of ["page_size_clients", "page_size_sessions", "page_size_invoices"]) {
        if (k in f && !(Number.isInteger(f[k]) && Number(f[k]) >= 0 && Number(f[k]) <= 10000)) invalid("Zeilen pro Seite: 0 (alle) bis 10000.");
      }
      if ("mail_signature" in f) {
        f.mail_signature = String(f.mail_signature ?? "").replace(/\r\n/g, "\n").trimEnd();
        if ([...String(f.mail_signature)].length > 2000) invalid("Signatur: höchstens 2000 Zeichen.");
      }
      if ("supervision_period" in f && !["year", "training"].includes(String(f.supervision_period))) invalid("Zeitraum: pro Jahr oder während der Ausbildung unter Supervision.");
      if ("supervision_hours" in f) {
        const h = typeof f.supervision_hours === "string" ? parseUnits(f.supervision_hours) : f.supervision_hours;
        if (h === "" || h === undefined) f.supervision_hours = null;
        else if (h !== null && !(typeof h === "number" && hasTwoPlaces(h) && h >= 0.01)) invalid("Benötigte Supervisionsstunden: bitte eine Zahl über 0 eingeben (oder leer lassen).");
        else f.supervision_hours = h;
      }
      if ("trainings_needed" in f && f.trainings_needed !== null && !(Number.isInteger(f.trainings_needed) && Number(f.trainings_needed) >= 1 && Number(f.trainings_needed) <= 10000)) invalid("Benötigte Ausbildungen: bitte eine ganze Zahl über 0 eingeben (oder leer lassen).");
      for (const k of ["trainings_until", "trainings_from"]) {
        if (k in f) { if (f[k] === "") f[k] = null; if (f[k] !== null && !isDate(f[k])) invalid("Datum: bitte ein gültiges Datum eingeben (oder leer lassen)."); }
      }
      const until = "trainings_until" in f ? f.trainings_until : p.trainings_until;
      const from = "trainings_from" in f ? f.trainings_from : p.trainings_from;
      const needed = "trainings_needed" in f ? f.trainings_needed : p.trainings_needed;
      if (needed !== null && needed !== undefined && !until) invalid("Ausbildungen: bitte auch das Datum eingeben, bis wann sie nötig sind.");
      if (from && until && String(from) > String(until)) invalid("Zählen ab: das Datum liegt nach dem Fälligkeitsdatum.");
      delete f.fonts;
      if (typeof f.smtp_password === "string" && f.smtp_password !== "") s.smtp_password = f.smtp_password;
      delete f.smtp_password; delete f.smtp_password_set;
      const started = f.status === "training" && p.status !== "training";
      Object.assign(p, f);
      changed();
      if (started && ![...s.t.session_kind.values()].some((k) => k.label === TRAINING_KIND || defaultLabel(k.name) === TRAINING_KIND)) {
        saveRecord("session_kind", undefined, { name: TRAINING_KIND, counts: false, counts_session: true, invoice_kind: "T" });
      }
      return outPractice();
    }
    case "session_field": {
      const cur = id ? s.t.session_field.get(id) ?? fail("not_found", "Dieses Feld gibt es nicht (mehr).") : null;
      const next: SessionField = { id: cur?.id ?? uuid7(), label: "", position: s.t.session_field.size + 1, public: false, required: false, ...cur, ...f } as SessionField;
      next.public = !!next.public; next.required = !!next.required;
      if (next.rows == null) delete next.rows;
      else if (!Number.isInteger(next.rows) || next.rows < 3 || next.rows > 60) invalid("Die Zeilenzahl muss zwischen 3 und 60 liegen.");
      next.label = String(next.label).trim();
      if (!next.label) invalid("Die Überschrift fehlt.");
      s.t.session_field.set(next.id, next); changed();
      return clone(next);
    }
    case "session_kind": {
      const cur = id ? s.t.session_kind.get(id) ?? fail("not_found", "Diese Dienstleistung gibt es nicht (mehr).") : null;
      const next: SessionKind = { id: cur?.id ?? uuid7(), name: "", label: "", counts: true, counts_session: true, position: s.t.session_kind.size + 1, key: "", invoice_text: "", invoice_diagnosis: false, ...cur, ...f } as SessionKind;
      next.name = String(next.name).split("\n").map((l) => l.trimEnd()).join("\n").trim();
      if (!next.name) invalid("Die Dienstleistung fehlt.");
      if ([...next.name].length > 300 || next.name.split("\n").length > 6) invalid("Dienstleistung: höchstens 6 Zeilen und 300 Zeichen.");
      next.label = String(next.label ?? "").split(/\s+/).filter(Boolean).join(" ");
      if (!next.label) next.label = defaultLabel(next.name);
      if ([...next.label].length > 60) invalid("Bezeichnung: höchstens 60 Zeichen.");
      next.counts_session = next.counts_session ?? true;
      next.key = String(next.key ?? "").trim().toUpperCase() || freeKey(next.name, next.id);
      if ([...next.key].length !== 1 || !/^[\p{L}\p{N}]$/u.test(next.key)) invalid(`Kürzel von „${next.name}“: bitte genau einen Buchstaben eingeben.`);
      checkTexts(next as unknown as Record<string, unknown>, ["invoice_text"], NAMES, false);
      if (!["", "T", "E", "A", undefined].includes(next.invoice_kind)) invalid("Abrechnung als: Psychotherapie, Erstgespräch oder Ausfallhonorar.");
      next.invoice_kind = invoiceKindOf(next);
      if ([...s.t.session_kind.values()].some((k) => k.id !== next.id && k.key.toUpperCase() === next.key)) invalid(`Das Kürzel „${next.key}“ hat schon eine andere Dienstleistung.`);
      s.t.session_kind.set(next.id, next); changed();
      return outKind(next);
    }
    case "session_duration": {
      const cur = id ? s.t.session_duration.get(id) ?? fail("not_found", "Diese Sitzungsdauer gibt es nicht (mehr).") : null;
      const next: SessionDuration = { id: cur?.id ?? uuid7(), units: 0, minutes: 0, fee: null, position: s.t.session_duration.size + 1, ...cur, ...f } as SessionDuration;
      if (!validUnits(next.units, 99.99)) invalid("Einheiten: bitte eine Zahl von 0,01 bis 99,99 eingeben (höchstens zwei Nachkommastellen).");
      next.units = unitsHundredths(next.units) / 100;
      if (!Number.isInteger(next.minutes) || next.minutes < 1 || next.minutes > 1440) invalid("Minuten: bitte eine ganze Zahl über 0 eingeben.");
      if (next.fee !== null && !isMoney(next.fee)) invalid("Honorar: bitte einen Betrag ab 0 eingeben (oder leer lassen).");
      if ([...s.t.session_duration.values()].some((d) => d.id !== next.id && unitsHundredths(d.units) === unitsHundredths(next.units))) invalid(`Eine Sitzungsdauer mit ${formatUnits(next.units)} Einheit(en) gibt es schon.`);
      s.t.session_duration.set(next.id, next); changed();
      return clone(next);
    }
    case "mail_template": {
      const cur = id ? s.t.mail_template.get(id) ?? fail("not_found", "Diese Vorlage gibt es nicht (mehr).") : null;
      const next: MailTemplate = { id: cur?.id ?? uuid7(), name: "", subject: "Rechnung {nummer} vom {datum}", body: "", body_cash: "", informal: false, is_default: false, ...cur, ...f } as MailTemplate;
      next.name = String(next.name).trim();
      if (!next.name) invalid("Der Name der Vorlage fehlt.");
      if (!next.subject.trim() || !next.body.trim() || !next.body_cash.trim()) invalid("Betreff und beide E-Mail-Texte werden gebraucht.");
      if ([...s.t.mail_template.values()].some((m) => m.id !== next.id && m.name.toLowerCase() === next.name.toLowerCase())) invalid("Jede Vorlage braucht einen eigenen Namen.");
      checkTexts(next as unknown as Record<string, unknown>, ["subject", "body", "body_cash"], NAMES, true);
      if (next.is_default) for (const m of s.t.mail_template.values()) m.is_default = false;
      s.t.mail_template.set(next.id, next);
      if (![...s.t.mail_template.values()].some((m) => m.is_default)) next.is_default = true;
      changed();
      return clone(next);
    }
    case "client": {
      for (const k of ["full_name", "svnr_full", "unit_fee", "session_count", "sitting_count", "unit_total", "salutation_text", "created_at", "start", "kuerzel_duplicate", "ended_on", "medical"]) delete f[k];
      if ("files" in f) f.files = filesIn(f.files);
      if ("medical_files" in f) f.medical_files = filesIn(f.medical_files);
      const cur = id ? s.t.client.get(id) ?? fail("not_found", "Diese Akte gibt es nicht (mehr).") : null;
      const next: Client = {
        id: cur?.id ?? uuid7(), first_name: "", last_name: "", title_pre: "", title_post: "", gender: "", salutation: "", email: "",
        street: "", zip_code: "", city: "", phone: "", occupation: "", birth_date: null, svnr: "", insurer: "", diagnosis: "",
        invoice_diagnosis: "", fee: null, pays_cash: false, mail_template_id: null, started_on: "", closed: false, files: [], medical_files: [], medical_seen: false, client_info: "",
        invoice_password: "", kuerzel: "", comment: "", created_at: cur?.created_at ?? nowIso(), ...cur, ...f,
      } as Client;
      next.started_on = (next.started_on ?? "").trim() as Client["started_on"];
      next.kuerzel = (next.kuerzel ?? "").trim();
      next.comment = String(next.comment ?? "").trim();
      next.client_info = String(next.client_info ?? "").trimEnd();
      splitSvnr(next);
      if ([...next.client_info].length > 20000) invalid("Informationen: höchstens 20000 Zeichen.");
      next.medical_seen = !!next.medical_seen;
      if ([...next.comment].length > 2000) invalid("Kommentar: höchstens 2000 Zeichen.");
      if (!next.first_name.trim() || !next.last_name.trim()) invalid("Vorname und Nachname werden gebraucht.");
      if (next.started_on && !isDate(next.started_on)) invalid("Beginn: bitte ein Datum eingeben (oder leer lassen).");
      if ([...next.kuerzel].length > 20) invalid("Kürzel: höchstens 20 Zeichen.");
      if (!next.kuerzel) next.kuerzel = derivedKuerzel(next.first_name, next.last_name);
      if (next.fee !== null && !isMoney(next.fee)) invalid("Honorar: bitte einen Betrag eingeben.");
      const icd = cleanIcd(next.diagnosis);
      if (icd.error) invalid(icd.error);
      next.diagnosis = icd.value;
      if (next.mail_template_id && !s.t.mail_template.has(next.mail_template_id)) next.mail_template_id = null;
      if (!next.invoice_password) next.invoice_password = invoicePassword(next);
      s.t.client.set(next.id, next); changed();
      return outClient(next);
    }
    case "appointment": {
      const cur = id ? s.t.appointment.get(id) ?? fail("not_found", "Dieser Termin ist nicht (mehr) vorhanden.") : null;
      const next: Appointment = {
        id: cur?.id ?? uuid7(), client_id: null, title: "", date: today(), start_time: "09:00",
        minutes: practice().minutes_per_unit || 50, location: "praxis", location_text: "", status: "planned",
        note: "", series_id: null, series_interval_weeks: null, created_at: cur?.created_at ?? nowIso(), updated_at: nowIso(), ...cur, ...f,
      } as Appointment;
      next.client_id = next.client_id ? String(next.client_id).trim() : null;
      next.title = String(next.title ?? "").trim();
      if (!isDate(next.date)) invalid("Datum: bitte ein gültiges Datum eingeben.");
      if (!/^\d{2}:\d{2}$/.test(next.start_time)) invalid("Uhrzeit: bitte im Format HH:MM eingeben.");
      if (!next.client_id && !next.title) invalid("Bitte eine Person oder einen Titel für den Termin angeben.");
      next.updated_at = nowIso();
      s.t.appointment.set(next.id, next); changed();
      return outAppointment(next);
    }
    case "session": {
      for (const k of ["invoice_id", "texts", "created_at", "updated_at", "nr", "total_nr", "missing_fields"]) delete f[k];
      if ("files" in f) f.files = filesIn(f.files);
      const cur = id ? s.t.session.get(id) ?? fail("not_found", "Diese Sitzung gibt es nicht (mehr).") : null;
      const at = nowIso();
      const next: Session = { id: cur?.id ?? uuid7(), client_id: "", date: today(), minutes: null, units: null, kind_id: null, counts: null, counts_session: null, files: [], entries: {}, created_at: at, ...cur, ...f, updated_at: at } as Session;
      if (next.units !== null && !validUnits(next.units, 99.99)) invalid("Einheiten: bitte eine Zahl von 0,01 bis 99,99 eingeben (oder leer lassen).");
      if (next.units !== null) next.units = unitsHundredths(next.units) / 100;
      if (next.units && !next.minutes) next.minutes = durationOf(next.units)?.minutes ?? Math.max(1, unitsMinutes(next.units, practice().minutes_per_unit));
      if (cur && next.client_id !== cur.client_id) invalid("Die Sitzung gehört zu einer Akte und lässt sich nicht verschieben.");
      if (!s.t.client.has(next.client_id)) invalid("Bitte eine Klientin / einen Klienten wählen.");
      if (!isDate(next.date)) invalid("Datum: bitte ein Datum eingeben.");
      if (next.kind_id && !s.t.session_kind.has(next.kind_id)) next.kind_id = null;
      for (const k of ["counts", "counts_session"] as const) if (next[k] != null && typeof next[k] !== "boolean") invalid("Ungültige Eingabe (zählt als …).");
      // The heading is a snapshot of the field's label at saving time; texts of deleted fields are kept.
      const entries = { ...(cur?.entries ?? {}) };
      for (const [fid, e] of Object.entries(next.entries ?? {})) {
        const field = s.t.session_field.get(fid);
        if (field) entries[fid] = { label: field.label, text: String(e?.text ?? "") };
      }
      next.entries = entries;
      s.t.session.set(next.id, next); changed();
      return outSession(next);
    }
    case "invoice": {
      for (const k of ["provisional_number", "locked", "imported", "cash", "is_open", "is_overdue", "status", "not_sent", "client_name", "number",
        "finalized_at", "sent_at", "sent_to", "paid_on", "last_paid_on", "created_at", "session_kind_label", "service_label", "anonymized", "edited_at", "versions"]) delete f[k];
      const cur = id ? s.t.invoice.get(id) ?? fail("not_found", "Diese Rechnung gibt es nicht (mehr).") : null;
      if (cur) named(cur.id);
      // An imported invoice stays editable: number and final state stay (Stefan 2026-12-07).
      if (cur?.finalized_at && !cur._imported) fail("invoice_locked", "Die Rechnung ist abgeschlossen und lässt sich nicht mehr ändern; nur „bezahlt“ lässt sich noch ändern.");
      const clientId = String(f.client_id ?? cur?.client_id ?? "");
      const c = s.t.client.get(clientId) ?? invalid("Bitte eine Klientin / einen Klienten wählen.");
      const d = cur ? null : defaults({ client_id: c.id, session_id: (f.session_id as Id | null) ?? undefined, kind: f.kind as InvoiceKind | undefined, units: f.units as number | undefined });
      // A draft linked to another session takes that session's kind over again; what the same save sets wins.
      const newSession = cur && typeof f.session_id === "string" && f.session_id !== cur.session_id && s.t.session.has(f.session_id) ? f.session_id : null;
      const again = newSession ? prefillOf(c, newSession) : null;
      const next: Stored<Invoice> = {
        id: cur?.id ?? uuid7(), client_id: c.id, number: null, date: d?.date ?? "", kind: d?.kind ?? "T", units: d?.units ?? 1,
        amount: d?.amount ?? "0.00", payment_method: d?.payment_method ?? "U", due_on: null, show_diagnosis: "", remarks: "",
        session_id: null, paid_on: null, last_paid_on: null, finalized_at: null, sent_at: null, sent_to: "",
        service: d?.service ?? null, extra_text: d?.extra_text ?? null, print_diagnosis: d?.print_diagnosis ?? null,
        print_svnr: d?.print_svnr ?? null, print_address: d?.print_address ?? null,
        created_at: cur?.created_at ?? nowIso(), ...cur, ...again, ...f,
      } as Stored<Invoice>;
      // The kind came from a session just now: not taken from the fields.
      if (again) next.kind = again.kind;
      else if (d && f.session_id) next.kind = d.kind;
      if (!isDate(next.date)) invalid("Datum: bitte ein Datum eingeben.");
      if (!["T", "E", "A"].includes(next.kind)) invalid("Unbekannte Rechnungsart.");
      if (!["U", "B", "K"].includes(next.payment_method)) invalid("Unbekannte Zahlungsart.");
      if (!validUnits(next.units, 999.99)) invalid("Einheiten: bitte eine Zahl von 0,01 bis 999,99 eingeben.");
      next.units = unitsHundredths(next.units) / 100;
      if (!isMoney(next.amount)) invalid("Betrag: bitte einen Betrag eingeben.");
      next.amount = money(Number(next.amount));
      if (next.session_id) {
        if (!s.t.session.has(next.session_id)) next.session_id = null;
        else if (s.t.session.get(next.session_id)!.client_id !== next.client_id) invalid("Die Sitzung gehört zu einer anderen Akte.");
        else if ([...s.t.invoice.values()].some((i) => i.id !== next.id && i.session_id === next.session_id)) invalid("Zu dieser Sitzung gibt es schon eine Rechnung.");
      }
      // Older drafts (service null) keep the old rule: the kind comes from the linked session; one that loses it goes
      // back to psychotherapy.
      if (!cur?._imported && next.service == null) {
        if (next.session_id) next.kind = invoiceKindOfSession(s.t.session.get(next.session_id)!);
        else if (cur?.session_id) next.kind = "T";
      }
      if (typeof next.service === "string") {
        next.service = next.service.split("\n").map((l) => l.trimEnd()).join("\n").trim();
        if ([...next.service].length > 500) invalid("Dienstleistung auf Rechnung: höchstens 500 Zeichen.");
      }
      if (typeof next.extra_text === "string") {
        next.extra_text = next.extra_text.trim();
        if ([...next.extra_text].length > 2000) invalid("Zusatztext auf Rechnung: höchstens 2000 Zeichen.");
        checkTexts(next as unknown as Record<string, unknown>, ["extra_text"], NAMES, false);
      }
      if (next.payment_method !== "U") next.due_on = null;
      else if (!("due_on" in f) && !cur && practice().payment_term_days) next.due_on = addDays(next.date, practice().payment_term_days);
      if (next.due_on !== null && !isDate(next.due_on)) invalid("Fällig am: bitte ein Datum eingeben.");
      s.t.invoice.set(next.id, next); changed();
      return outInvoice(next);
    }
    case "mail_log":
      return fail("read_only", "Das E-Mail-Protokoll lässt sich nicht ändern.");
    case "supervision": {
      const cur = id ? s.t.supervision.get(id) ?? fail("not_found", "Diese Supervision gibt es nicht (mehr).") : null;
      for (const k of ["session_date", "client_id", "client_name", "created_at", "updated_at"]) delete f[k];
      const next: Supervision = { id: cur?.id ?? uuid7(), supervisor: "", date: today(), hours: 1, session_id: null, created_at: cur?.created_at ?? nowIso(), updated_at: nowIso(), ...cur, ...f } as Supervision;
      next.supervisor = String(next.supervisor).trim();
      if (!next.supervisor) invalid("Supervisor:in: bitte einen Namen eingeben.");
      if ([...next.supervisor].length > 200) invalid("Supervisor:in: höchstens 200 Zeichen.");
      if (!isDate(next.date)) invalid("Datum: bitte ein Datum eingeben.");
      if (typeof next.hours === "string") next.hours = parseUnits(next.hours) ?? NaN;
      if (!validUnits(next.hours, 24)) invalid("Stunden: bitte eine Zahl von 0,01 bis 24 eingeben (höchstens zwei Nachkommastellen).");
      next.session_id = next.session_id || null;
      if (next.session_id && next.session_id !== cur?.session_id && !s.t.session.has(next.session_id)) invalid("Diese Sitzung gibt es nicht (mehr).");
      s.t.supervision.set(next.id, next); changed();
      return outSupervision(next);
    }
    case "training": {
      const cur = id ? s.t.training.get(id) ?? fail("not_found", "Diese Ausbildung gibt es nicht (mehr).") : null;
      for (const k of ["created_at", "updated_at"]) delete f[k];
      if ("files" in f) f.files = filesIn(f.files);
      const next: Training = { id: cur?.id ?? uuid7(), title: "", date: today(), remarks: "", ects: null, files: [], created_at: cur?.created_at ?? nowIso(), updated_at: nowIso(), ...cur, ...f } as Training;
      next.title = String(next.title).trim();
      if (!next.title) invalid("Titel: bitte eine Bezeichnung eingeben.");
      if ([...next.title].length > 300) invalid("Titel: höchstens 300 Zeichen.");
      if (!isDate(next.date)) invalid("Datum: bitte ein Datum eingeben.");
      next.remarks = String(next.remarks ?? "").replace(/\r\n/g, "\n").trimEnd();
      if ([...next.remarks].length > 5000) invalid("Bemerkungen: höchstens 5000 Zeichen.");
      if (typeof next.ects === "string") next.ects = parseUnits(next.ects) ?? NaN;
      if (next.ects !== null && !validUnits(next.ects, 1000)) invalid("ECTS: bitte eine Zahl von 0,01 bis 1000 eingeben (oder leer lassen).");
      s.t.training.set(next.id, next); changed();
      return clone(next);
    }
  }
}

/** A supervision as the core sends it: the session reads as none once it is deleted. */
function outSupervision(x: Supervision): Supervision {
  const session = x.session_id ? s.t.session.get(x.session_id) : undefined;
  const client = session ? s.t.client.get(session.client_id) : undefined;
  return { ...clone(x), session_id: session?.id ?? null, session_date: session?.date ?? null, client_id: client?.id ?? null, client_name: client ? `${client.last_name} ${client.first_name}`.trim() : null };
}

function removeRecord(type: RecordType, id: Id): {} {
  switch (type) {
    case "client": {
      if (!s.t.client.has(id)) fail("not_found", "Diese Akte gibt es nicht (mehr).");
      const n = [...s.t.invoice.values()].filter((i) => i.client_id === id).length;
      if (n) fail("has_invoices", `Zu dieser Akte gibt es ${n === 1 ? "eine Rechnung" : `${n} Rechnungen`}: Sie lässt sich wegen der Aufbewahrungspflicht nicht löschen. Die Akte stattdessen abschließen (Häkchen „Abgeschlossen“ beim Bearbeiten).`);
      for (const x of [...s.t.session.values()]) if (x.client_id === id) s.t.session.delete(x.id);
      s.t.client.delete(id);
      break;
    }
    case "session":
      if (!s.t.session.delete(id)) fail("not_found", "Diese Sitzung gibt es nicht (mehr).");
      for (const i of s.t.invoice.values()) if (i.session_id === id) i.session_id = null;
      break;
    case "invoice": {
      const i = s.t.invoice.get(id) ?? fail("not_found", "Diese Rechnung gibt es nicht (mehr).");
      if (i.finalized_at) fail("invoice_locked", "Eine abgeschlossene Rechnung lässt sich nicht löschen.");
      s.t.invoice.delete(id);
      break;
    }
    case "session_field":
      if (s.t.session_field.size <= 1 && s.t.session_field.has(id)) invalid("Mindestens ein Sitzungsfeld wird gebraucht.");
      if (!s.t.session_field.delete(id)) fail("not_found", "Dieses Feld gibt es nicht (mehr).");
      break;
    case "session_kind": {
      const k = s.t.session_kind.get(id) ?? fail("not_found", "Diese Dienstleistung gibt es nicht (mehr).");
      if ([...s.t.session.values()].some((x) => x.kind_id === id)) fail("in_use", `„${k.name}“ wird von Sitzungen verwendet und kann nicht gelöscht werden (umbenennen geht).`);
      s.t.session_kind.delete(id);
      break;
    }
    case "session_duration":
      if (!s.t.session_duration.delete(id)) fail("not_found", "Diese Sitzungsdauer gibt es nicht (mehr).");
      break;
    case "supervision":
      if (!s.t.supervision.delete(id)) fail("not_found", "Diese Supervision gibt es nicht (mehr).");
      break;
    case "training":
      if (!s.t.training.delete(id)) fail("not_found", "Diese Ausbildung gibt es nicht (mehr).");
      break;
    case "appointment":
      if (!s.t.appointment.delete(id)) fail("not_found", "Dieser Termin ist nicht (mehr) vorhanden.");
      break;
    case "meet_room":
      if (!s.t.meet_room.delete(id)) fail("not_found", "Dieser Videolink ist nicht (mehr) vorhanden.");
      break;
    case "mail_template": {
      const m = s.t.mail_template.get(id) ?? fail("not_found", "Diese Vorlage gibt es nicht (mehr).");
      if (s.t.mail_template.size <= 1) invalid("Mindestens eine Vorlage wird gebraucht.");
      s.t.mail_template.delete(id);
      for (const c of s.t.client.values()) if (c.mail_template_id === id) c.mail_template_id = null;
      if (m.is_default) [...s.t.mail_template.values()][0].is_default = true;
      break;
    }
    default:
      fail("read_only", "Das lässt sich nicht löschen.");
  }
  changed();
  return {};
}

/** Einstellungen → Daten löschen, as in the core (`wipe.rs`): final invoices and their clients stay. */
function deleteAll(confirm: string, resetSettings: boolean): DeleteAllResult {
  const p = practice();
  if (confirm.trim() !== "ALLES LÖSCHEN") invalid("Zur Bestätigung bitte „ALLES LÖSCHEN“ eingeben.");
  const keep = new Set<Id>();
  let invoices = 0, kept_invoices = 0, clients = 0, kept_clients = 0;
  for (const i of [...s.t.invoice.values()]) {
    if (i.finalized_at) { kept_invoices++; keep.add(i.client_id); } else { s.t.invoice.delete(i.id); invoices++; }
  }
  const sessions = s.t.session.size;
  s.t.session.clear();
  for (const c of [...s.t.client.values()]) {
    if (keep.has(c.id)) kept_clients++; else { s.t.client.delete(c.id); clients++; }
  }
  const supervisions = s.t.supervision.size, trainings = s.t.training.size;
  s.t.supervision.clear();
  s.t.training.clear();
  const mail_log = s.t.mail_log.size;
  s.t.mail_log.clear();
  if (resetSettings) {
    // What a new practice gets: seed a throwaway state and take over its settings, the name kept.
    const saved = s;
    s = freshState();
    seed(p.name);
    const fresh = s;
    s = saved;
    for (const k of ["session_field", "session_kind", "session_duration", "mail_template"] as const) (s.t as Record<string, unknown>)[k] = fresh.t[k];
    s.practice = {
      ...fresh.practice!, id: p.id, name: p.name, letterhead: p.name, sender_name: p.name, registration_note: "", therapy_method: "",
      account_holder: "", iban: "", bic: "", default_fee: "0.00", sender_email: "", smtp_host: "", smtp_user: "",
    };
    s.smtp_password = "";
    for (const c of s.t.client.values()) c.mail_template_id = null;
  }
  changed();
  return { clients, sessions, invoices, mail_log, supervisions, trainings, kept_clients, kept_invoices, settings: resetSettings };
}

function listRecords(a: { type: RecordType; client_id?: Id; filter?: string }): unknown[] {
  switch (a.type) {
    case "practice": return [outPractice()];
    case "session_field": return clone(sorted(s.t.session_field));
    case "session_kind": return sorted(s.t.session_kind).map(outKind);
    case "session_duration": return clone(sorted(s.t.session_duration));
    case "mail_template":
      return clone([...s.t.mail_template.values()].sort((x, y) => Number(y.is_default) - Number(x.is_default) || x.name.localeCompare(y.name, "de")));
    case "client":
      return [...s.t.client.values()]
        .filter((c) => (a.filter === "active" ? !c.closed : a.filter === "ended" ? !!c.closed : true))
        .sort((x, y) => x.last_name.localeCompare(y.last_name, "de") || x.first_name.localeCompare(y.first_name, "de"))
        .map(outClient);
    case "session":
      return [...s.t.session.values()]
        .filter((x) => !a.client_id || x.client_id === a.client_id)
        .sort((x, y) => (x.date === y.date ? (x.id < y.id ? 1 : -1) : x.date < y.date ? 1 : -1))
        .map(outSession);
    case "invoice":
      return [...s.t.invoice.values()]
        .filter((i) => !a.client_id || i.client_id === a.client_id)
        .map(outInvoice)
        .filter((i) => (a.filter === "draft" ? !i.locked : a.filter === "open" ? i.is_open : a.filter === "overdue" ? i.is_overdue : true))
        .sort((x, y) => (x.number === null || y.number === null ? (x.number === null ? (y.number === null ? (x.date < y.date ? 1 : -1) : -1) : 1) : y.number - x.number));
    case "mail_log":
      return clone([...s.t.mail_log.values()].sort((x, y) => (x.at < y.at ? 1 : x.at > y.at ? -1 : x.id < y.id ? 1 : -1)));
    case "supervision": return [...s.t.supervision.values()].sort((x, y) => (x.date === y.date ? (x.id < y.id ? 1 : -1) : x.date < y.date ? 1 : -1)).map(outSupervision);
    case "training": return clone([...s.t.training.values()].sort((x, y) => (x.date === y.date ? (x.id < y.id ? 1 : -1) : x.date < y.date ? 1 : -1)));
    case "appointment":
      return [...s.t.appointment.values()]
        .filter((x) => !a.client_id || x.client_id === a.client_id)
        .sort((x, y) => x.date.localeCompare(y.date) || x.start_time.localeCompare(y.start_time) || x.id.localeCompare(y.id))
        .map(outAppointment);
    case "meet_room":
      return clone([...s.t.meet_room.values()].sort((x, y) => y.created_at.localeCompare(x.created_at)));
  }
}

function outAppointment(a: Appointment): Appointment {
  const c = a.client_id ? s.t.client.get(a.client_id) : undefined;
  const parseM = (hhmm: string) => { const [h, m] = hhmm.split(":").map(Number); return (h || 0) * 60 + (m || 0); };
  const st = parseM(a.start_time), en = st + a.minutes;
  const end_time = `${String(Math.floor((en % 1440) / 60)).padStart(2, "0")}:${String(en % 60).padStart(2, "0")}`;
  const client_name = c ? `${c.last_name} ${c.first_name}`.trim() : "";
  const client_kuerzel = c ? shortOf(c) : "";
  const label = client_name ? (a.title ? `${client_name} – ${a.title}` : client_name) : (a.title || "Termin");
  const place = a.location === "online" ? (a.location_text || "Online (Videotermin)") : a.location === "other" ? a.location_text : (a.location_text || "Praxis");
  const overlaps = a.status === "cancelled" ? [] : [...s.t.appointment.values()]
    .filter((o) => o.id !== a.id && o.status !== "cancelled" && o.date === a.date && parseM(o.start_time) < en && parseM(o.start_time) + o.minutes > st)
    .map((o) => o.id);
  const sess = [...s.t.session.values()].find((x) => x.appointment_id === a.id || (a.client_id && x.client_id === a.client_id && x.date === a.date));
  return { ...clone(a), end_time, client_name, client_kuerzel, label, place, overlaps, session_id: sess?.id ?? null };
}

function getRecord(type: RecordType, id?: Id): unknown {
  if (type === "practice") return outPractice();
  const missing = () => fail("not_found", "Dieser Eintrag ist nicht (mehr) vorhanden.");
  if (!id) return missing();
  switch (type) {
    case "client": return outClient(s.t.client.get(id) ?? missing());
    case "session": return outSession(s.t.session.get(id) ?? missing());
    case "invoice": return outInvoice(s.t.invoice.get(id) ?? missing());
    case "supervision": return outSupervision(s.t.supervision.get(id) ?? missing());
    case "appointment": return outAppointment(s.t.appointment.get(id) ?? missing());
    default: return clone((s.t[type] as Map<Id, unknown>).get(id) ?? missing());
  }
}

// ---------- invoices ----------

function mailValues(i: Stored<Invoice>, c: Client): Record<string, string> {
  const out = outInvoice(i);
  const number = String(i.number ?? out.provisional_number ?? "");
  const due = i.due_on ?? addDays(i.date, practice().payment_term_days);
  return {
    anrede: anrede(c), name: fullName(c), vorname: c.first_name, nachname: c.last_name, rechnungsnummer: number, nummer: number,
    datum: formatDate(i.date), betrag: `${formatMoney(i.amount)} €`, zahlungsmittel: PAYMENT_METHODS[i.payment_method],
    faellig: out.cash ? "" : formatDate(due), praxis: practice().name,
  };
}

function tidy(text: string): string {
  const out: string[] = [];
  for (const line of text.replace(/\r\n/g, "\n").split("\n").map((l) => l.trimEnd())) if (line || (out.length && out[out.length - 1])) out.push(line);
  return out.join("\n").replace(/^\n+|\n+$/g, "");
}

/** The body with the practice's signature under "-- " (as `Practice::signed` in the core). */
function signed(body: string): string {
  const sig = (practice().mail_signature ?? "").trimEnd().replace(/^[\r\n]+/, "");
  if (!sig.trim()) return body;
  const b = body.trimEnd();
  return b ? `${b}\n\n-- \n${sig}` : `-- \n${sig}`;
}

function mailPreview(i: Stored<Invoice>): MailPreview {
  const c = s.t.client.get(i.client_id)!;
  const tpl = templateOf(c);
  const vals = mailValues(i, c);
  return {
    to: c.email, subject: tidy(fill(tpl?.subject ?? "Rechnung ${nummer} vom ${datum}", vals)),
    body: signed(tidy(fill((i.payment_method === "U" ? tpl?.body : tpl?.body_cash) ?? "", vals))), attachment: `${vals.nummer}.pdf`,
  };
}

function invoicePdf(i: Stored<Invoice>): string {
  const p = practice();
  const c = s.t.client.get(i.client_id)!;
  const o = outInvoice(i);
  const number = i.number ?? o.provisional_number;
  // Since 0.2.2 the invoice's own switches count; older invoices as before.
  const own = i.service != null;
  const diag = own ? !!i.print_diagnosis : i.kind === "T" && ((i.show_diagnosis || c.invoice_diagnosis) ? (i.show_diagnosis || c.invoice_diagnosis) === "J" : p.show_diagnosis);
  const svnr = own ? i.print_svnr !== false : i.kind === "T";
  const address = !own || i.print_address !== false;
  const lines: PdfLine[] = p.letterhead.split("\n").map((text, n) => ({ text, bold: n === 0, size: n === 0 ? 13 : 10 }));
  const note = p.status === "training" ? "In Ausbildung unter Supervision" : p.registration_note;
  if (note) lines.push({ text: note, size: 8 });
  lines.push({ text: fullName(c), gap: 36 });
  if (address) lines.push({ text: c.street }, { text: `${c.zip_code} ${c.city}`.trim() });
  lines.push({ text: `${i.finalized_at ? "Rechnung" : "Rechnung (Entwurf)"} Nr. ${number}`, bold: true, size: 15, gap: 30 });
  lines.push({ text: `Datum: ${formatDate(i.date)}` });
  if (svnr && c.svnr) lines.push({ text: `SVNR: ${svnrFull(c)}` });
  if (diag && c.diagnosis) lines.push({ text: `Diagnose (ICD-10): ${c.diagnosis}` });
  const service = (own ? i.service || DEFAULT_SERVICE[i.kind] : INVOICE_KINDS[i.kind]).replace(/\n/g, " ");
  lines.push({ text: `${service}${i.kind === "T" ? `, ${formatUnits(i.units)} Einheit(en) zu je ${p.minutes_per_unit} Minuten` : ""}`, gap: 18 });
  if (own && i.extra_text) lines.push({ text: fill(i.extra_text, mailValues(i, c)).replace(/<\/?[biu]>/g, "") });
  if (p.therapy_method && i.kind === "T") lines.push({ text: `Methode: ${p.therapy_method}` });
  lines.push({ text: `Betrag: ${formatMoney(i.amount)} €`, bold: true, gap: 10 });
  lines.push({ text: p.vat_note, size: 9 });
  if (i.payment_method === "U") {
    lines.push({ text: p.text_transfer, gap: 18 }, { text: `${p.account_holder} · IBAN ${p.iban} · BIC ${p.bic}` });
    if (i.due_on) lines.push({ text: `Zahlbar bis ${formatDate(i.due_on)}` });
  } else lines.push({ text: p.text_cash, gap: 18 }, { text: "Kein Registrierkassenbeleg", size: 9 });
  if (i.remarks) lines.push({ text: i.remarks, gap: 10 });
  lines.push({ text: "Demo-PDF des Mock-Kerns: Das echte Layout kommt aus dem Rust-Kern (Typst).", size: 8, gap: 60 });
  return mockPdf(lines);
}

// ---------- letters (Zeitbestätigung, Informationen für Klient:in) ----------

function letterLines(title: string, paragraphs: string[], signature: boolean): PdfLine[] {
  const p = practice();
  const lines: PdfLine[] = p.letterhead.split("\n").filter((l) => l.trim()).map((text, n) => ({ text, bold: n === 0, size: n === 0 ? 13 : 10 }));
  const note = p.status === "training" ? "In Ausbildung unter Supervision" : p.registration_note;
  if (note) lines.push({ text: note, size: 8 });
  lines.push({ text: formatDate(today()), gap: 30, x: 440 }, { text: title, bold: true, size: 15, gap: 20 });
  // the mock PDF does not wrap: about 90 characters per line
  const wrap = (t: string) => t.split(" ").reduce<string[]>((out, w) => { const last = out[out.length - 1]; if (last !== undefined && (last + " " + w).length <= 90) out[out.length - 1] = last ? `${last} ${w}` : w; else out.push(w); return out; }, [""]);
  for (const para of paragraphs) para.split("\n").flatMap(wrap).forEach((text, i) => lines.push({ text, gap: i === 0 ? 10 : 0 }));
  if (signature && p.signature) lines.push({ text: "[Stempel / Unterschrift]", gap: 30 });
  lines.push({ text: "Demo-PDF des Mock-Kerns: Das echte Layout kommt aus dem Rust-Kern (Typst).", size: 8, gap: 60 });
  return lines;
}

/** As `letters::confirmation_sentence` in the core. */
export function confirmationSentence(c: Client, date: string, start: string, minutes: number | null): string {
  const who = c.gender === "F" ? `Frau ${fullName(c)}` : c.gender === "M" ? `Herr ${fullName(c)}` : fullName(c);
  const hhmm = (m: number) => { const x = m % 1440; return `${String(Math.floor(x / 60)).padStart(2, "0")}:${String(x % 60).padStart(2, "0")}`; };
  const at = start ? Number(start.slice(0, 2)) * 60 + Number(start.slice(3, 5)) : null;
  const when = at !== null && minutes ? `am ${formatDate(date)} von ${hhmm(at)} bis ${hhmm(at + minutes)} Uhr einen Termin`
    : at !== null ? `am ${formatDate(date)} um ${hhmm(at)} Uhr einen Termin`
      : minutes ? `am ${formatDate(date)} einen Termin (Dauer: ${minutes} Minuten)` : `am ${formatDate(date)} einen Termin`;
  return `Hiermit bestätige ich, dass ${who} ${when} in meiner Praxis wahrgenommen hat.`;
}

function infoReady(c: Client, needEmail: boolean): void {
  if (!(c.client_info ?? "").trim()) invalid("In der Akte stehen noch keine Informationen (Bearbeiten → Informationen).");
  if (needEmail && !c.email) fail("no_email", "In der Akte ist keine E-Mail-Adresse eingetragen.");
  if (!c.invoice_password) invalid("In der Akte fehlt das Passwort für Rechnungen.");
}

function infoSubject(): string {
  const p = practice();
  const sender = (p.sender_name || p.name).trim();
  return sender ? `Informationen von ${sender}` : "Informationen";
}

function infoPdf(c: Client): string {
  const text = (c.client_info ?? "").trim();
  if (!text) invalid("In der Akte stehen noch keine Informationen (Bearbeiten → Informationen).");
  return mockPdf(letterLines(`Informationen für ${fullName(c)}`, text.split(/\n\n+/), false));
}

function multiDeviceOffline(): boolean {
  // Once sync is configured, finalising always needs the server (it hands out the number), with one device too.
  return s.sync.server_url.includes("ausfall");
}

function finalize(i: Stored<Invoice>): void {
  if (i.finalized_at) return;
  if (multiDeviceOffline()) fail("offline_multi_device", "Zum Abschließen ist eine Verbindung zum Sync-Server nötig.");
  i.number = nextNumber(Number(i.date.slice(0, 4)));
  i.finalized_at = nowIso();
  changed();
}

function addLog(m: Omit<MailLog, "id" | "at" | "copy" | "via"> & { via?: MailLog["via"] }): void {
  const entry: MailLog = { id: uuid7(), at: nowIso(), copy: m.ok && m.via !== "program" && practice().mail_copy, via: "", ...m };
  s.t.mail_log.set(entry.id, entry);
}

function smtpReady(): void {
  const p = practice();
  if (!p.smtp_host || !p.sender_email) fail("smtp_not_configured", "Der E-Mail-Versand ist noch nicht eingerichtet (Einstellungen → E-Mail).");
}

/** Subject + body edited in the send dialog (both or neither), as `invoices::edited` in the core. */
function editedMail(a: { subject?: unknown; body?: unknown }): { subject: string; body: string } | null {
  if (typeof a.subject !== "string" || typeof a.body !== "string") return null;
  const subject = a.subject.split(/[\r\n]+/).map((l) => l.trim()).filter(Boolean).join(" ");
  if (!subject) invalid("Der Betreff fehlt.");
  if ([...subject].length > 300 || [...a.body].length > 20000) invalid("Betreff oder Text sind zu lang.");
  return { subject, body: a.body.replace(/\r\n/g, "\n").trimEnd() };
}

function send(i: Stored<Invoice>, again = false, edit: { subject: string; body: string } | null = null): Invoice {
  const c = s.t.client.get(i.client_id)!;
  if (i.sent_at && !again) fail("already_sent", "Diese Rechnung wurde schon verschickt.");
  if (!c.email) fail("no_email", "In der Akte ist keine E-Mail-Adresse eingetragen.");
  smtpReady();
  finalize(i);
  const preview = { ...mailPreview(i), ...(edit ?? {}) };
  if (c.email.toLowerCase().includes("fehler")) {
    i._send_failed = true;
    const error = "Der Mailserver hat die Verbindung abgelehnt (Demo: Adresse enthält „fehler“).";
    addLog({ client_id: c.id, invoice_id: i.id, recipient: c.email, kind: "rechnung", subject: preview.subject, ok: false, error });
    fail("smtp_failed", `Die Rechnung ist abgeschlossen, aber die E-Mail wurde nicht verschickt: ${error}`);
  }
  i._send_failed = false;
  i.sent_at = nowIso();
  i.sent_to = c.email;
  addLog({ client_id: c.id, invoice_id: i.id, recipient: c.email, kind: "rechnung", subject: preview.subject, ok: true, error: "" });
  changed();
  return outInvoice(i);
}

// ---------- vault, devices, sync ----------

function appState(): AppState {
  if (s.stage === "unlocked" && s.auto_lock_minutes > 0 && Date.now() - s.last_touch > s.auto_lock_minutes * 60000) s.stage = "locked";
  return {
    stage: s.stage, practice_name: s.stage === "unlocked" ? s.practice?.name ?? "" : "", device_label: s.device_label,
    version: mockAppVersion, auto_lock_minutes: s.auto_lock_minutes,
  };
}

function strength(passphrase: string): { score: 0 | 1 | 2 | 3 | 4; ok: boolean; hint: string } {
  const n = [...passphrase].length;
  const classes = [/[a-zäöüß]/, /[A-ZÄÖÜ]/, /\d/, /[^\p{L}\d]/u].filter((r) => r.test(passphrase)).length;
  const distinct = new Set(passphrase.toLowerCase()).size;
  let score: 0 | 1 | 2 | 3 | 4 = 0;
  if (n >= 20 && classes >= 2) score = 4;
  else if (n >= 16 || (n >= 12 && classes >= 3)) score = 3;
  else if (n >= 12) score = 2;
  else if (n >= 8) score = 1;
  if (distinct < 6 && score > 1) score = 1;
  const ok = n >= 12 && score >= 2;
  const hint = n === 0 ? "" : n < 12 ? `Noch ${12 - n} Zeichen: mindestens 12 Zeichen.`
    : !ok ? "Zu einfach: mehr verschiedene Zeichen verwenden."
    : score < 3 ? "In Ordnung. Stärker wird sie mit mehreren Wörtern, Ziffern oder Zeichen."
    : score < 4 ? "Gut." : "Sehr gut.";
  return { score, ok, hint };
}

function checkPassphrase(passphrase: string): void {
  if (!strength(passphrase).ok) fail("weak_passphrase", "Das Passwort ist zu schwach: mindestens 12 Zeichen, nicht nur ein paar gleiche.");
}

function syncStatus(): SyncStatus {
  const url = s.sync.server_url;
  const offline = url.includes("ausfall");
  return {
    server_url: url, state: !url ? "off" : offline ? "offline" : s.sync.syncing ? "syncing" : "idle",
    error: offline ? "Der Sync-Server ist nicht erreichbar. Änderungen bleiben auf diesem Gerät und werden später übertragen." : "",
    last_sync: s.sync.last_sync, pending: s.sync.pending, devices: s.devices.filter((d) => !d.revoked).length, epoch: s.epoch, update_needed: false,
    outdated: s.devices.filter((d) => d.outdated && !d.revoked).map((d) => d.label),
  };
}

function checkUrl(url: string): void {
  if (!/^https?:\/\/[^\s/]+/.test(url)) invalid("Die Server-Adresse muss mit http:// oder https:// beginnen.");
}

function pairingState(): PairingState {
  const p = s.pairing ?? fail("no_pairing", "Es läuft keine Kopplung.");
  if ((p.state === "waiting" || p.state === "confirm") && Date.now() > p.expires) { p.state = "expired"; if (p.timer) clearTimeout(p.timer); }
  return { state: p.state, check_number: p.state === "confirm" || p.state === "done" ? p.check_number : "" };
}

function checkNumber(): string {
  return String(100000 + (((randomBytes(1)[0] << 16) | (randomBytes(1)[0] << 8) | randomBytes(1)[0]) % 900000));
}

function later(ms: number, fn: () => void): ReturnType<typeof setTimeout> | null {
  if (ms <= 0) { fn(); return null; }
  return setTimeout(fn, ms);
}

function needUnlocked(): void {
  appState();
  if (s.stage !== "unlocked") fail("locked", "Die Anwendung ist gesperrt.");
}

// ---------- dispatch ----------

// ---------- self-update (the real one lives in the Tauri shell, see src-tauri/src/update.rs) ----------

/** What the mock's update feeds offer (`offer` = stable feed, `rcOffer` = rc feed, read only on the rc channel);
 *  `fail` = the check fails with that message. Tests set it directly. */
type MockOffer = { version: string; notes: string };
export const mockUpdate: { offer: MockOffer | null; rcOffer: MockOffer | null; fail: string; installable: boolean; channel: UpdateChannel } = {
  offer: null, rcOffer: null, fail: "", installable: true, channel: "stable",
};
const UPDATE_SIZE = 4_000_000;
let upd: UpdateStatus = { phase: "idle", downloaded: 0, total: null, error: "" };
let updPending: { version: string; notes: string } | null = null;
let mockAppVersion = MOCK_VERSION;

function updateCheck(): UpdateCheck {
  if (upd.phase === "downloading" || upd.phase === "installing") fail("update_failed", "Ein Update wird gerade installiert.");
  if (mockUpdate.fail) fail("update_failed", mockUpdate.fail);
  // same rules as src-tauri/src/update.rs: stable takes finals only, rc takes the higher of both feeds
  const pre = (v: string) => v.split("+")[0].includes("-");
  const newer = (o: MockOffer | null) => (o && compareVersions(o.version, mockAppVersion) > 0 ? o : null);
  const stable = newer(mockUpdate.offer && !pre(mockUpdate.offer.version) ? mockUpdate.offer : null);
  const rc = mockUpdate.channel === "rc" ? newer(mockUpdate.rcOffer) : null;
  const offer = stable && rc ? (compareVersions(rc.version, stable.version) > 0 ? rc : stable) : stable ?? rc;
  updPending = offer;
  upd = { phase: "idle", downloaded: 0, total: null, error: "" };
  return {
    current: mockAppVersion,
    channel: mockUpdate.channel,
    available: offer && { version: offer.version, prerelease: pre(offer.version), notes: offer.notes, date: today(), installable: mockUpdate.installable },
  };
}

/** Each status call moves the fake download on by a quarter; then "installing", then a fake restart (locked, new version). */
function updateStatus(): UpdateStatus {
  if (upd.phase === "downloading") {
    upd.downloaded = Math.min(UPDATE_SIZE, upd.downloaded + UPDATE_SIZE / 4);
    if (upd.downloaded >= UPDATE_SIZE) upd.phase = "installing";
  } else if (upd.phase === "installing") {
    if (s.stage === "unlocked") s.stage = "locked";
    mockAppVersion = updPending?.version ?? mockAppVersion;
    updPending = null;
    upd = { phase: "idle", downloaded: 0, total: null, error: "" };
  }
  return clone(upd);
}

const OPEN = new Set(["open_website", "open_support", "update_check", "update_install", "update_status", "update_channel", "update_channel_set", "app_state", "setup_begin", "setup_info", "setup_recovery_sheet", "pairing_cancel", "setup_confirm", "setup_cancel", "unlock", "lock",
  "passphrase_strength", "pairing_join", "pairing_state", "recover", "recovery_key_check", "disk_check"]);

export async function mockCall(cmd: string, args: unknown): Promise<unknown> {
  const a = (args ?? {}) as Record<string, any>;
  await sleep(cmd === "unlock" || cmd === "setup_begin" || cmd === "change_passphrase" || cmd === "recover" ? mockConfig.unlockDelay : mockConfig.delay);
  if (cmd.startsWith("dictation_")) {   // mock-dictation.ts; the microphone and downloads only while unlocked
    if (cmd === "dictation_start" || cmd === "dictation_download") needUnlocked();
    return dictationCall(cmd, a);
  }
  if (!OPEN.has(cmd)) needUnlocked();
  switch (cmd) {
    // state and vault
    case "app_state": return appState();
    case "setup_begin": {
      if (s.stage !== "new") fail("already_set_up", "Auf diesem Gerät ist schon eine Praxis eingerichtet.");
      if (!String(a.practice_name ?? "").trim()) invalid("Der Name der Praxis fehlt.");
      if (!String(a.device_label ?? "").trim()) invalid("Der Name des Geräts fehlt.");
      checkPassphrase(a.passphrase);
      s.pending_practice_name = a.practice_name.trim();
      s.device_label = a.device_label.trim();
      s.passphrase = a.passphrase;
      s.practice_id = uuid7();
      s.recovery = keyGroups(randomBytes(32));
      const first = randomBytes(1)[0] % RECOVERY_GROUPS;
      const second = (first + 1 + (randomBytes(1)[0] % (RECOVERY_GROUPS - 1))) % RECOVERY_GROUPS;
      s.confirm = [first, second].sort((x, y) => x - y);
      s.stage = "setup_pending";
      const info: RecoveryInfo = { practice_id: s.practice_id, groups: [...s.recovery], confirm: [...s.confirm] };
      return info;
    }
    case "setup_info": {
      if (s.stage !== "setup_pending" || !s.recovery) fail("no_setup", "Es läuft keine Einrichtung.");
      const info: RecoveryInfo = { practice_id: s.practice_id, groups: [...s.recovery], confirm: [...s.confirm] };
      return info;
    }
    case "setup_recovery_sheet": {
      if (s.stage !== "setup_pending" || !s.recovery) fail("no_setup", "Es läuft keine Einrichtung.");
      const g = s.recovery;
      return {
        pdf: mockPdf([
          { text: "easyPrax: Wiederherstellungsblatt", bold: true, size: 20 },
          { text: `Praxis: ${s.pending_practice_name}`, gap: 14 }, { text: `Erstellt am ${formatDate(today())}` },
          { text: `Praxis-Kennung: ${s.practice_id}` },
          { text: "Wiederherstellungsschlüssel", bold: true, size: 14, gap: 24 },
          { text: g.slice(0, 7).join("  "), size: 16, gap: 8, bold: true }, { text: g.slice(7).join("  "), size: 16, gap: 6, bold: true },
          { text: "Was tun, wenn ein Gerät verloren geht oder kaputt ist?", bold: true, gap: 28 },
          { text: "Auf einem neuen Gerät easyPrax installieren, „Mit Wiederherstellungsschlüssel einrichten“" },
          { text: "wählen und den Schlüssel von diesem Blatt eintippen." },
          { text: "Aufbewahrung", bold: true, gap: 18 },
          { text: "Bei den wichtigen Unterlagen aufbewahren, getrennt vom Gerät. Niemals fotografieren," },
          { text: "scannen oder in einer Cloud speichern. Ohne Gerät und ohne dieses Blatt sind die Daten" },
          { text: "endgültig verloren: Niemand, auch nicht der Betreiber, kann sie wiederherstellen." },
          { text: "Demo-PDF des Mock-Kerns (ohne QR-Code).", size: 8, gap: 60 },
        ]),
      };
    }
    case "setup_confirm": {
      if (s.stage !== "setup_pending" || !s.recovery) fail("no_setup", "Es läuft keine Einrichtung.");
      for (const i of s.confirm) {
        if (normalizeKeyText(String(a.answers?.[i] ?? "")) !== s.recovery[i]) fail("recovery_mismatch", `Gruppe ${i + 1} stimmt nicht mit dem Wiederherstellungsblatt überein.`);
      }
      seed(s.pending_practice_name);
      s.recovery = null; s.confirm = [];
      s.stage = "unlocked"; s.last_touch = Date.now();
      return appState();
    }
    case "setup_cancel": {
      if (s.stage !== "setup_pending") fail("no_setup", "Es läuft keine Einrichtung.");
      s = freshState();
      return appState();
    }
    case "unlock": {
      if (s.stage === "new" || s.stage === "setup_pending") fail("not_set_up", "Auf diesem Gerät ist noch keine Praxis eingerichtet.");
      if (a.passphrase !== s.passphrase) fail("wrong_passphrase", "Das Passwort stimmt nicht.");
      s.stage = "unlocked"; s.last_touch = Date.now();
      return appState();
    }
    case "lock":
      if (s.stage === "unlocked") s.stage = "locked";
      wordFolder = false;
      return appState();
    case "change_passphrase":
      if (a.old !== s.passphrase) fail("wrong_passphrase", "Das bisherige Passwort stimmt nicht.");
      checkPassphrase(a.new);
      s.passphrase = a.new;
      return {};
    case "passphrase_strength": return strength(String(a.passphrase ?? ""));
    case "set_auto_lock": {
      const m = Number(a.minutes);
      if (!Number.isInteger(m) || m < 1 || m > 240) invalid("Automatisch sperren: 1 bis 240 Minuten.");
      s.auto_lock_minutes = m;
      return appState();
    }
    case "touch": s.last_touch = Date.now(); return {};

    // records
    case "list": return listRecords(a as { type: RecordType });
    case "get": return getRecord(a.type, a.id);
    case "save": return saveRecord(a.type, a.id, a.fields ?? {});
    case "remove": return removeRecord(a.type, a.id);
    case "blob_put": {
      if (!a.data) invalid("Die Datei ist leer.");
      const size = Math.floor((String(a.data).length * 3) / 4);
      const max = a.purpose === "file" ? 20 : 5;
      if (size > max * 1024 * 1024) invalid(`Die Datei ist zu groß (höchstens ${max} MB).`);
      const ref: BlobRef = { id: uuid7(), size, mime: a.mime, name: a.name };
      s.blobs.set(ref.id, { data: a.data, mime: a.mime, name: a.name });
      s.refs.set(ref.id, ref);
      return ref;
    }
    case "blob_get": return clone(s.blobs.get(a.id) ?? fail("not_found", "Diese Datei ist nicht (mehr) vorhanden."));

    // invoices
    case "import_preview": return importCheck(a.kind, String(a.text ?? ""), a.mapping, false, a.match_by, !!a.overwrite);
    case "import_run": {
      const p = importCheck(a.kind, String(a.text ?? ""), a.mapping, true, a.match_by, !!a.overwrite);
      return { created: p.ok - p.updated, updated: p.updated, skipped: p.failed, truncated: p.truncated };
    }
    case "payment_preview": return paymentPreview(String(a.text ?? ""), a.column, a.amount_column, a.date_column);
    case "payment_run": {
      const rows = (a.rows ?? []) as { id: string; paid_on: string }[];
      if (!rows.length) invalid("Nichts zu übernehmen: keine Zeile ist angehakt.");
      const seen = new Set<string>();
      for (const r of rows) {
        if (seen.has(r.id)) invalid("Eine Rechnung kommt zweimal vor.");
        seen.add(r.id);
        const i = s.t.invoice.get(r.id) ?? fail("not_found", "Diese Rechnung gibt es nicht (mehr).");
        if (!outInvoice(i).is_open) invalid(`Rechnung ${i.number ?? ""} ist nicht mehr offen.`);
        if (!isDate(r.paid_on) || r.paid_on > today()) invalid("Das Zahlungsdatum darf nicht in der Zukunft liegen.");
      }
      for (const r of rows) {
        const i = s.t.invoice.get(r.id)!;
        i.paid_on = r.paid_on;
        i.last_paid_on = r.paid_on;
      }
      changed();
      return { paid: rows.length };
    }
    case "import_word_folder": {
      practice();
      wordFolder = true;
      return { folder: "Protokolle (Beispiel)", files: mockWordFiles().filter((f) => f.name.endsWith(".docx")).length, old_format: 1 };
    }
    case "import_word_preview": return wordCheck(String(a.pattern ?? ""), String(a.field_id ?? ""), false);
    case "import_word_run": {
      const p = wordCheck(String(a.pattern ?? ""), String(a.field_id ?? ""), true);
      const filled = p.rows.filter((r) => r.action === "fill").length;
      return { created: p.ok - filled, filled, skipped: p.failed };
    }
    case "delete_all_data": return deleteAll(String(a.confirm ?? ""), !!a.settings);
    case "client_destroy": return destroyClient(String(a.client_id ?? ""), String(a.confirm ?? ""));
    case "invoice_edit": return editFinal(String(a.id ?? ""), (a.fields ?? {}) as Record<string, unknown>);
    case "invoice_defaults": return defaults(a as { client_id: Id });
    case "invoice_pdf": {
      const i = named(a.id);
      return { pdf: invoicePdf(i), filename: `${i.number ?? "Entwurf"}.pdf` };
    }
    case "invoice_mail_preview": return mailPreview(named(a.id));
    case "invoice_finalize": {
      const i = s.t.invoice.get(a.id) ?? fail("not_found", "Diese Rechnung gibt es nicht (mehr).");
      if (i.finalized_at) fail("invoice_locked", "Die Rechnung ist schon abgeschlossen.");
      finalize(i);
      return outInvoice(i);
    }
    case "invoice_send": {
      const edit = editedMail(a);
      return send(named(a.id), !!a.again, edit);
    }
    case "invoice_mail_open": {
      // Simulated: no mail program in the browser; the invoice becomes final and counts as sent, as in the app.
      const i = named(a.id);
      const c = s.t.client.get(i.client_id)!;
      if (i.sent_at && !a.again) fail("already_sent", "Diese Rechnung wurde schon verschickt.");
      if (!c.invoice_password) invalid("In der Akte fehlt das Passwort für Rechnungen.");
      finalize(i);
      const preview = mailPreview(i);
      i._send_failed = false;
      i.sent_at = nowIso();
      i.sent_to = c.email;
      addLog({ client_id: c.id, invoice_id: i.id, recipient: c.email, kind: "rechnung", subject: preview.subject, ok: true, error: "", via: "program" });
      changed();
      return outInvoice(i);
    }
    case "invoice_set_paid": {
      const i = s.t.invoice.get(a.id) ?? fail("not_found", "Diese Rechnung gibt es nicht (mehr).");
      if (!i.finalized_at) invalid("Ein Entwurf kann nicht bezahlt sein: zuerst abschließen.");
      if (i.payment_method !== "U") invalid("Bar- und Kartenrechnungen sind mit dem Ausstellen bezahlt.");
      if (a.paid_on !== null) {
        if (!isDate(a.paid_on)) invalid("Bezahlt am: bitte ein Datum eingeben.");
        if (a.paid_on > today()) invalid("Das Zahlungsdatum darf nicht in der Zukunft liegen.");
        i.last_paid_on = a.paid_on;
      }
      i.paid_on = a.paid_on;
      changed();
      return outInvoice(i);
    }
    case "invoice_export": {
      const i = named(a.id);
      if (!i.finalized_at) invalid("Nur abgeschlossene Rechnungen lassen sich speichern.");
      return {}; // the mock has no file system; in the browser the UI offers the preview PDF as a download
    }
    case "file_export":
      if (!s.blobs.has(a.id)) fail("not_found", "Diese Datei ist nicht (mehr) vorhanden.");
      return {}; // no file system in the browser: the UI offers a download instead
    case "client_notes_pdf": {
      const c = s.t.client.get(a.client_id) ?? fail("not_found", "Diese Akte gibt es nicht (mehr).");
      const fields = sorted(s.t.session_field);
      const own = [...s.t.session.values()].filter((x) => x.client_id === c.id).map(outSession).sort((x, y) => (x.nr ?? 0) - (y.nr ?? 0));
      const lines: PdfLine[] = [{ text: "Sitzungsprotokolle", size: 18, bold: true }, { text: `${fullName(c)} · ${a.public_only ? "nur öffentliche Felder" : "alle Felder"}` }];
      for (const x of own) {
        lines.push({ text: `Sitzung ${x.nr} · ${x.date}`, bold: true });
        const texts = a.public_only ? fields.filter((f) => f.public).map((f) => ({ label: f.label, text: x.entries[f.id]?.text ?? "" })) : x.texts ?? [];
        for (const t of texts) if (t.text.trim()) lines.push({ text: `${t.label}: ${t.text}` });
      }
      return { pdf: mockPdf(lines), filename: `Sitzungsprotokolle-${shortOf(c)}${a.public_only ? "-oeffentlich" : ""}.pdf` };
    }
    case "client_notes_export":
      if (!s.t.client.has(a.client_id)) fail("not_found", "Diese Akte gibt es nicht (mehr).");
      return {}; // no file system in the browser: the UI offers the preview PDF as a download
    // letters (letters.rs): Zeitbestätigung of a session, information for the client as an encrypted ZIP
    case "session_time_confirmation": {
      const x = s.t.session.get(a.session_id) ?? fail("not_found", "Diese Sitzung gibt es nicht (mehr).");
      const start = String(a.start ?? "").trim();
      if (start && !/^([01]\d|2[0-3]):[0-5]\d$/.test(start)) invalid("Beginn: bitte eine Uhrzeit wie 10:00 eingeben (oder leer lassen).");
      const pdf = mockPdf(letterLines("Zeitbestätigung", [confirmationSentence(s.t.client.get(x.client_id)!, x.date, start, x.minutes)], true));
      const ref: BlobRef = { id: uuid7(), size: Math.floor((pdf.length * 3) / 4), mime: "application/pdf", name: `Zeitbestätigung-${x.date}.pdf` };
      s.blobs.set(ref.id, { data: pdf, mime: ref.mime, name: ref.name });
      s.refs.set(ref.id, ref);
      const session = saveRecord("session", x.id, { files: [...x.files, ref] }) as Session;
      return { session, file: clone(ref), pdf };
    }
    case "client_info_pdf": {
      const c = s.t.client.get(a.client_id) ?? fail("not_found", "Diese Akte gibt es nicht (mehr).");
      return { pdf: infoPdf(c), filename: "Informationen.pdf" };
    }
    case "client_info_send": {
      const c = s.t.client.get(a.client_id) ?? fail("not_found", "Diese Akte gibt es nicht (mehr).");
      infoReady(c, true);
      smtpReady();
      const subject = infoSubject();
      if (c.email.toLowerCase().includes("fehler")) {
        const error = "Der Mailserver hat die Verbindung abgelehnt (Demo: Adresse enthält „fehler“).";
        addLog({ client_id: c.id, invoice_id: null, recipient: c.email, kind: "info", subject, ok: false, error });
        fail("smtp_failed", `Die E-Mail wurde nicht verschickt: ${error}`);
      }
      addLog({ client_id: c.id, invoice_id: null, recipient: c.email, kind: "info", subject, ok: true, error: "" });
      changed();
      return { to: c.email };
    }
    case "client_info_mail_open": {
      // Simulated: no mail program and no file system in the browser.
      const c = s.t.client.get(a.client_id) ?? fail("not_found", "Diese Akte gibt es nicht (mehr).");
      infoReady(c, false);
      addLog({ client_id: c.id, invoice_id: null, recipient: c.email, kind: "info", subject: infoSubject(), ok: true, error: "", via: "program" });
      changed();
      return { to: c.email };
    }
    case "copy_invoice_password": {
      const c = s.t.client.get(a.client_id) ?? fail("not_found", "Diese Akte gibt es nicht (mehr).");
      const clip = typeof navigator !== "undefined" ? navigator.clipboard : undefined;
      try { await clip?.writeText(c.invoice_password); } catch { /* no clipboard permission in this browser */ }
      if (s.clipboard_timer) clearTimeout(s.clipboard_timer);
      s.clipboard_timer = clip ? setTimeout(() => { clip.writeText("").catch(() => {}); }, 60000) : null;
      return {};
    }
    case "smtp_test": {
      smtpReady();
      const to = String(a.to ?? "");
      if (!/^[^\s@]+@[^\s@]+\.[^\s@]+$/.test(to)) invalid("Bitte eine gültige E-Mail-Adresse eingeben.");
      const subject = "easyPrax: Testmail";
      if (to.toLowerCase().includes("fehler") || !s.smtp_password) {
        const error = s.smtp_password ? "Der Mailserver hat die Verbindung abgelehnt (Demo: Adresse enthält „fehler“)." : "Anmeldung am Mailserver fehlgeschlagen: kein Passwort gespeichert.";
        addLog({ client_id: null, invoice_id: null, recipient: to, kind: "test", subject, ok: false, error });
        fail("smtp_failed", `Die Testmail wurde nicht verschickt: ${error}`);
      }
      addLog({ client_id: null, invoice_id: null, recipient: to, kind: "test", subject, ok: true, error: "" });
      return {};
    }

    // sync and devices
    case "sync_status": return syncStatus();
    case "sync_configure": {
      const url = String(a.server_url ?? "").trim();
      if (url) checkUrl(url);
      if (url.includes("offline")) fail("offline", "Der Sync-Server ist nicht erreichbar. Die Adresse wurde nicht gespeichert.");
      s.sync.server_url = url;
      if (!url) { s.sync.pending = 0; s.sync.last_sync = null; }
      else if (!url.includes("ausfall")) { s.sync.last_sync = nowIso(); s.sync.pending = 0; }
      return syncStatus();
    }
    case "sync_now": {
      if (!s.sync.server_url) fail("sync_off", "Die Synchronisierung ist nicht eingerichtet.");
      if (s.sync.server_url.includes("ausfall")) return syncStatus();
      s.sync.syncing = true;
      await sleep(mockConfig.syncDelay);
      s.sync.syncing = false; s.sync.pending = 0; s.sync.last_sync = nowIso();
      return syncStatus();
    }
    case "devices": return clone(s.devices);
    case "device_rename": {
      const d = s.devices.find((x) => x.id === a.id) ?? fail("not_found", "Dieses Gerät gibt es nicht (mehr).");
      const label = String(a.label ?? "").trim();
      if (!label) invalid("Der Name des Geräts fehlt.");
      d.label = label;
      if (d.this_device) s.device_label = label;
      return {};
    }
    case "device_revoke": {
      if (!checkRecoveryKey(String(a.recovery_key ?? "")).ok) fail("bad_recovery_key", "Der Wiederherstellungsschlüssel stimmt nicht.");
      const d = s.devices.find((x) => x.id === a.id) ?? fail("not_found", "Dieses Gerät gibt es nicht (mehr).");
      if (d.this_device) fail("invalid", "Dieses Gerät kann sich nicht selbst entfernen.");
      if (d.revoked) fail("not_found", "Dieses Gerät wurde schon entfernt.");
      d.revoked = true;
      s.epoch += 1;
      return { epoch: s.epoch };
    }
    case "rotate_key": {
      if (!checkRecoveryKey(String(a.recovery_key ?? "")).ok) fail("bad_recovery_key", "Der Wiederherstellungsschlüssel stimmt nicht.");
      s.epoch += 1;
      return { epoch: s.epoch };
    }
    case "export_data": {
      if (a.passphrase !== s.passphrase) fail("wrong_passphrase", "Das Passwort stimmt nicht.");
      return { files: 12, missing: [] };
    }
    case "backup_status": {
      const due = !s.last_backup || (Date.now() - Date.parse(s.last_backup)) >= 7 * 86400000;
      return { last_backup: s.last_backup, due };
    }
    case "backup_create": {
      s.last_backup = nowIso();
      return { size: 16384, records: s.t.client.size + s.t.session.size + s.t.invoice.size, blobs: s.blobs.size, missing_blobs: 0, last_backup: s.last_backup };
    }
    case "backup_restore": {
      if (s.stage !== "new") fail("already_set_up", "Auf diesem Gerät ist schon eine Praxis eingerichtet.");
      if (!checkRecoveryKey(String(a.recovery_key ?? "")).ok) fail("bad_recovery_key", "Der Wiederherstellungsschlüssel stimmt nicht.");
      if (!String(a.device_label ?? "").trim()) invalid("Der Name des Geräts fehlt.");
      checkPassphrase(a.passphrase);
      s.passphrase = a.passphrase; s.device_label = a.device_label.trim(); s.practice_id = MOCK_PRACTICE_ID;
      seed("Praxis Muster (Sicherung)");
      s.last_backup = nowIso();
      s.stage = "unlocked"; s.last_touch = Date.now();
      return appState();
    }
    case "appointment_save_series": {
      if (!a.id && a.repeat) {
        const sid = uuid7();
        const interval = Math.max(1, Number(a.repeat.interval_weeks) || 1);
        const count = Math.min(104, Number(a.repeat.count) || 104);
        const until = a.repeat.until ? String(a.repeat.until) : null;
        const out: Appointment[] = [];
        let cur = String(a.fields?.date ?? today());
        while (out.length < count && (!until || cur <= until)) {
          out.push(saveRecord("appointment", undefined, { ...a.fields, date: cur, series_id: sid, series_interval_weeks: interval }) as Appointment);
          cur = addDays(cur, interval * 7);
        }
        return out;
      }
      if (a.id && a.scope === "following") {
        const old = s.t.appointment.get(a.id) ?? fail("not_found", "Dieser Termin ist nicht (mehr) vorhanden.");
        const first = saveRecord("appointment", a.id, a.fields ?? {}) as Appointment;
        const delta = Math.round((Date.parse(first.date) - Date.parse(old.date)) / 86400000);
        const out: Appointment[] = [first];
        if (old.series_id) {
          for (const o of [...s.t.appointment.values()]) {
            if (o.id !== old.id && o.series_id === old.series_id && (o.date > old.date || (o.date === old.date && o.start_time > old.start_time))) {
              const patch = { ...(a.fields ?? {}), date: delta ? addDays(o.date, delta) : o.date };
              out.push(saveRecord("appointment", o.id, patch) as Appointment);
            }
          }
        }
        return out;
      }
      return [saveRecord("appointment", a.id || undefined, a.fields ?? {})];
    }
    case "appointment_remove_series": {
      const target = s.t.appointment.get(a.id) ?? fail("not_found", "Dieser Termin ist nicht (mehr) vorhanden.");
      let removed = 1;
      s.t.appointment.delete(target.id);
      if (a.scope === "following" && target.series_id) {
        for (const o of [...s.t.appointment.values()]) {
          if (o.series_id === target.series_id && (o.date > target.date || (o.date === target.date && o.start_time > target.start_time))) {
            s.t.appointment.delete(o.id);
            removed++;
          }
        }
      }
      changed();
      return { removed };
    }
    case "calendar_ics": {
      const all = (listRecords({ type: "appointment" }) as Appointment[]).filter((x) => !a.id ? x.status !== "cancelled" : x.id === a.id);
      const ics = ["BEGIN:VCALENDAR", "VERSION:2.0", "PRODID:-//easyPrax//Kalender//DE",
        ...all.flatMap((x) => ["BEGIN:VEVENT", `UID:${x.id}@easyprax`, `SUMMARY:${a.names === "full" ? x.label : a.names === "initials" && x.client_kuerzel ? `Termin ${x.client_kuerzel}` : x.client_id ? "Termin" : x.title}`, "END:VEVENT"]),
        "END:VCALENDAR"].join("\r\n") + "\r\n";
      return { ics, filename: a.id ? "Termin.ics" : `easyPrax-Kalender-${today()}.ics`, count: all.length };
    }
    case "calendar_export": return { count: s.t.appointment.size };
    case "appointment_mail_preview": {
      const ap = outAppointment(s.t.appointment.get(a.id) ?? fail("not_found", "Termin nicht gefunden."));
      const c = (ap.client_id ? s.t.client.get(ap.client_id) : undefined) ?? fail("invalid", "Dieser Termin ist keiner Akte zugeordnet.");
      const kind = a.kind || "invite";
      return {
        to: c.email,
        subject: `${kind === "cancel" ? "Terminabsage" : kind === "remind" ? "Terminerinnerung" : "Terminbestätigung"}: ${formatDate(ap.date)} um ${ap.start_time} Uhr`,
        body: `${anrede(c)},\n\nTermin am ${formatDate(ap.date)} um ${ap.start_time} Uhr (${ap.minutes} Minuten).\nOrt: ${ap.place}`,
        attachment: kind === "invite" ? "termin.ics" : "",
      };
    }
    case "appointment_mail_send": {
      const ap = s.t.appointment.get(a.id) ?? fail("not_found", "Termin nicht gefunden.");
      const c = (ap.client_id ? s.t.client.get(ap.client_id) : undefined) ?? fail("invalid", "Dieser Termin ist keiner Akte zugeordnet.");
      if (!c.email && a.mode !== "program") fail("no_email", "In der Akte ist keine E-Mail-Adresse eingetragen.");
      const log: MailLog = { id: uuid7(), at: nowIso(), client_id: c.id, invoice_id: null, recipient: c.email, kind: a.kind || "invite", subject: a.subject || `Termin ${formatDate(ap.date)}`, ok: true, error: "", copy: false, via: a.mode === "program" ? "program" : "" };
      s.t.mail_log.set(log.id, log);
      return { to: c.email };
    }
    case "calendar_reminders_due": {
      const tmr = addDays(today(), 1);
      return (listRecords({ type: "appointment" }) as Appointment[])
        .filter((x) => x.date === tmr && x.status === "planned" && x.client_id && s.t.client.get(x.client_id)?.email)
        .map((x) => ({ id: x.id, client_id: x.client_id!, client_name: x.client_name ?? "", email: s.t.client.get(x.client_id!)!.email, date: x.date, start_time: x.start_time, minutes: x.minutes }));
    }
    case "calendar_reminders_send": {
      const ids: Id[] = a.ids?.length ? a.ids : [];
      return { sent: ids.length, failed: 0, errors: [] };
    }
    case "video_status": return { enabled: s.meet_enabled, key_registered: s.meet_enabled, meet_url: "https://meet.easyprax.at" };
    case "video_client_create": {
      const c = s.t.client.get(a.client_id) ?? fail("not_found", "Diese Akte gibt es nicht (mehr).");
      s.meet_enabled = true;
      const exp = new Date(Date.now() + 365 * 86400000).toISOString();
      const room = b32encode(randomBytes(12)).toLowerCase();
      c.video_links = {
        therapist: `https://meet.easyprax.at/#${s.practice_id}.${room}.t.${Math.floor(Date.now() / 1000) + 31536000}.${"a".repeat(86)}`,
        client: `https://meet.easyprax.at/#${s.practice_id}.${room}.c.${Math.floor(Date.now() / 1000) + 31536000}.${"b".repeat(86)}`,
        expires: exp,
      };
      changed();
      return { ...c.video_links, key_registered: true };
    }
    case "video_client_remove": {
      const c = s.t.client.get(a.client_id) ?? fail("not_found", "Diese Akte gibt es nicht (mehr).");
      c.video_links = null;
      changed();
      return {};
    }
    case "video_client_send": {
      const c = s.t.client.get(a.client_id) ?? fail("not_found", "Diese Akte gibt es nicht (mehr).");
      if (!c.email && a.mode !== "program") fail("no_email", "In der Akte ist keine E-Mail-Adresse eingetragen.");
      return { to: c.email };
    }
    case "video_room_create": {
      const title = String(a.title ?? "").trim();
      if (!title) invalid("Bitte einen Titel für den Videolink eingeben.");
      const days = Number(a.days) || 30;
      s.meet_enabled = true;
      const room = b32encode(randomBytes(12)).toLowerCase();
      const exp = new Date(Date.now() + days * 86400000).toISOString();
      const rec: MeetRoom = {
        id: uuid7(), title, expires: exp, valid_days: days, created_at: nowIso(), expired: false,
        therapist_link: `https://meet.easyprax.at/#${s.practice_id}.${room}.t.${Math.floor(Date.now() / 1000) + days * 86400}.${"a".repeat(86)}`,
        client_link: `https://meet.easyprax.at/#${s.practice_id}.${room}.c.${Math.floor(Date.now() / 1000) + days * 86400}.${"b".repeat(86)}`,
      };
      s.t.meet_room.set(rec.id, rec);
      changed();
      return clone(rec);
    }
    case "video_room_remove": {
      s.t.meet_room.delete(a.id);
      changed();
      return {};
    }
    case "video_rotate_key": { s.meet_enabled = true; return { key_registered: true }; }
    case "open_meet": return {};
    case "pairing_start": {
      if (!s.sync.server_url) fail("sync_off", "Zum Hinzufügen eines Geräts muss zuerst die Synchronisierung eingerichtet sein (Einstellungen → Geräte und Synchronisierung).");
      if (s.sync.server_url.includes("ausfall")) fail("offline", "Der Sync-Server ist nicht erreichbar.");
      if (s.pairing?.timer) clearTimeout(s.pairing.timer);
      const code = keyGroups(randomBytes(32)).slice(0, PAIRING_GROUPS).join("-");
      const pairing: NonNullable<MockState["pairing"]> = { state: "waiting", check_number: checkNumber(), expires: Date.now() + 10 * 60000, timer: null };
      s.pairing = pairing;
      pairing.timer = later(mockConfig.pairingDelay, () => { if (pairing.state === "waiting") pairing.state = "confirm"; });
      const offer: PairingOffer = { code, qr_svg: fakeQr(code), expires_at: new Date(pairing.expires).toISOString() };
      return offer;
    }
    case "pairing_state": return pairingState();
    case "pairing_confirm": {
      const p = s.pairing ?? fail("no_pairing", "Es läuft keine Kopplung.");
      if (pairingState().state !== "confirm") fail("pairing_expired", "Die Kopplung ist abgelaufen. Bitte neu beginnen.");
      if (a.accept) {
        p.state = "done";
        s.devices.push({ id: uuid7(), label: "Neues Gerät (Demo)", role: "admin", this_device: false, added_at: nowIso(), revoked: false, version: mockAppVersion, outdated: false });
      } else p.state = "expired";
      return pairingState();
    }
    case "pairing_cancel":
      if (s.pairing?.timer) clearTimeout(s.pairing.timer);
      s.pairing = null;
      return {};
    case "pairing_join": {
      if (s.stage !== "new") fail("already_set_up", "Auf diesem Gerät ist schon eine Praxis eingerichtet.");
      checkUrl(String(a.server_url ?? ""));
      if (String(a.server_url).includes("offline")) fail("offline", "Der Sync-Server ist nicht erreichbar.");
      const code = normalizeKeyText(String(a.code ?? ""));
      if (code.length !== PAIRING_GROUPS * GROUP_LENGTH || [...code].some((c) => !B32.includes(c))) fail("bad_pairing_code", "Der Kopplungscode ist nicht vollständig oder enthält ungültige Zeichen.");
      if (!String(a.device_label ?? "").trim()) invalid("Der Name des Geräts fehlt.");
      checkPassphrase(a.passphrase);
      const pairing: NonNullable<MockState["pairing"]> = { state: "confirm", check_number: checkNumber(), expires: Date.now() + 10 * 60000, timer: null };
      s.pairing = pairing;
      const label = a.device_label.trim(), passphrase = a.passphrase, url = a.server_url;
      pairing.timer = later(mockConfig.joinDelay, () => {
        if (pairing.state !== "confirm") return;
        s.passphrase = passphrase; s.device_label = label; s.practice_id = MOCK_PRACTICE_ID;
        seed("Praxis Muster");
        s.devices.unshift({ id: uuid7(), label: "Laptop Praxis", role: "admin", this_device: false, added_at: new Date(Date.now() - 40 * 86400000).toISOString(), revoked: false, version: "", outdated: true });
        s.sync = { server_url: url, last_sync: nowIso(), pending: 0, syncing: false };
        s.stage = "unlocked"; s.last_touch = Date.now();
        pairing.state = "done";
      });
      return pairingState();
    }
    case "recover": {
      if (s.stage !== "new") fail("already_set_up", "Auf diesem Gerät ist schon eine Praxis eingerichtet.");
      checkUrl(String(a.server_url ?? ""));
      if (String(a.server_url).includes("offline")) fail("offline", "Der Sync-Server ist nicht erreichbar.");
      if (!checkRecoveryKey(String(a.recovery_key ?? "")).ok) fail("bad_recovery_key", "Der Wiederherstellungsschlüssel stimmt nicht. Bitte alle Gruppen mit dem Blatt vergleichen.");
      if (!String(a.device_label ?? "").trim()) invalid("Der Name des Geräts fehlt.");
      checkPassphrase(a.passphrase);
      s.passphrase = a.passphrase; s.device_label = a.device_label.trim(); s.practice_id = String(a.practice_id ?? MOCK_PRACTICE_ID).trim();
      seed("Praxis Muster");
      s.sync = { server_url: a.server_url, last_sync: nowIso(), pending: 0, syncing: false };
      s.stage = "unlocked"; s.last_touch = Date.now();
      return appState();
    }
    case "recovery_key_check": return checkRecoveryKey(String(a.recovery_key ?? ""));

    // device security
    case "disk_check": return clone(s.disk);
    case "disk_check_ack": s.disk.acknowledged = true; return clone(s.disk);

    case "open_support":
      if (typeof window !== "undefined" && typeof window.open === "function" && !import.meta.env.VITEST) window.open("mailto:support@easyprax.at", "_blank", "noopener");
      return {};
    case "open_website":
      if (typeof window !== "undefined" && typeof window.open === "function" && !import.meta.env.VITEST) window.open("https://www.easyprax.at", "_blank", "noopener");
      return {};

    // self-update
    case "update_check": return updateCheck();
    case "update_status": return updateStatus();
    case "update_channel": return { channel: mockUpdate.channel };
    case "update_channel_set":
      if (a.channel !== "stable" && a.channel !== "rc") fail("invalid", "Unbekannter Kanal.");
      if (upd.phase === "downloading" || upd.phase === "installing") fail("update_failed", "Ein Update wird gerade installiert.");
      mockUpdate.channel = a.channel;
      updPending = null;
      return { channel: mockUpdate.channel };
    case "update_install":
      if (!mockUpdate.installable) fail("update_failed", "Diese Installation kann sich nicht selbst aktualisieren; bitte das neue Paket installieren.");
      if (!updPending) fail("update_failed", "Zuerst nach Updates suchen.");
      if (upd.phase !== "downloading" && upd.phase !== "installing") upd = { phase: "downloading", downloaded: 0, total: UPDATE_SIZE, error: "" };
      return {};
  }
  return fail("invalid", `Unbekannter Befehl: ${cmd}`);
}

// Dev shortcut in the browser: http://localhost:1420/?mock=unlocked (or =locked) skips the setup.
if (typeof location !== "undefined") {
  const start = new URLSearchParams(location.search).get("mock");
  if (start === "unlocked" || start === "locked") mockReset({ stage: start });
  const update = new URLSearchParams(location.search).get("update");
  if (update === "offline") mockUpdate.fail = "Der Update-Server ist nicht erreichbar (offline?).";
  else if (update) mockUpdate.offer = { version: update, notes: "- Neu: Beispiel-Änderung im Mock\n- Behoben: kleiner Fehler" };
  // ?update_rc=0.2.0-rc.1 fills the rc feed, ?channel=rc turns the hidden switch on
  const rc = new URLSearchParams(location.search).get("update_rc");
  if (rc) mockUpdate.rcOffer = { version: rc, notes: "- Testversion: Beispiel-Änderung im Mock" };
  if (new URLSearchParams(location.search).get("channel") === "rc") mockUpdate.channel = "rc";
}

// ---- data import (a small copy of the core's `import.rs`: same columns, same messages; bad values left out, rows kept) ----

type ImportDef = { name: string; label: string; aliases: string[]; required?: boolean; kind?: "date" | "money" | "bool" | "closed" | "int" | "units" | "email" | "gender" };
const importNorm = (t: string) => t.trim().toLowerCase().replace(/ä/g, "a").replace(/ö/g, "o").replace(/ü/g, "u").replace(/ß/g, "ss").replace(/[^a-z0-9]/g, "");

const CLIENT_IMPORT: ImportDef[] = [
  { name: "last_name", label: "Nachname", aliases: ["nachname", "familienname", "name", "zuname"], required: true },
  { name: "first_name", label: "Vorname", aliases: ["vorname"], required: true },
  { name: "kuerzel", label: "Kürzel", aliases: ["kurzel", "kuerzel", "klientinkurzel", "klientkurzel", "kurz", "code", "kennung"] },
  { name: "title_pre", label: "Titel (vorne)", aliases: ["titel", "titelvorne", "titelvor"] },
  { name: "title_post", label: "Titel (hinten)", aliases: ["titelhinten", "titelnach"] },
  { name: "gender", label: "Anrede (Frau / Herr / neutral)", aliases: ["anrede", "geschlecht", "frauherr"], kind: "gender" },
  { name: "salutation", label: "Eigener Anrede-Text", aliases: ["anredetext", "eigeneranredetext", "briefanrede", "anredefuremail", "anredeemail"] },
  { name: "email", label: "E-Mail", aliases: ["email", "mail", "emailadresse"], kind: "email" },
  { name: "street", label: "Adresse", aliases: ["adresse", "strasse", "str", "anschrift"] },
  { name: "zip_code", label: "PLZ", aliases: ["plz", "postleitzahl"] },
  { name: "city", label: "Ort", aliases: ["ort", "stadt", "wohnort"] },
  { name: "phone", label: "Telefon", aliases: ["telefon", "tel", "handy", "mobil", "telefonnummer"] },
  { name: "occupation", label: "Beruf", aliases: ["beruf"] },
  { name: "birth_date", label: "Geburtsdatum", aliases: ["geburtsdatum", "gebdat", "geboren", "geburtstag"], kind: "date" },
  { name: "svnr", label: "SVNR", aliases: ["svnr", "sozialversicherungsnummer", "versicherungsnummer", "svnummer"] },
  { name: "insurer", label: "Krankenkasse", aliases: ["krankenkasse", "kasse", "versicherung", "kk"] },
  { name: "diagnosis", label: "ICD-10 Diagnose(n)", aliases: ["diagnose", "diagnosen", "icd", "icd10", "icd10diagnosen"] },
  { name: "fee", label: "Honorar pro Einheit", aliases: ["honorar", "satz", "honorarproeinheit", "preis", "tarif"], kind: "money" },
  { name: "pays_cash", label: "zahlt bar", aliases: ["bar", "zahltbar", "barzahlung"], kind: "bool" },
  { name: "started_on", label: "Beginn", aliases: ["beginn", "start", "therapiebeginn", "seit"], kind: "date" },
  { name: "closed", label: "Abgeschlossen", aliases: ["abgeschlossen", "abschluss", "ende", "therapieende", "beendet", "abschlussdatum"], kind: "closed" },
  { name: "invoice_password", label: "Passwort für Rechnungen", aliases: ["passwort", "pw", "rechnungspasswort", "kennwort"] },
  { name: "mail_template", label: "E-Mail-Vorlage", aliases: ["vorlage", "emailvorlage", "mailvorlage"] },
];

/** The client column of sessions and invoices, by how it is matched (default Kürzel). */
function clientColumn(by: ImportMatchBy): ImportDef {
  const base = ["klient", "klientin", "klientinnen", "patient", "patientin", "kunde"];
  const more = by === "name" ? ["name", "klientinname", "klientname", "vollername"] : by === "email" ? ["email", "mail", "emailadresse"]
    : ["kurzel", "kuerzel", "klientinkurzel", "klientkurzel", "klientinnenkurzel", "kurz", "code", "kennung"];
  const label = by === "name" ? "Klient:in (Name)" : by === "email" ? "Klient:in (E-Mail)" : "Klient:in (Kürzel)";
  return { name: "client", label, aliases: [...base, ...more], required: true };
}

const INVOICE_IMPORT: ImportDef[] = [
  { name: "number", label: "Rechnungsnummer", aliases: ["rechnungsnummer", "rechnungsnr", "nummer", "nr", "rnr", "renr"], required: true, kind: "int" },
  { name: "date", label: "Rechnungsdatum", aliases: ["datum", "rechnungsdatum", "redatum"], required: true, kind: "date" },
  { name: "amount", label: "Betrag", aliases: ["betrag", "summe", "gesamt", "brutto", "rechnungsbetrag", "honorar"], required: true, kind: "money" },
  { name: "kind", label: "Art (Therapie / Erstgespräch / Ausfall)", aliases: ["art", "rechnungsart", "leistung", "typ"] },
  { name: "units", label: "Einheiten", aliases: ["einheiten", "anzahl", "eh"], kind: "units" },
  { name: "payment_method", label: "Zahlungsart (Überweisung / Bar / Karte)", aliases: ["zahlungsart", "zahlung", "bezahlart"] },
  { name: "due_on", label: "Fällig am", aliases: ["falligam", "fallig", "falligkeit", "zahlungsziel"], kind: "date" },
  { name: "paid_on", label: "Bezahlt am", aliases: ["bezahltam", "bezahlt", "zahlungseingang", "eingang"] },
  { name: "remarks", label: "Bemerkung", aliases: ["bemerkung", "bemerkungen", "anmerkung", "kommentar"] },
];

function importFields(kind: string, by: ImportMatchBy): ImportDef[] {
  if (kind === "clients") return CLIENT_IMPORT;
  if (kind === "invoices") return [clientColumn(by), ...INVOICE_IMPORT];
  if (kind !== "sessions") invalid("Unbekannte Importart.");
  return [
    clientColumn(by),
    { name: "nr", label: "Nr.", aliases: ["nr", "nummer", "sitzungsnr", "sitzungsnummer", "lfdnr", "laufendenr", "laufendenummer"], kind: "int" },
    { name: "date", label: "Datum", aliases: ["datum", "sitzungsdatum", "termin", "sitzung"], required: true, kind: "date" },
    { name: "minutes", label: "Dauer (Minuten)", aliases: ["dauer", "minuten", "min", "dauerminuten"], kind: "int" },
    { name: "units", label: "Einheiten", aliases: ["einheiten", "einheit", "eh"], kind: "units" },
    { name: "kind", label: "Dienstleistung (Name oder Kürzel)", aliases: ["dienstleistung", "sitzungsart", "art", "typ", "kuerzelart"] },
    ...sorted(s.t.session_field).map((f, i) => ({
      name: `field:${f.id}`, label: f.label, aliases: [importNorm(f.label), ...(i === 0 ? ["notiz", "notizen", "text", "inhalt", "protokoll"] : [])],
    })),
  ];
}

/** Header + rows (with the line each starts on) from CSV (tab, ; or ,) or an Excel paste. */
export function importTable(text: string): { header: string[]; rows: [number, string[]][]; cut: boolean } {
  const t = text.replace(/^\uFEFF/, "").replace(/\r\n?/g, "\n").replace(/^\n+|\n+$/g, "");
  if (!t.trim()) return { header: [], rows: [], cut: false };
  const first = t.split("\n")[0];
  const count = (d: string) => first.split(d).length - 1;
  const delim = ["\t", ";", ","].reduce((best, d) => (count(d) > count(best) ? d : best), "\t");
  const all: [number, string[]][] = [];
  let row: string[] = [], cell = "", quoted = false, line = 1, start = 1;
  for (let i = 0; i < t.length; i++) {
    const c = t[i];
    if (c === "\n") line++;
    if (c === '"' && quoted && t[i + 1] === '"') { cell += '"'; i++; }
    else if (c === '"' && quoted) quoted = false;
    else if (c === '"' && !cell.trim()) { cell = ""; quoted = true; }
    else if (c === delim && !quoted) { row.push(cell); cell = ""; }
    else if (c === "\n" && !quoted) { row.push(cell); all.push([start, row]); row = []; cell = ""; start = line; }
    else cell += c;
  }
  row.push(cell); all.push([start, row]);
  const kept = all.filter(([, r]) => r.some((c) => c.trim())).map(([n, r]) => [n, r.map((c) => c.trim())] as [number, string[]]);
  const header = kept.shift()?.[1] ?? [];
  const cut = kept.length > 5000;
  return { header, rows: kept.slice(0, 5000).map(([n, r]) => [n, r.concat(Array(Math.max(0, header.length - r.length)).fill(""))]), cut };
}

const realDate = (iso: string) => isDate(iso) && new Date(`${iso}T00:00:00Z`).toISOString().slice(0, 10) === iso;

function importDate(v: string): string | null {
  const x = v.trim().split(/[ T]/)[0];
  if (realDate(x)) return x;
  const m = /^(\d{1,2})[./](\d{1,2})[./](\d{2}|\d{4})$/.exec(x);
  if (!m) return null;
  let y = Number(m[3]);
  if (m[3].length === 2) y += y > Number(today().slice(2, 4)) ? 1900 : 2000;
  const iso = `${y}-${m[2].padStart(2, "0")}-${m[1].padStart(2, "0")}`;
  return realDate(iso) ? iso : null;
}

function importMoney(v: string): string | null {
  let x = v.replace(/€|EUR|\s/g, "");
  if (x.includes(",")) x = x.replace(/\./g, "").replace(",", ".");
  if (!/^\d+(\.\d{1,2})?$/.test(x)) return null;
  return Number(x).toFixed(2);
}

function importConvert(f: ImportDef, v: string): unknown {
  if (f.kind === "date") return importDate(v) ?? (() => { throw `„${v}“ ist kein Datum (TT.MM.JJJJ)`; })();
  if (f.kind === "money") return importMoney(v) ?? (() => { throw `„${v}“ ist kein Betrag`; })();
  if (f.kind === "closed") return ["x", "ja", "j", "yes", "y", "1", "true", "wahr"].includes(importNorm(v)) || !!importDate(v);
  if (f.kind === "bool") return ["x", "ja", "j", "yes", "y", "1", "true", "wahr", "bar"].includes(importNorm(v));
  if (f.kind === "int") { const m = importMoney(v); if (!m || !m.endsWith(".00")) throw `„${v}“ ist keine ganze Zahl`; return Number(m); }
  if (f.kind === "units") { const u = parseUnits(v.replace(/\s/g, "")); if (u === null || Number.isNaN(u)) throw `„${v}“ ist keine Anzahl Einheiten (z. B. 1 oder 1,5)`; return u; }
  if (f.kind === "email" && !/^[^@\s]+@[^@\s]+\.[^@\s]+$/.test(v)) throw `„${v}“ ist keine E-Mail-Adresse`;
  if (f.kind === "gender") {
    const n = importNorm(v);
    const g = ["f", "w", "frau", "weiblich"].includes(n) ? "F" : ["m", "h", "herr", "mannlich"].includes(n) ? "M" : ["n", "d", "neutral", "divers"].includes(n) ? "N" : null;
    if (!g) throw `„${v}“: bitte Frau, Herr oder neutral`;
    return g;
  }
  return v;
}

const PAY_REF = ["verwendungszweck", "zahlungsreferenz", "referenz", "buchungstext", "zahlungszweck", "zweck", "mitteilung", "beschreibung", "text", "info", "paymentreference", "reference", "remittanceinformation", "buchungsinformation"];
const PAY_AMOUNT = ["betrag", "umsatz", "amount", "haben", "betragin", "betrageur", "wert"];
const PAY_DATE = ["buchungsdatum", "buchungstag", "valuta", "valutadatum", "datum", "buchung", "bookingdate", "date", "wertstellung"];

/** Mirror of the core's `payments.rs`: whole digit runs equal to the number of a final invoice. */
function paymentPreview(text: string, col?: number, amountCol?: number, dateCol?: number): PaymentPreview {
  const n = (h: string) => h.toLowerCase().normalize("NFD").replace(/[^a-z0-9]/g, "");
  const lines = text.replace(/^\uFEFF/, "").split(/\r?\n/).map((l, i) => ({ line: i + 1, raw: l })).filter((l) => l.raw.trim());
  const first = lines[0]?.raw ?? "";
  const isKnown = (cells: string[]) => cells.some((c) => [...PAY_REF, ...PAY_AMOUNT, ...PAY_DATE].includes(n(c)));
  const delimited = /[\t;]/.test(first) || (first.includes(",") && isKnown(first.split(",")));
  let header: string[]; let rows: { line: number; cells: string[] }[]; let hasHeader = false;
  if (!delimited) {
    header = ["Verwendungszweck"];
    rows = lines.map((l) => ({ line: l.line, cells: [l.raw.trim()] }));
    if (rows[0] && PAY_REF.includes(n(rows[0].cells[0]))) { rows.shift(); hasHeader = true; }
  } else {
    const d = first.includes("\t") ? "\t" : first.includes(";") ? ";" : ",";
    const all = lines.map((l) => ({ line: l.line, cells: l.raw.split(d).map((c) => c.trim().replace(/^"|"$/g, "")) }));
    if (isKnown(all[0].cells)) { header = all[0].cells; rows = all.slice(1); hasHeader = true; }
    else { header = all[0].cells.map((_, i) => `Spalte ${i + 1}`); rows = all; }
  }
  const width = header.length;
  rows = rows.map((r) => ({ ...r, cells: Array.from({ length: width }, (_, i) => r.cells[i] ?? "") }));
  const runs = (t: string) => (t.match(/\d+/g) ?? []).filter((r) => r.length <= 12).map(Number);
  const byNumber = new Map<number, Invoice>();
  for (const i of s.t.invoice.values()) if (i.number) byNumber.set(i.number, outInvoice(i));
  const hit = (c: number) => rows.filter((r) => runs(r.cells[c]).some((x) => byNumber.has(x))).length;
  const idx = (v: number | undefined) => (v === undefined ? undefined : v < 0 || v >= width ? -1 : v);
  const find = (al: string[]) => header.findIndex((h) => al.includes(n(h)));
  const amountOf = (v: string): number | null => {
    const t = v.trim(); const neg = t.startsWith("-"); const m = t.replace(/^[+-]/, "").replace(/EUR|€|\s/g, "");
    const norm = m.includes(",") ? m.replace(/\./g, "").replace(",", ".") : m;
    if (!/^\d+(\.\d{1,2})?$/.test(norm)) return null;
    return Math.round(Number(norm) * 100) * (neg ? -1 : 1);
  };
  const likeAmount = (v: string) => amountOf(v) !== null && /[.,]/.test(v) && v.trim().length > 3;
  let ref = idx(col) ?? (width === 1 ? 0 : find(PAY_REF));
  if (ref < 0 && idx(col) === undefined) ref = [...Array(width).keys()].sort((x, y) => hit(y) - hit(x))[0];
  const guess = (al: string[], ok: (v: string) => boolean, skip: number): number => {
    const f = find(al);
    if (f >= 0 && f !== ref && f !== skip) return f;
    if (hasHeader && f >= 0) return -1;
    return [...Array(width).keys()].find((c) => {
      const cells = rows.map((r) => r.cells[c]).filter(Boolean);
      return c !== ref && c !== skip && cells.length > 0 && cells.every(ok);
    }) ?? -1;
  };
  const am = idx(amountCol) ?? guess(PAY_AMOUNT, likeAmount, -2);
  const dc = idx(dateCol) ?? guess(PAY_DATE, (v) => parseDateLoose(v) !== "", am);
  const taken = new Set<string>();
  const out: PaymentRow[] = rows.map((r) => {
    const txt = ref >= 0 ? r.cells[ref] : "";
    const booked = am >= 0 ? amountOf(r.cells[am]) : null;
    const day = dc >= 0 ? parseDateLoose(r.cells[dc]) : "";
    const found = [...new Set(runs(txt).filter((x) => byNumber.has(x)))];
    const row: PaymentRow = { line: r.line, text: txt.slice(0, 300), status: "not_found", invoice_id: "", number: null, client: "", amount: "", booked_amount: booked === null ? "" : `${booked < 0 ? "-" : ""}${Math.floor(Math.abs(booked) / 100)}.${String(Math.abs(booked) % 100).padStart(2, "0")}`,
      paid_on: day && day <= today() ? day : today(), importable: false, checked: false, message: "Keine Rechnungsnummer einer Rechnung gefunden." };
    if (found.length > 1) { row.status = "several"; row.message = `Mehrere Rechnungsnummern (${found.sort().join(", ")}): bitte von Hand zuordnen.`; }
    else if (found.length === 1) {
      const inv = byNumber.get(found[0])!;
      Object.assign(row, { invoice_id: inv.id, number: inv.number, client: inv.client_name, amount: inv.amount });
      if (!inv.is_open) { row.status = "paid"; row.message = inv.status === "bar" ? "Bar- oder Kartenrechnung: schon bezahlt." : "Schon als bezahlt eingetragen."; }
      else if (taken.has(inv.id)) { row.status = "double"; row.message = "Diese Rechnung kommt weiter oben schon vor."; }
      else {
        taken.add(inv.id); row.importable = true;
        if (booked !== null && booked !== Math.round(Number(inv.amount) * 100)) {
          row.status = "differs"; row.message = `Betrag weicht ab: Rechnung ${inv.amount.replace(".", ",")}, Buchung ${row.booked_amount.replace(".", ",")}.`;
        } else { row.status = "match"; row.checked = true; row.message = ""; }
      }
    }
    return row;
  });
  return { header, column: ref, amount_column: am, date_column: dc, rows: out, problems: rows.length ? [] : ["Keine Zeilen gefunden: bitte die Spalte „Verwendungszweck“ aus dem Bankexport einfügen."],
    ok: out.filter((r) => r.checked).length, importable: out.filter((r) => r.importable).length, truncated: false };
}

function parseDateLoose(v: string): string {
  const t = v.trim().split(/[ T]/)[0];
  if (isDate(t)) return t;
  const m = /^(\d{1,2})[./](\d{1,2})[./](\d{2}|\d{4})$/.exec(t);
  if (!m) return "";
  const y = m[3].length === 2 ? 2000 + Number(m[3]) : Number(m[3]);
  const iso = `${y}-${m[2].padStart(2, "0")}-${m[1].padStart(2, "0")}`;
  return realDate(iso) ? iso : "";
}

function importCheck(kind: string, text: string, given: (string | null)[] | undefined, write: boolean, matchBy?: string, overwrite = false): ImportPreview {
  const by: ImportMatchBy = matchBy === "name" || matchBy === "email" ? matchBy : "kuerzel";
  const fields = importFields(kind, by);
  const { header, rows: body, cut } = importTable(text);
  const known = new Set(fields.map((f) => f.name));
  let mapping: (string | null)[];
  if (given) {
    const seen = new Set<string>();
    mapping = header.map((_, i) => { const m = given[i] ?? null; return m && known.has(m) && !seen.has(m) ? (seen.add(m), m) : null; });
  } else {
    const used = new Set<string>();
    mapping = header.map((h) => {
      const n = importNorm(h);
      const f = fields.find((x) => !used.has(x.name) && n && (n === importNorm(x.label) || x.aliases.includes(n)));
      if (f) used.add(f.name);
      return f?.name ?? null;
    });
  }
  // With overwrite only the identifying columns are required (as the core, Stefan 2026-12-08).
  const mapped = (n: string) => mapping.includes(n);
  const keys: string[] = !overwrite ? fields.filter((f) => f.required).map((f) => f.name)
    : kind === "clients" ? (mapped("kuerzel") || !(mapped("last_name") && mapped("first_name")) ? ["kuerzel"] : ["last_name", "first_name"])
    : kind === "invoices" ? ["number"] : ["client", mapped("nr") ? "nr" : "date"];
  const rowRequired = !overwrite ? keys : kind === "invoices" ? ["number"] : kind === "sessions" ? ["client"] : [];
  const kuerzelKey = overwrite && kind === "clients" && mapped("kuerzel");
  const p: ImportPreview = {
    kind: kind as ImportPreview["kind"], header, mapping, fields: fields.map((f) => ({ name: f.name, label: f.label, required: keys.includes(f.name) })),
    rows: [], problems: [], ok: 0, updated: 0, failed: 0, truncated: cut,
  };
  if (!body.length) p.problems.push("Keine Daten: Die erste Zeile muss die Spaltenüberschriften enthalten, darunter mindestens eine Zeile.");
  const missing = fields.filter((f) => keys.includes(f.name) && !mapping.includes(f.name)).map((f) => f.label);
  const or = overwrite && kind === "clients" ? " (oder Nachname und Vorname)" : overwrite && kind === "sessions" && missing.includes("Datum") ? " (oder Nr.)" : "";
  if (!p.problems.length && missing.length) p.problems.push(`Pflichtspalte fehlt: ${missing.join(", ")}${or}`);
  if (p.problems.length) { if (write) invalid(p.problems[0]); return p; }

  const snapshot = Object.fromEntries(Object.entries(s.t).map(([k, m]) => [k, new Map(m as Map<string, unknown>)])) as unknown as Tables;
  const pending = s.sync.pending;
  const templates = new Map([...s.t.mail_template.values()].map((t) => [importNorm(t.name), t.id]));
  const kinds = new Map([...s.t.session_kind.values()].filter((k) => k.key).map((k) => [importNorm(k.key), k.id]));
  for (const k of s.t.session_kind.values()) if (k.label && !kinds.has(importNorm(k.label))) kinds.set(importNorm(k.label), k.id);
  for (const k of s.t.session_kind.values()) kinds.set(importNorm(k.name), k.id);
  const index = new Map<string, Client[]>();
  for (const c of s.t.client.values()) {
    const keys = by === "kuerzel" ? [shortOf(c)] : by === "email" ? [c.email] : [`${c.last_name} ${c.first_name}`, `${c.first_name} ${c.last_name}`];
    for (const k of new Set(keys.map(importNorm).filter(Boolean))) index.set(k, [...(index.get(k) ?? []), c]);
  }
  const existing = new Map<string, Id[]>();
  if (kind === "clients") for (const c of s.t.client.values()) { const k = `${importNorm(c.last_name)}|${importNorm(c.first_name)}`; existing.set(k, [...(existing.get(k) ?? []), c.id]); }
  if (kind === "sessions") for (const x of s.t.session.values()) { const k = `${x.client_id}|${x.date}`; existing.set(k, [...(existing.get(k) ?? []), x.id]); }
  const touched = new Set<Id>();
  const byKuerzel = new Map<string, Id[]>();
  if (kuerzelKey) for (const c of s.t.client.values()) { const k = importNorm(shortOf(c)); byKuerzel.set(k, [...(byKuerzel.get(k) ?? []), c.id]); }
  // (client, Nr.) as numbered before the import
  const byNr = new Map<string, Id>();
  if (overwrite && kind === "sessions" && mapped("nr")) for (const x of s.t.session.values()) byNr.set(`${x.client_id}|${sessionNr(x)}`, x.id);
  const seen = new Set<string>();
  const numbers = new Map([...s.t.invoice.values()].filter((i) => i.number !== null).map((i) => [i.number as number, i]));
  const seenNumbers = new Set<number>();
  const finals: { id?: Id; number: number; at: string; paid_on: string | null }[] = [];
  for (const [line, cells] of body) {
    const row: ImportRow = { line, values: {}, errors: [], warnings: [], fields: [], update: false };
    let target: Id | undefined;
    const flag = (name: string) => { const n = name === "client_id" ? "client" : name; if (!row.fields.includes(n)) row.fields.push(n); };
    const v: Record<string, unknown> = {};
    mapping.forEach((name, i) => {
      if (!name || !cells[i]) return;
      const f = fields.find((x) => x.name === name)!;
      try { v[name] = importConvert(f, cells[i]); row.values[name] = typeof v[name] === "boolean" ? (v[name] ? "ja" : "nein") : String(v[name]); }
      catch (e) {
        if (rowRequired.includes(f.name)) row.errors.push(`${f.label}: ${e}`);
        else { row.warnings.push(`${f.label}: ${e} – weggelassen`); row.values[name] = cells[i]; }
        flag(name);
      }
    });
    for (const f of fields) if (rowRequired.includes(f.name) && !(f.name in v) && !row.errors.some((e) => e.startsWith(f.label))) { row.errors.push(`${f.label} fehlt`); flag(f.name); }
    const present = new Set(Object.keys(v));
    let ident: string | undefined;
    let keyField = kind === "clients" ? "last_name" : kind === "invoices" ? "number" : "date";
    const nr = v.nr as number | undefined;
    delete v.nr;
    if (nr !== undefined && !overwrite) { row.warnings.push("Nr.: zählt nur mit „Bestehende Daten überschreiben“ – ignoriert"); flag("nr"); }
    const patch: Record<string, unknown> = {};
    let minimal: string[] = [];
    let fin: { number: number; at: string; paid_on: string | null } | null = null;
    if (kind === "clients") {
      minimal = ["last_name", "first_name"];
      const key = `${importNorm(String(v.last_name ?? ""))}|${importNorm(String(v.first_name ?? ""))}`;
      const kz = kuerzelKey && v.kuerzel !== undefined ? String(v.kuerzel) : undefined;
      if (kz !== undefined) {
        ident = `Kürzel „${kz}“`;
        const found = byKuerzel.get(importNorm(kz)) ?? [];
        if (found.length === 1) { target = found[0]; keyField = "kuerzel"; }
        else if (found.length > 1) { row.errors.push(`Kürzel „${kz}“ haben mehrere Akten (Kürzel in den Akten eindeutig machen): übersprungen`); flag("kuerzel"); }
      }
      const ids = v.last_name && !target && !row.errors.length ? existing.get(key) : undefined;
      if (ids) {
        if (overwrite && ids.length === 1) {
          target = ids[0];
          if (kz !== undefined) { row.warnings.push(`Kürzel „${kz}“ nicht gefunden: Akte über den Namen erkannt, das Kürzel wird übernommen`); flag("kuerzel"); }
        }
        else { row.errors.push(overwrite ? "mehrere Akten mit diesem Namen: übersprungen" : "gibt es schon (gleicher Vor- und Nachname): übersprungen"); flag("last_name"); }
      }
      else if (v.last_name && !target && seen.has(key)) { row.warnings.push("Name kommt in der Liste mehrfach vor"); flag("last_name"); }
      seen.add(key);
      if (v.mail_template !== undefined) {
        const id = templates.get(importNorm(String(v.mail_template)));
        if (id) patch.mail_template_id = id; else { row.warnings.push(`E-Mail-Vorlage „${v.mail_template}“ gibt es nicht – weggelassen`); flag("mail_template"); }
        delete v.mail_template;
      }
      Object.assign(patch, v);
    } else {
      if (v.client !== undefined) {
        const found = index.get(importNorm(String(v.client))) ?? [];
        if (found.length === 1) { patch.client_id = found[0].id; row.values.client = [found[0].first_name, found[0].last_name].join(" "); }
        else {
          row.errors.push(!found.length ? `Klient:in „${v.client}“ nicht gefunden (zuerst die Klient:innen importieren)`
            : by === "kuerzel" ? `Kürzel „${v.client}“ haben mehrere Klient:innen (Kürzel in den Akten eindeutig machen)` : `Klient:in „${v.client}“ ist mehrdeutig`);
          flag("client");
        }
      }
      if (kind === "invoices") {
        minimal = ["client_id", "date", "amount", "payment_method"];
        const n = v.number as number | undefined;
        if (n !== undefined) {
          ident = `Rechnungsnummer ${n}`;
          if (n <= 0) { row.errors.push("Rechnungsnummer: bitte eine Zahl über 0"); flag("number"); }
          else if (numbers.has(n)) {
            const old = numbers.get(n)!;
            if (overwrite && old._imported) target = old.id;
            else { row.errors.push(overwrite ? `Rechnungsnummer ${n} wurde in easyPrax abgeschlossen: übersprungen (nur importierte Rechnungen werden überschrieben)` : `Rechnungsnummer ${n} gibt es schon: übersprungen`); flag("number"); }
          }
          else if (seenNumbers.has(n)) { row.warnings.push(`Rechnungsnummer ${n} kommt in der Liste mehrfach vor`); flag("number"); }
          seenNumbers.add(n);
        }
        if (v.kind !== undefined) {
          const t = importNorm(String(v.kind));
          const k = t === "t" ? "T" : t === "e" ? "E" : t === "a" ? "A" : t.includes("erstgespr") ? "E" : t.includes("ausfall") || t.includes("absage") ? "A" : "T";
          patch.kind = k; row.values.kind = k === "E" ? "Erstgespräch" : k === "A" ? "Ausfall" : "Therapie";
        }
        // Overwriting an imported invoice: what the row leaves out stays as it was.
        const old = target ? s.t.invoice.get(target) : undefined;
        let method = old?.payment_method || "U";
        if (v.payment_method !== undefined) {
          const t = importNorm(String(v.payment_method));
          const m = ["u", "uberweisung", "ueberweisung", "bank", "uberwiesen"].includes(t) ? "U" : ["b", "bar", "barzahlung"].includes(t) ? "B"
            : ["k", "karte", "bankomat", "bankomatkarte", "kreditkarte", "kartenzahlung"].includes(t) ? "K" : null;
          if (m) method = m; else { row.warnings.push(`Zahlungsart „${v.payment_method}“ unbekannt – Überweisung angenommen`); flag("payment_method"); }
        }
        patch.payment_method = method;
        let paid: string | null = null;
        delete row.values.paid_on;
        if (method === "U" && v.paid_on !== undefined) {
          const t = String(v.paid_on);
          const d = importDate(t);
          if (d) paid = d;
          else if (["x", "ja", "j", "yes", "y", "1", "true", "wahr"].includes(importNorm(t))) { paid = String(v.date ?? ""); row.warnings.push("bezahlt ohne Datum: Rechnungsdatum eingetragen"); flag("paid_on"); }
          else if (!["nein", "n", "no", "0", "offen"].includes(importNorm(t))) { row.warnings.push(`Bezahlt am: „${t}“ ist kein Datum – weggelassen`); flag("paid_on"); }
          if (paid && paid > today()) { paid = null; row.warnings.push("Bezahlt am liegt in der Zukunft – weggelassen"); flag("paid_on"); }
        }
        if (paid) row.values.paid_on = paid;
        for (const k of ["date", "amount", "units", "due_on", "remarks"]) if (v[k] !== undefined) patch[k] = v[k];
        fin = { number: n ?? 0, at: `${v.date ?? old?.date}T12:00:00.000Z`, paid_on: old && v.paid_on === undefined && method === "U" ? old.paid_on : paid };
      } else {
        minimal = ["client_id", "date", "entries"];
        if (v.kind !== undefined) {
          const id = kinds.get(importNorm(String(v.kind)));
          if (id) patch.kind_id = id; else { row.warnings.push(`Dienstleistung „${v.kind}“ gibt es nicht (Einstellungen → Sitzungen → Dienstleistungen) – weggelassen`); flag("kind"); }
        }
        if (v.minutes !== undefined) patch.minutes = v.minutes;
        if (v.units !== undefined) patch.units = v.units;
        if (v.date !== undefined) patch.date = v.date;
        patch.entries = Object.fromEntries(Object.entries(v).filter(([k]) => k.startsWith("field:")).map(([k, t]) => [k.slice(6), { text: t }]));
        if (overwrite && nr !== undefined && !row.errors.length) {
          ident = `Sitzung Nr. ${nr} von ${row.values.client ?? ""}`;
          const id = byNr.get(`${patch.client_id}|${nr}`);
          if (id) { target = id; keyField = "nr"; }
          else if (patch.date !== undefined) { row.warnings.push(`Nr. ${nr} gibt es bei dieser Akte nicht: Sitzung über das Datum gesucht`); flag("nr"); }
        }
        const ids = row.errors.length || target ? undefined : existing.get(`${patch.client_id}|${patch.date}`);
        if (ids) {
          if (overwrite && ids.length === 1) target = ids[0];
          else { row.errors.push(overwrite ? "an diesem Tag gibt es mehrere Sitzungen: übersprungen" : "an diesem Tag gibt es schon eine Sitzung: übersprungen"); flag("date"); }
        }
      }
    }
    // Overwrite, nothing found: a new record, if the row has what a new one needs.
    if (overwrite && !target && !row.errors.length) {
      const lacking = fields.filter((f) => f.required && !present.has(f.name));
      const what = ident ? `${ident} nicht gefunden` : "kein bestehender Eintrag gefunden";
      if (!lacking.length) row.warnings.push(`${what}: wird neu angelegt`);
      else { row.errors.push(`${what}; für einen neuen Eintrag fehlt: ${lacking.map((f) => f.label).join(", ")}`); lacking.forEach((f) => flag(f.name)); }
    }
    if (target) {
      if (touched.has(target)) { row.errors.push("überschreibt denselben Eintrag wie eine Zeile davor: übersprungen"); target = undefined; }
      else { touched.add(target); row.update = true; row.warnings.push("gibt es schon: wird überschrieben (leere Zellen ändern nichts)"); flag(keyField); }
    }
    if (!row.errors.length) {
      const type: RecordType = kind === "clients" ? "client" : kind === "invoices" ? "invoice" : "session";
      let saved: unknown = null;
      // An imported invoice is opened again for the new values and made final again below.
      if (target && kind === "invoices") s.t.invoice.get(target)!.finalized_at = null;
      try { saved = saveRecord(type, target, patch); }
      catch (e) {
        if (target) row.errors.push((e as ApiError).message);
        else try {
          saved = saveRecord(type, undefined, Object.fromEntries(Object.entries(patch).filter(([k]) => minimal.includes(k))));
          row.warnings.push(`${(e as ApiError).message} – nur die Pflichtfelder übernommen`);
          for (const k of Object.keys(patch)) if (!minimal.includes(k)) flag(k);
        } catch { row.errors.push((e as ApiError).message); }
      }
      if (saved && fin) finals.push({ ...fin, id: (saved as { id: Id }).id });
    }
    if (row.errors.length) p.failed++; else { p.ok++; if (row.update) p.updated++; }
    p.rows.push(row);
  }
  for (const f of finals) {
    const i = s.t.invoice.get(f.id!);
    if (i) Object.assign(i, { number: f.number, finalized_at: f.at, sent_at: f.at, paid_on: f.paid_on, last_paid_on: f.paid_on ?? i.last_paid_on, _imported: true });
  }
  if (!write || !p.ok) {
    s.t = snapshot; s.sync.pending = pending;
    if (write) invalid("Nichts zu importieren: keine Zeile lässt sich übernehmen. Bitte die Vorschau prüfen.");
  }
  return p;
}

// ---- Word import (mock) ----

/** Made-up files: one per demo client, named X_<Kürzel>_<dd.mm.yyyy>, plus a few that fail. */
function mockWordFiles(): { name: string; text: string }[] {
  const clients = [...s.t.client.values()];
  const dmy = (iso: string) => `${iso.slice(8, 10)}.${iso.slice(5, 7)}.${iso.slice(0, 4)}`;
  return [
    ...clients.map((c, i) => ({ name: `X_${shortOf(c)}_${dmy(addDays(today(), -7 * (i + 1)))}.docx`, text: `Gesprächsnotiz (erfunden) ${i + 1}\nzweiter Absatz` })),
    { name: "X_ZzZz_01.03.2025.docx", text: "unbekannt" },
    { name: "Notizen allgemein.docx", text: "passt nicht" },
    { name: "X_NiMu_24.02.2025.doc", text: "" },
  ];
}

/** The pattern as a RegExp with groups short/day/month/year, or the reason it is not usable. */
export function wordPattern(pattern: string): RegExp | string {
  const esc = (x: string) => x.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
  let re = "", shorts = 0, day = 0, month = 0, year = 0, prevVar = false;
  const p = pattern.trim();
  for (let i = 0; i < p.length;) {
    const rest = p.slice(i).toLowerCase();
    const v = ["$kürzel", "$kuerzel", "$kurzel"].find((x) => rest.startsWith(x));
    if (p[i] === "*" || v) {
      if (prevVar) return "Zwischen $kürzel und * muss ein fester Text stehen (z. B. „_“).";
      if (v) { shorts++; re += "(?<short>.+?)"; i += v.length; } else { re += ".+?"; i++; }
      prevVar = true;
    } else if (rest.startsWith("$datum")) {
      i += 6;
      let format = "dd.mm.yyyy";
      if (p[i] === "[") {
        const end = p.indexOf("]", i);
        if (end < 0) return "Beim Datumsformat fehlt die schließende Klammer „]“.";
        format = p.slice(i + 1, end); i = end + 1;
      }
      for (let j = 0; j < format.length;) {
        const c = format[j].toLowerCase();
        let run = 0; while (format[j + run]?.toLowerCase() === c) run++;
        const tok = ({ "d1": ["day", "\\d{1,2}"], "d2": ["day", "\\d{2}"], "t1": ["day", "\\d{1,2}"], "t2": ["day", "\\d{2}"], "m1": ["month", "\\d{1,2}"], "m2": ["month", "\\d{2}"],
          "y2": ["year", "\\d{2}"], "j2": ["year", "\\d{2}"], "y4": ["year", "\\d{4}"], "j4": ["year", "\\d{4}"] } as Record<string, [string, string]>)[`${c}${run}`];
        if (tok) { re += `(?<${tok[0]}>${tok[1]})`; if (tok[0] === "day") day++; else if (tok[0] === "month") month++; else year++; j += run; }
        else if ("dtmyj".includes(c)) return `Datumsformat „${format}“: bitte dd, mm und yyyy (oder tt, mm, jjjj) verwenden.`;
        else { re += esc(format[j]); j++; }
      }
      prevVar = false;
    } else if (p[i] === "$") {
      return `Unbekannte Variable bei „${p.slice(i, i + 10)}“: möglich sind $kürzel und $datum[…].`;
    } else { re += esc(p[i]); i++; prevVar = false; }
  }
  if (!shorts) return "Das Muster braucht $kürzel.";
  if (shorts > 1) return "$kürzel darf nur einmal vorkommen.";
  if (day !== 1 || month !== 1 || year !== 1) return "Das Muster braucht $datum[…] mit Tag, Monat und Jahr (z. B. $datum[dd.mm.yyyy]).";
  return new RegExp(`^${re}$`, "i");
}

function wordCheck(pattern: string, fieldId: Id, write: boolean): WordPreview {
  practice();
  if (!wordFolder) invalid("Bitte zuerst einen Ordner wählen.");
  const p: WordPreview = { folder: "Protokolle (Beispiel)", rows: [], problems: [], ok: 0, failed: 0, truncated: false };
  const re = wordPattern(pattern);
  const fields = sorted(s.t.session_field);
  const field = fields.find((f) => f.id === fieldId) ?? fields[0];
  if (typeof re === "string") p.problems.push(re);
  else if (!field) p.problems.push("Es gibt noch keine Sitzungsfelder (Einstellungen → Sitzungen → Sitzungsfelder).");
  if (p.problems.length) { if (write) invalid(p.problems[0]); return p; }
  const rx = re as RegExp;
  const snapshot = Object.fromEntries(Object.entries(s.t).map(([k, m]) => [k, new Map(m as Map<string, unknown>)])) as unknown as Tables;
  const pending = s.sync.pending;
  const seen = new Set<string>();
  for (const file of mockWordFiles()) {
    const row: WordRow = { file: file.name, kuerzel: "", client: "", date: "", chars: 0, snippet: "", action: "", errors: [], warnings: [] };
    const m = file.name.toLowerCase().endsWith(".docx") ? rx.exec(file.name.slice(0, -5)) : null;
    if (!file.name.toLowerCase().endsWith(".docx")) row.errors.push("altes Word-Format (.doc): bitte in Word als .docx speichern");
    else if (!m?.groups) row.errors.push("Dateiname passt nicht zum Muster");
    else {
      const g = m.groups;
      row.kuerzel = g.short;
      const y = g.year.length === 2 ? 2000 + Number(g.year) : Number(g.year);
      const iso = `${String(y).padStart(4, "0")}-${g.month.padStart(2, "0")}-${g.day.padStart(2, "0")}`;
      if (isDate(iso)) row.date = iso as WordRow["date"]; else row.errors.push(`${g.day.padStart(2, "0")}.${g.month.padStart(2, "0")}.${y} ist kein gültiges Datum`);
      const found = [...s.t.client.values()].filter((c) => importNorm(shortOf(c)) === importNorm(g.short));
      if (found.length > 1) row.errors.push(`Kürzel „${g.short}“ haben mehrere Klient:innen`);
      else if (!found.length) row.errors.push(`keine Klient:in mit Kürzel „${g.short}“`);
      else if (row.date) {
        const c = found[0];
        row.client = fullName(c);
        const key = `${c.id}|${row.date}`;
        if (seen.has(key)) row.errors.push("noch eine Datei für dieselbe Sitzung (gleiches Kürzel und Datum)");
        else if (!file.text.trim()) row.errors.push("Datei enthält keinen Text");
        else {
          seen.add(key);
          row.chars = file.text.length;
          row.snippet = file.text.split(/\s+/).slice(0, 14).join(" ");
          const same = [...s.t.session.values()].filter((x) => x.client_id === c.id && x.date === row.date);
          if (same.some((x) => (x.entries[field.id]?.text ?? "").trim() === file.text.trim())) row.errors.push("schon übernommen (gleicher Text in dieser Sitzung)");
          else {
            const target = same.find((x) => !(x.entries[field.id]?.text ?? "").trim());
            const entries = { [field.id]: { text: file.text } };
            if (target) { row.action = "fill"; saveRecord("session", target.id, { entries }); }
            else {
              if (same.length) row.warnings.push(`an diesem Tag gibt es schon eine Sitzung mit Text in „${field.label}“: neue Sitzung angelegt`);
              row.action = "new"; saveRecord("session", undefined, { client_id: c.id, date: row.date, entries });
            }
          }
        }
      }
    }
    if (row.errors.length) { row.action = ""; p.failed++; } else p.ok++;
    p.rows.push(row);
  }
  if (!write || !p.ok) {
    s.t = snapshot; s.sync.pending = pending;
    if (write) invalid("Nichts zu importieren: keine Datei lässt sich übernehmen. Bitte die Vorschau prüfen.");
  }
  return p;
}
