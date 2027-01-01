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
  ApiError, Appointment, ApprovedQuota, AppState, AustrianLand, BankImportRow, BankPreview, BankPreviewRow, BlobRef, Booking, BookingCategory,
  ChronologyItem, ChronologyResult, Client, ClientEvent, ClientEventKind, ClientField, ClientGroup, ClientGroupKind, DeleteAllResult,
  DestroyResult, Device, DiskCheck, DiskWarning, FinanceMonth, FinanceRateRow, FinanceSummary, FinanceTotals, FinanceVat, FinanceVatQuarter,
  Id, ImportMatchBy, ImportPreview, ImportRow, InsuranceApplication, InsuranceInsurer, InsurerForm, Invoice, InvoiceDefaults, InvoiceKind,
  InvoiceVersion, MailLog, MailPreview, MailTemplate, MeetRoom, MileageRate, Money, PairingOffer, PairingState, PaymentMethod, PaymentPreview,
  PaymentRow, Practice, RecordType, RecoveryInfo, RecurringBooking, Reminder, Report, ReportKind, ReportPrefill, ReportReminderItem,
  ReportsReminders, ReportTemplate, Session, SessionDuration, SessionField, SessionKind, StatusCategory, StatusFinding, Supervision,
  SyncStatus, TestCatalogEntry, TestResult, Training, Trip, UpdateChannel, UpdateCheck, UpdateStatus, WaitlistEntry, WordPreview, WordRow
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

type Stored<T> = T & { _send_failed?: boolean; _imported?: boolean; _pdf_id?: Id };
type Tables = {
  session_field: Map<Id, SessionField>; session_kind: Map<Id, SessionKind>; session_duration: Map<Id, SessionDuration>; mail_template: Map<Id, MailTemplate>;
  client: Map<Id, Client>; session: Map<Id, Session>; invoice: Map<Id, Stored<Invoice>>; reminder: Map<Id, Stored<Reminder>>;
  appointment: Map<Id, Appointment>; meet_room: Map<Id, MeetRoom>;
  mail_log: Map<Id, MailLog>; supervision: Map<Id, Supervision>; training: Map<Id, Training>;
  booking_category: Map<Id, BookingCategory>; booking: Map<Id, Booking>; recurring_booking: Map<Id, RecurringBooking>;
  mileage_rate: Map<Id, MileageRate>; trip: Map<Id, Trip>;
  report_template: Map<Id, ReportTemplate>; report: Map<Id, Stored<Report>>;
  status_category: Map<Id, StatusCategory>; status_finding: Map<Id, StatusFinding>;
  test_catalog_entry: Map<Id, TestCatalogEntry>; test_result: Map<Id, TestResult>;
  insurance_application: Map<Id, InsuranceApplication>; approved_quota: Map<Id, ApprovedQuota>; insurer_form: Map<Id, InsurerForm>;
  waitlist_entry: Map<Id, WaitlistEntry>; client_group: Map<Id, ClientGroup>; client_field: Map<Id, ClientField>; client_event: Map<Id, ClientEvent>;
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
  deletedRecurringKeys: Set<string>;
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
  return {
    session_field: new Map(), session_kind: new Map(), session_duration: new Map(), mail_template: new Map(),
    client: new Map(), session: new Map(), invoice: new Map(), reminder: new Map(),
    appointment: new Map(), meet_room: new Map(), mail_log: new Map(), supervision: new Map(), training: new Map(),
    booking_category: new Map(), booking: new Map(), recurring_booking: new Map(), mileage_rate: new Map(), trip: new Map(),
    report_template: new Map(), report: new Map(), status_category: new Map(), status_finding: new Map(),
    test_catalog_entry: new Map(), test_result: new Map(), insurance_application: new Map(), approved_quota: new Map(), insurer_form: new Map(),
    waitlist_entry: new Map(), client_group: new Map(), client_field: new Map(), client_event: new Map(),
  };
}

function freshState(): MockState {
  return {
    stage: "new", passphrase: "", device_label: "", auto_lock_minutes: 15, last_touch: Date.now(), practice_id: "",
    recovery: null, confirm: [], pending_practice_name: "", practice: null, smtp_password: "", t: emptyTables(),
    deletedRecurringKeys: new Set(),
    blobs: new Map(), refs: new Map(), devices: [], epoch: 1, last_backup: null, meet_enabled: false,
    sync: { server_url: "", last_sync: null, pending: 0, syncing: false }, pairing: null,
    disk: { warnings: clone(DISK_WARNINGS), acknowledged: false, supported: true }, clipboard_timer: null,
  };
}

const DEFAULT_BOOKING_CATEGORIES = ["Miete", "Versicherung", "Fortbildung", "Supervision", "Büromaterial", "Fahrtkosten", "Sonstiges"];
const DEFAULT_MILEAGE_RATES: [string, string][] = [["2008-07-01", "0.42"], ["2025-01-01", "0.50"]];

const DEFAULT_REPORT_TEMPLATES: [ReportKind, string, string, string][] = [
  ["ZB", "Zeitbestätigung", "Zeitbestätigung", "Hiermit wird bestätigt, dass ${anredename}, geboren am ${geburtsdatum}, am ${termin_datum} von ${termin_von} bis ${termin_bis} Uhr einen Termin in meiner Praxis wahrgenommen hat.\n\nDiese Bestätigung dient zur Vorlage bei Arbeitgeber:in oder Schule.\n\n${ort_datum}"],
  ["BB", "Behandlungsbestätigung", "Behandlungsbestätigung", "Hiermit wird bestätigt, dass ${anredename}, geboren am ${geburtsdatum}, seit ${beginn} bei mir in psychotherapeutischer Behandlung steht.\n\nIm Zeitraum ${zeitraum} haben ${sitzungen_zeitraum} Sitzungen stattgefunden:\n${sitzungsliste}\n\nDiese Bestätigung wird auf eigenen Wunsch ausgestellt.\n\n${ort_datum}"],
  ["BF", "Befundbericht", "Psychotherapeutischer Befundbericht", "<b>Betrifft:</b> ${name}, geboren am ${geburtsdatum}, SVNR ${svnr}\n\n<b>Behandlung</b>\n${g:Herr|Frau|} ${nachname} steht seit ${beginn} bei mir in Behandlung (${methode}). Bisher haben ${sitzungen} Sitzungen stattgefunden, die letzte am ${letzte_sitzung}.\n\n<b>Diagnose(n) nach ICD-10</b>\n${diagnosen}\n\n<b>Anlass und Vorgeschichte</b>\n\n\n<b>Psychopathologischer Befund</b>\n${status}\n\n<b>Verlauf</b>\n\n\n<b>Einschätzung und Empfehlung</b>\n\n\n${ort_datum}"],
  ["SP", "Psychopathologischer Befund", "Psychopathologischer Befund (Status psychicus)", "<b>Betrifft:</b> ${name}, geboren am ${geburtsdatum}\n\nBefund vom ${status_datum}:\n\n${status}\n\n${ort_datum}"],
  ["TB", "Testbericht", "Klinisch-psychologischer Befund", "<b>Betrifft:</b> ${name}, geboren am ${geburtsdatum}, SVNR ${svnr}\n\n<b>Fragestellung</b>\n\n\n<b>Durchgeführte Verfahren</b>\n${testliste}\n\n<b>Ergebnisse</b>\n${testergebnisse}\n\n<b>Diagnose(n) nach ICD-10</b>\n${diagnosen}\n\n<b>Zusammenfassung und Empfehlung</b>\n\n\n${ort_datum}"],
  ["BR", "Brief", "", "${anrede},\n\n\n\nMit freundlichen Grüßen"],
];

const DEFAULT_STATUS_CATEGORIES: [string, string[]][] = [
  ["Äußeres Erscheinungsbild und Kontakt", ["gepflegt", "altersentsprechend", "ungepflegt", "im Kontakt freundlich und zugewandt", "kooperativ", "zurückhaltend", "misstrauisch", "distanzgemindert"]],
  ["Bewusstsein", ["wach und bewusstseinsklar", "benommen", "somnolent", "Bewusstseinstrübung", "Bewusstseinseinengung"]],
  ["Orientierung", ["zeitlich, örtlich, situativ und zur Person voll orientiert", "zeitlich unscharf orientiert", "örtlich nicht orientiert", "situativ nicht orientiert", "zur Person nicht orientiert"]],
  ["Aufmerksamkeit und Gedächtnis", ["Aufmerksamkeit und Konzentration unauffällig", "Konzentration vermindert", "Auffassung erschwert", "Merkfähigkeit vermindert", "Gedächtnis unauffällig", "Gedächtnislücken", "Konfabulationen"]],
  ["Formales Denken", ["geordnet und zielgerichtet", "verlangsamt", "gehemmt", "umständlich", "eingeengt", "Grübeln", "Gedankendrängen", "ideenflüchtig", "Gedankenabreißen", "inkohärent", "Perseverationen"]],
  ["Befürchtungen und Zwänge", ["keine Phobien oder Zwänge", "hypochondrische Befürchtungen", "Phobien", "Zwangsgedanken", "Zwangsimpulse", "Zwangshandlungen"]],
  ["Inhaltliches Denken", ["kein Hinweis auf wahnhaftes Erleben", "Wahnstimmung", "Wahnwahrnehmung", "Wahneinfall", "Beziehungswahn", "Beeinträchtigungs- oder Verfolgungswahn", "Schuldwahn", "Verarmungswahn", "Größenwahn", "überwertige Ideen"]],
  ["Wahrnehmung", ["kein Hinweis auf Sinnestäuschungen", "Illusionen", "Stimmenhören", "andere akustische Halluzinationen", "optische Halluzinationen", "Körperhalluzinationen", "Geruchs- oder Geschmackshalluzinationen"]],
  ["Ich-Störungen", ["keine Ich-Störungen", "Derealisation", "Depersonalisation", "Gedankenausbreitung", "Gedankenentzug", "Gedankeneingebung", "Fremdbeeinflussungserleben"]],
  ["Affektivität", ["Stimmung ausgeglichen", "affektiv schwingungsfähig", "Stimmung gedrückt", "hoffnungslos", "ängstlich", "innerlich unruhig", "dysphorisch-gereizt", "euphorisch", "affektarm", "affektlabil", "Schwingungsfähigkeit vermindert", "Gefühl der Gefühllosigkeit", "Insuffizienzgefühle", "Schuldgefühle", "ambivalent"]],
  ["Antrieb und Psychomotorik", ["Antrieb unauffällig", "antriebsarm", "antriebsgehemmt", "antriebsgesteigert", "motorisch unruhig", "psychomotorisch verlangsamt", "logorrhoisch", "mutistisch"]],
  ["Schlaf und vegetative Funktionen", ["Schlaf unauffällig", "Einschlafstörungen", "Durchschlafstörungen", "Früherwachen", "Morgentief", "Appetit vermindert", "Appetit gesteigert", "Libido vermindert"]],
  ["Krankheitseinsicht und Behandlungsbereitschaft", ["Krankheitseinsicht vorhanden", "Krankheitseinsicht eingeschränkt", "Behandlungsbereitschaft vorhanden", "Behandlungsbereitschaft ambivalent"]],
  ["Suizidalität", ["kein Hinweis auf akute Suizidalität", "von Suizidalität glaubhaft distanziert", "passive Todeswünsche", "Suizidgedanken ohne konkrete Pläne", "konkrete Suizidpläne", "Suizidversuch in der Vorgeschichte", "selbstverletzendes Verhalten", "absprachefähig", "kein Hinweis auf Fremdgefährdung"]],
];

const DEFAULT_TEST_CATALOGUE: string[] = [
  "BDI-II (Beck-Depressions-Inventar)", "BAI (Beck-Angst-Inventar)", "HADS-D (Hospital Anxiety and Depression Scale)",
  "PHQ-9 (Gesundheitsfragebogen für Patienten)", "GAD-7 (Generalisierte Angststörung)", "STAI (State-Trait-Angstinventar)",
  "SCL-90-S (Symptom-Checkliste)", "BSI (Brief Symptom Inventory)", "IES-R (Impact of Event Scale)", "PCL-5 (PTSD Checklist)",
  "Y-BOCS (Yale-Brown Obsessive Compulsive Scale)", "SKID-5-CV (Strukturiertes Klinisches Interview)",
  "SKID-5-PD (Persönlichkeitsstörungen)", "DIPS (Diagnostisches Interview bei psychischen Störungen)", "MMPI-2",
  "FPI-R (Freiburger Persönlichkeitsinventar)", "NEO-FFI", "PSSI (Persönlichkeits-Stil- und Störungs-Inventar)",
  "WAIS-IV (Wechsler Adult Intelligence Scale)", "WISC-V (Wechsler Intelligence Scale for Children)",
  "CFT 20-R (Grundintelligenztest)", "SPM (Standard Progressive Matrices)", "WMS-IV (Wechsler Memory Scale)",
  "VLMT (Verbaler Lern- und Merkfähigkeitstest)", "d2-R (Aufmerksamkeits- und Konzentrationstest)",
  "TAP (Testbatterie zur Aufmerksamkeitsprüfung)", "TMT (Trail Making Test)", "CERAD-Plus",
  "MMST (Mini-Mental-Status-Test)", "MoCA (Montreal Cognitive Assessment)", "DemTect",
  "CBCL/6-18R (Child Behavior Checklist)", "YSR (Youth Self-Report)", "SDQ (Strengths and Difficulties Questionnaire)",
  "DISYPS-III", "CAARS (Conners Skalen für Erwachsene)", "HASE (Homburger ADHS-Skalen für Erwachsene)", "ADOS-2",
];

function seedFinanceAndReportDefaults(tables: Tables): { catIds: Map<string, Id>; tplIds: Map<ReportKind, Id> } {
  const catIds = new Map<string, Id>();
  DEFAULT_BOOKING_CATEGORIES.forEach((name, idx) => {
    const c: BookingCategory = { id: uuid7(), name, position: idx + 1 };
    tables.booking_category.set(c.id, c);
    catIds.set(name, c.id);
  });
  DEFAULT_MILEAGE_RATES.forEach(([valid_from, rate]) => {
    const r: MileageRate = { id: uuid7(), valid_from, rate };
    tables.mileage_rate.set(r.id, r);
  });
  const tplIds = new Map<ReportKind, Id>();
  DEFAULT_REPORT_TEMPLATES.forEach(([kind, name, title, body], idx) => {
    const tpl: ReportTemplate = { id: uuid7(), kind, name, title, body, position: idx + 1 };
    tables.report_template.set(tpl.id, tpl);
    tplIds.set(kind, tpl.id);
  });
  DEFAULT_STATUS_CATEGORIES.forEach(([name, phrases], idx) => {
    const sc: StatusCategory = { id: uuid7(), name, phrases: [...phrases], position: idx + 1 };
    tables.status_category.set(sc.id, sc);
  });
  DEFAULT_TEST_CATALOGUE.forEach((name, idx) => {
    const tc: TestCatalogEntry = { id: uuid7(), name, position: idx + 1 };
    tables.test_catalog_entry.set(tc.id, tc);
  });
  return { catIds, tplIds };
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
    show_diagnosis: true, invoice_qr: false, show_due_date: true, due_date_mode: "date", due_date_text: "", uid: "", sender_name: practiceName, sender_email: "rechnungen@example.at", mail_copy: false,
    smtp_host: "mail.example.at", smtp_port: 587, smtp_security: "starttls", smtp_user: "rechnungen@example.at", smtp_password: "",
    mail_signature: "",
    supervision_active: false, supervision_hours: null, supervision_period: "year", supervision_years: null, supervision_from: null, supervision_until: null,
    training_active: false, trainings_needed: null, trainings_until: null, trainings_from: null,
    finance_active: false, calendar_active: false,
    address: "Musterstraße 1/2, 1020 Wien",
    per_diem_rate: "30.00", per_diem_min_hours: 30, per_diem_parts: 12,
    reminder_term_days: 14, reminder_fee: "0.00", reminder_attachment: "reminder_pdf", reminder_text_1: "", reminder_text_2: "", reminder_text_3: "",
    letterhead_file: null, letterhead_hide_head: false, letterhead_top_mm: 20, letterhead_bottom_mm: 18,
    approval_warn_sessions: 2, approval_warn_days: 30, application_first_sessions: 7, free_sessions: 10, application_open_days: 28,
    backup_warn_days: 7,
  };
  s.smtp_password = "demo";
  s.devices = [{ id: uuid7(), label: s.device_label || "Dieses Gerät", role: "admin", this_device: true, added_at: nowIso(), revoked: false, version: mockAppVersion, outdated: false }];

  const field = (label: string, position: number, extra: Partial<SessionField> = {}) => { const f: SessionField = { id: uuid7(), label, position, public: false, required: false, field_type: "text", options: [], ...extra }; s.t.session_field.set(f.id, f); return f; };
  // Defaults of a new practice as in the Django app and the core: four fields, four kinds.
  // Demo only: one public and one required field, so the notes PDF and the documentation check have something to show.
  field("Thema / Anliegen", 1, { public: true });
  const f1 = field("Verlauf", 2, { required: true }), f2 = field("Interventionen", 3), f3 = field("Vereinbarungen / nächste Schritte", 4);
  const kind = (name: string, label: string, counts: boolean, counts_session: boolean, position: number, key: string) => {
    const k: SessionKind = { id: uuid7(), name, label, counts, counts_session, position, key, invoice_text: "", invoice_diagnosis: false, invoice_kind: kindOfName(name), vat_rate: 0, fee: null };
    s.t.session_kind.set(k.id, k); return k;
  };
  const kTherapy = kind("Psychotherapie", "Psychotherapie", true, true, 1, "P"), kFirst = kind("Erstgespräch", "Erstgespräch", false, true, 2, "E");
  const kCancel = kind("Ausfall / Absage", "Ausfall", false, false, 3, "A");
  kind("Telefonat / Sonstiges", "Telefonat", false, true, 4, "T");
  for (const [i, [units, minutes]] of [[1, 50], [2, 100]].entries()) {
    const d: SessionDuration = { id: uuid7(), units, minutes, fee: null, position: i + 1 };
    s.t.session_duration.set(d.id, d);
  }

  const template = (name: string, informal: boolean, is_default: boolean, body: string, body_cash: string, kind: MailTemplate["kind"] = "invoice", subject = "Rechnung {nummer} vom {datum}") => {
    const m: MailTemplate = { id: uuid7(), name, kind, subject, body, body_cash, informal, is_default };
    s.t.mail_template.set(m.id, m);
    return m;
  };
  template("Sie", false, true,
    "{anrede},\n\nanbei erhalten Sie die Honorarnote für die Therapieeinheit vom {datum}.\nIch bitte Sie, den Rechnungsbetrag nach Erhalt per Überweisung zu begleichen. Bitte geben Sie die Rechnungsnummer an, damit Ihre Zahlung eindeutig zugeordnet werden kann.\n\nHerzlichen Dank.\n\nViele Grüße",
    "{anrede},\n\nim Anhang finden Sie die Rechnung für die Einheit vom {datum}.\n\nBetrag dankend erhalten.\n\nViele Grüße");
  const du = template("Du", true, false,
    "{anrede},\n\nanbei die Honorarnote für unsere Einheit vom {datum}.\nBitte überweise den Betrag nach Erhalt und gib die Rechnungsnummer an, damit ich die Zahlung zuordnen kann.\n\nDanke und liebe Grüße",
    "{anrede},\n\nim Anhang die Rechnung für unsere Einheit vom {datum}.\n\nBetrag dankend erhalten.\n\nLiebe Grüße");
  template("Sie", false, true,
    "${anrede},\n\nbei der Durchsicht meiner Buchhaltung ist mir aufgefallen, dass die Rechnung Nr. ${rechnungsnummer} vom ${datum} über ${betrag} noch offen ist.\n\nIch darf Sie freundlich daran erinnern, den Betrag bis zum ${neue_frist} zu überweisen. Sollte sich Ihre Zahlung mit dieser Nachricht gekreuzt haben, betrachten Sie dieses Schreiben bitte als gegenstandslos.\n\nVielen Dank und freundliche Grüße",
    "", "reminder_1", "Zahlungserinnerung – Rechnung ${rechnungsnummer} vom ${datum}");
  template("Du", true, false,
    "${anrede},\n\nmir ist aufgefallen, dass die Rechnung Nr. ${rechnungsnummer} vom ${datum} über ${betrag} noch offen ist.\n\nBitte überweise den Betrag bis zum ${neue_frist}. Falls du schon überwiesen hast, betrachte diese Erinnerung bitte einfach als gegenstandslos.\n\nDanke und liebe Grüße",
    "", "reminder_1", "Zahlungserinnerung – Rechnung ${rechnungsnummer} vom ${datum}");
  template("Sie", false, true,
    "${anrede},\n\nleider konnte ich bislang keinen Zahlungseingang für die Rechnung Nr. ${rechnungsnummer} vom ${datum} (offener Gesamtbetrag: ${gesamtbetrag}) feststellen.\n\nIch ersuche Sie höflich, den offenen Betrag bis spätestens ${neue_frist} unter Angabe der Rechnungsnummer zu überweisen.\n\nFreundliche Grüße",
    "", "reminder_2", "1. Mahnung – Rechnung ${rechnungsnummer} vom ${datum}");
  template("Du", true, false,
    "${anrede},\n\nleider ist für die Rechnung Nr. ${rechnungsnummer} vom ${datum} (offener Gesamtbetrag: ${gesamtbetrag}) bisher noch kein Zahlungseingang eingetroffen.\n\nBitte überweise den Betrag bis spätestens ${neue_frist} unter Angabe der Rechnungsnummer.\n\nLiebe Grüße",
    "", "reminder_2", "1. Mahnung – Rechnung ${rechnungsnummer} vom ${datum}");
  template("Sie", false, true,
    "${anrede},\n\ntrotz meiner bisherigen Erinnerungen ist die Rechnung Nr. ${rechnungsnummer} vom ${datum} (offener Gesamtbetrag: ${gesamtbetrag}) weiterhin unbeglichen.\n\nIch ersuche Sie dringend, den offenen Betrag bis spätestens ${neue_frist} unter Angabe der Rechnungsnummer zu überweisen.\n\nFreundliche Grüße",
    "", "reminder_3", "2. Mahnung – Rechnung ${rechnungsnummer} vom ${datum}");
  template("Du", true, false,
    "${anrede},\n\ntrotz meiner bisherigen Erinnerungen ist die Rechnung Nr. ${rechnungsnummer} vom ${datum} (offener Gesamtbetrag: ${gesamtbetrag}) noch immer offen.\n\nIch bitte dich dringend, den offenen Betrag bis spätestens ${neue_frist} unter Angabe der Rechnungsnummer zu überweisen.\n\nLiebe Grüße",
    "", "reminder_3", "2. Mahnung – Rechnung ${rechnungsnummer} vom ${datum}");

  const client = (c: Partial<Client>) => {
    const full: Client = {
      id: uuid7(), first_name: "", last_name: "", title_pre: "", title_post: "", gender: "", salutation: "", email: "",
      street: "", zip_code: "", city: "", phone: "", occupation: "", birth_date: null, svnr: "", insurer: "", diagnosis: "",
      invoice_diagnosis: "", fee: null, pays_cash: false, mail_template_id: null, started_on: addDays(t, -200), closed: false, files: [],
      invoice_password: randomPassword(), created_at: nowIso(), kuerzel: "", comment: "", medical_files: [], medical_seen: false, medical_seen_note: "", client_info: "",
      custom_fields: {}, ...c,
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
      cancels_id: null, cancel_reason: "",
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

  // Stage 2A & 2B defaults + demo data (finance, reports, status, tests, insurer application/quota, waitlist, group, custom field)
  const { catIds, tplIds } = seedFinanceAndReportDefaults(s.t);
  const addBooking = (b: Omit<Booking, "id" | "created_at">) => {
    const rec: Booking = { id: uuid7(), created_at: nowIso(), ...b };
    s.t.booking.set(rec.id, rec);
    return rec;
  };
  addBooking({ kind: "A", date: addDays(t, -25), amount: "650.00", text: "Praxismiete (Demo)", category_id: catIds.get("Miete") ?? null, payment_method: "U", vat_rate: 200, number: null, receipt: null, recurring_id: null, due_on: null });
  addBooking({ kind: "A", date: addDays(t, -14), amount: "48.90", text: "Fachbuch Systemische Therapie", category_id: catIds.get("Fortbildung") ?? null, payment_method: "K", vat_rate: 100, number: null, receipt: null, recurring_id: null, due_on: null });
  addBooking({ kind: "E", date: addDays(t, -18), amount: "240.00", text: "Vortragshonorar Workshop (Demo)", category_id: catIds.get("Sonstiges") ?? null, payment_method: "U", vat_rate: 200, number: null, receipt: null, recurring_id: null, due_on: null });

  const recBook: RecurringBooking = {
    id: uuid7(), kind: "A", amount: "650.00", text: "Praxismiete monatlich", category_id: catIds.get("Miete") ?? null,
    payment_method: "U", vat_rate: 200, interval: "M", start: `${t.slice(0, 7)}-01`, end: null, booked_until: `${t.slice(0, 7)}-01`, created_at: nowIso(),
  };
  s.t.recurring_booking.set(recBook.id, recBook);

  const demoTrip: Trip = {
    id: uuid7(), date: addDays(t, -10), start_time: "08:30", end_date: null, end_time: "14:00",
    origin: "Wien", destination: "St. Pölten", purpose: "Supervision und Fortbildung (Demo)", km: 1245,
    client_id: null, per_diem: computePerDiem(s.practice, tripDurationMinutes(addDays(t, -10), "08:30", null, "14:00")), created_at: nowIso(),
  };
  s.t.trip.set(demoTrip.id, demoTrip);

  const demoStatus: StatusFinding = {
    id: uuid7(), client_id: nina.id, session_id: sNina1.id, date: sNina1.date,
    selections: {
      "Äußeres Erscheinungsbild und Kontakt": ["gepflegt", "im Kontakt freundlich und zugewandt"],
      "Bewusstsein": ["wach und bewusstseinsklar"],
      "Affektivität": ["Stimmung gedrückt", "innerlich unruhig"],
      "Suizidalität": ["kein Hinweis auf akute Suizidalität", "absprachefähig"],
    },
    text: "Äußeres Erscheinungsbild und Kontakt: gepflegt, im Kontakt freundlich und zugewandt.\nBewusstsein: wach und bewusstseinsklar.\nAffektivität: Stimmung gedrückt, innerlich unruhig.\nSuizidalität: kein Hinweis auf akute Suizidalität, absprachefähig.",
    created_at: nowIso(), updated_at: nowIso(),
  };
  s.t.status_finding.set(demoStatus.id, demoStatus);

  const demoTest: TestResult = {
    id: uuid7(), client_id: nina.id, name: "BDI-II (Beck-Depressions-Inventar)", date: sNina1.date,
    scores: "Gesamtwert: 19", interpretation: "Leichte bis mittelgradige depressive Symptomatik (Demo).", created_at: nowIso(),
  };
  s.t.test_result.set(demoTest.id, demoTest);

  const demoReport: Stored<Report> = {
    id: uuid7(), client_id: nina.id, template_id: tplIds.get("BF") ?? null, kind: "BF",
    title: "Psychotherapeutischer Befundbericht", date: addDays(t, -5), recipient: "Dr. Beispiel, Fachärztin für Psychiatrie",
    body: "<b>Betrifft:</b> Mag. Nina Muster, geboren am 05.03.1990\n\n<b>Verlauf</b>\nErfundener Demo-Befundbericht.",
    finalized_at: null, created_at: nowIso(), updated_at: nowIso(),
  };
  s.t.report.set(demoReport.id, demoReport);

  const demoAppId = uuid7();
  const demoApp: InsuranceApplication = {
    id: demoAppId, client_id: nina.id, insurer: "OEGK", land: "W", insurer_name: "", kind: "E",
    requested: 40, period_from: addDays(t, -30), period_to: addDays(t, 330), diagnosis: "F32.1",
    note: "Erstantrag für Langzeittherapie (Demo).", submitted_on: addDays(t, -28),
    approved_on: addDays(t, -15), rejected_on: "", approved_sessions: 40,
    approved_from: addDays(t, -15), approved_until: addDays(t, 330), created_at: nowIso(),
  };
  s.t.insurance_application.set(demoApp.id, demoApp);
  const demoQuota: ApprovedQuota = {
    id: uuid7(), client_id: nina.id, sessions: 40, approved_on: demoApp.approved_from,
    note: "Erstantrag ÖGK Wien", application_id: demoApp.id, created_at: nowIso(),
  };
  s.t.approved_quota.set(demoQuota.id, demoQuota);

  const demoWait: WaitlistEntry = {
    id: uuid7(), first_name: "Laura", last_name: "Wartend", phone: "+43 660 0000099", email: "laura.wartend@example.at",
    insurer: "ÖGK", note: "Sucht Termin abends (Demo).", priority: 1, created_at: nowIso(),
  };
  s.t.waitlist_entry.set(demoWait.id, demoWait);

  const demoGroup: ClientGroup = {
    id: uuid7(), name: "Paar Muster–Beispiel", kind: "paar", member_ids: [nina.id, paul.id],
    note: "Paarsetting (Demo).", created_at: nowIso(),
  };
  s.t.client_group.set(demoGroup.id, demoGroup);

  const demoClientField: ClientField = { id: uuid7(), label: "Überwiesen von", multiline: false, position: 1 };
  s.t.client_field.set(demoClientField.id, demoClientField);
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

function templateKindOf(m: MailTemplate): NonNullable<MailTemplate["kind"]> {
  return m.kind === "reminder_1" || m.kind === "reminder_2" || m.kind === "reminder_3" ? m.kind : "invoice";
}

const TEMPLATE_KIND_ORDER: Record<string, number> = { invoice: 0, reminder_1: 1, reminder_2: 2, reminder_3: 3 };

function templateOf(c: Client): MailTemplate | null {
  const all = [...s.t.mail_template.values()].filter((m) => templateKindOf(m) === "invoice");
  const own = c.mail_template_id ? s.t.mail_template.get(c.mail_template_id) : undefined;
  return (own && templateKindOf(own) === "invoice" ? own : null) || all.find((m) => m.is_default) || all[0] || null;
}

function reminderTemplateOf(level: number, informal: boolean): MailTemplate | null {
  const kind = level === 1 ? "reminder_1" : level === 2 ? "reminder_2" : "reminder_3";
  const all = [...s.t.mail_template.values()].filter((m) => templateKindOf(m) === kind);
  return all.find((m) => m.informal === informal && m.is_default)
    || all.find((m) => m.informal === informal)
    || all.find((m) => m.is_default)
    || all[0]
    || null;
}

function anredeFor(c: Client, tpl: MailTemplate | null): string {
  if (c.salutation) return c.salutation;
  if (tpl?.informal) return `${c.gender === "F" ? "Liebe" : c.gender === "M" ? "Lieber" : "Hallo"} ${c.first_name}`;
  const last = [c.title_pre, c.last_name].filter(Boolean).join(" ");
  if (c.gender === "F") return `Sehr geehrte Frau ${last}`;
  if (c.gender === "M") return `Sehr geehrter Herr ${last}`;
  return `Guten Tag ${c.first_name} ${c.last_name}`;
}

function anrede(c: Client): string {
  return anredeFor(c, templateOf(c));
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
  return { ...clone(k), label: k.label ?? "", counts_session: k.counts_session ?? true, invoice_kind: invoiceKindOf(k), vat_rate: k.vat_rate ?? 0, fee: k.fee ?? null };
}

// ---------- Stage 2A & 2B pure math & formatting helpers ----------

function centsOf(v: string | number | null | undefined): number {
  if (v === null || v === undefined || v === "") return 0;
  const n = typeof v === "number" ? v : Number(String(v).replace(",", "."));
  return Number.isFinite(n) ? Math.round(n * 100) : 0;
}

function centsToMoney(cents: number): string {
  const sign = cents < 0 ? "-" : "";
  const abs = Math.abs(Math.round(cents));
  return `${sign}${Math.floor(abs / 100)}.${String(abs % 100).padStart(2, "0")}`;
}

function splitVat(grossCents: number, vatRateTenths: number): [number, number] {
  if (!vatRateTenths || !grossCents) return [grossCents, 0];
  const denom = 1000 + vatRateTenths;
  const sign = grossCents < 0 ? -1 : 1;
  const num = Math.abs(grossCents) * 1000;
  const netAbs = Math.floor((2 * num + denom) / (2 * denom));
  const net = sign * netAbs;
  return [net, grossCents - net];
}

function addMonths(iso: string, months: number): string {
  const y0 = Number(iso.slice(0, 4)), m0 = Number(iso.slice(5, 7)), d0 = Number(iso.slice(8, 10));
  const total = y0 * 12 + (m0 - 1) + months;
  const y = Math.floor(total / 12);
  const m = ((total % 12) + 12) % 12 + 1;
  const lastDay = new Date(Date.UTC(y, m, 0)).getUTCDate();
  const d = Math.min(d0, lastDay);
  return `${String(y).padStart(4, "0")}-${String(m).padStart(2, "0")}-${String(d).padStart(2, "0")}`;
}

function parseHhmm(text: string): number | null {
  const t = text.trim();
  if (!/^([01]\d|2[0-3]):[0-5]\d$/.test(t)) return null;
  return Number(t.slice(0, 2)) * 60 + Number(t.slice(3, 5));
}

function diffDays(a: string, b: string): number {
  return Math.round((Date.parse(`${b}T00:00:00Z`) - Date.parse(`${a}T00:00:00Z`)) / 86400000);
}

function tripDurationMinutes(date: string, startTime: string | null, endDate: string | null, endTime: string | null): number | null {
  if (!startTime || !endTime) return null;
  const t1 = parseHhmm(startTime), t2 = parseHhmm(endTime);
  if (t1 === null || t2 === null) return null;
  const d2 = endDate || date;
  return diffDays(date, d2) * 1440 + (t2 - t1);
}

function computePerDiem(p: Practice, durationMinutes: number | null): string {
  const rateCents = centsOf(p.per_diem_rate);
  if (durationMinutes === null || rateCents <= 0 || !p.per_diem_parts || durationMinutes <= 0) return "0.00";
  const seconds = durationMinutes * 60;
  const minSeconds = p.per_diem_min_hours * 360;
  if (seconds <= minSeconds) return "0.00";
  const startedHours = Math.floor((seconds + 3599) / 3600);
  const days = Math.floor(startedHours / 24);
  const remHours = startedHours % 24;
  const parts = days * p.per_diem_parts + Math.min(remHours, p.per_diem_parts);
  const cents = Math.floor((2 * rateCents * parts + p.per_diem_parts) / (2 * p.per_diem_parts));
  return centsToMoney(cents);
}

function kmRateFor(day: string): string {
  let best: MileageRate | null = null;
  for (const r of s.t.mileage_rate.values()) {
    if (r.valid_from <= day && (!best || r.valid_from > best.valid_from)) best = r;
  }
  return best?.rate ?? "0.00";
}

function kmMoney(kmTenths: number, rateStr: string): string {
  const prod = kmTenths * centsOf(rateStr);
  const rounded = prod >= 0 ? Math.floor((prod + 5) / 10) : Math.ceil((prod - 5) / 10);
  return centsToMoney(rounded);
}

function reminderTitle(level: number): string {
  return level === 1 ? "Zahlungserinnerung" : level === 2 ? "1. Mahnung" : "2. Mahnung";
}

function reminderFilename(num: string | number, level: number): string {
  if (level === 1) return `Zahlungserinnerung-${num}.pdf`;
  if (level === 2) return `Mahnung-1-${num}.pdf`;
  if (level === 3) return `Mahnung-2-${num}.pdf`;
  return `Mahnung-${level}-${num}.pdf`;
}

function reminderMailTexts(rem: Stored<Reminder>, inv: Stored<Invoice>, c: Client): { subject: string; body: string; attachment: string; uses_invoice_pdf: boolean } {
  const p = practice();
  const numStr = String(inv.number ?? "Rechnung");
  const invTpl = templateOf(c);
  const informal = !!invTpl?.informal;
  const remTpl = reminderTemplateOf(rem.level, informal);
  const total = centsToMoney(centsOf(inv.amount) + centsOf(rem.fee));
  const title = reminderTitle(rem.level);
  const vals: Record<string, string> = {
    anrede: anredeFor(c, remTpl ?? invTpl),
    name: fullName(c),
    vorname: c.first_name,
    nachname: c.last_name,
    rechnungsnummer: numStr,
    nummer: numStr,
    datum: formatDate(inv.date),
    betrag: `${formatMoney(inv.amount)} €`,
    zahlungsmittel: PAYMENT_METHODS[inv.payment_method] ?? "Überweisung",
    faellig: inv.due_on ? formatDate(inv.due_on) : "",
    praxis: p.name,
    mahngebuehr: `${formatMoney(rem.fee)} €`,
    gesamtbetrag: `${formatMoney(total)} €`,
    neue_frist: formatDate(rem.due_on),
    mahnstufe: title,
  };
  const subject = remTpl ? fill(remTpl.subject, vals, true).trim() : `${title} – Rechnung Nr. ${numStr}`;
  const rawBody = remTpl
    ? fill(remTpl.body, vals, true).trim()
    : `${vals.anrede},\n\nim Anhang erhalten Sie eine ${title} zu Rechnung Nr. ${numStr} vom ${vals.datum} (neue Zahlungsfrist: ${vals.neue_frist}).`;
  const sig = p.mail_signature?.trim();
  const body = sig ? `${rawBody}\n\n-- \n${sig}` : rawBody;
  const uses_invoice_pdf = rem.level === 1 && p.reminder_attachment === "invoice_pdf";
  const attachment = uses_invoice_pdf ? `${numStr}.pdf` : reminderFilename(numStr, rem.level);
  return { subject, body, attachment, uses_invoice_pdf };
}

function reminderDefaultBody(level: number): string {
  if (level === 1) return "bei der Durchsicht meiner Buchhaltung ist mir aufgefallen, dass die unten angeführte Rechnung noch offen ist. Sollte sich Ihre Überweisung mit diesem Schreiben gekreuzt haben, betrachten Sie diese Erinnerung bitte als gegenstandslos.";
  if (level === 2) return "leider konnte ich bislang keinen Zahlungseingang für die unten angeführte Rechnung feststellen. Ich ersuche Sie höflich, den offenen Betrag bis zum angegebenen Fälligkeitsdatum auf das untenstehende Konto zu überweisen.";
  return "trotz meiner bisherigen Erinnerungen ist die unten angeführte Rechnung weiterhin unbeglichen. Ich ersuche Sie dringend, den offenen Betrag bis zum angegebenen Fälligkeitsdatum auf das untenstehende Konto zu überweisen.";
}

function reportKindLabel(kind: string): string {
  switch (kind) {
    case "ZB": return "Zeitbestätigung (Arbeitgeber:in / Schule)";
    case "BB": return "Behandlungsbestätigung";
    case "BF": return "Befund / Bericht";
    case "SP": return "Psychopathologischer Befund";
    case "TB": return "Testbericht";
    default: return "Freier Brief";
  }
}

function landLabel(land: string): string {
  return ({ B: "Burgenland", K: "Kärnten", N: "Niederösterreich", O: "Oberösterreich", S: "Salzburg", ST: "Steiermark", T: "Tirol", V: "Vorarlberg", W: "Wien" } as Record<string, string>)[land] ?? "";
}

function insurerLabel(a: InsuranceApplication): string {
  if (a.insurer === "OEGK") {
    const l = landLabel(a.land);
    return l ? `ÖGK ${l}` : "ÖGK";
  }
  if (a.insurer_name.trim()) return a.insurer_name.trim();
  return a.insurer === "SVS" || a.insurer === "BVAEB" || a.insurer === "KFA" ? a.insurer : "andere Versicherung";
}

function appKindLabel(kind: string): string { return kind === "F" ? "Folgeantrag (Verlängerung)" : "Erstantrag"; }
function appKindShort(kind: string): string { return kind === "F" ? "Folgeantrag" : "Erstantrag"; }
function appStatus(a: InsuranceApplication): InsuranceApplication["status"] {
  if (a.rejected_on) return "abgelehnt";
  if (a.approved_on) return "bewilligt";
  if (a.submitted_on) return "eingereicht";
  return "in Vorbereitung";
}
function appIsPending(a: InsuranceApplication): boolean { return !!a.submitted_on && !a.approved_on && !a.rejected_on; }
function appApprovalStart(a: InsuranceApplication): string { return a.approved_from || a.approved_on; }

function groupKindLabel(kind: string): string { return kind === "familie" ? "Familie" : kind === "gruppe" ? "Gruppe" : "Paar"; }
function eventKindLabel(kind: string): string { return kind === "telefonat" ? "Telefonat" : kind === "mail" ? "E-Mail" : kind === "sonstiges" ? "Sonstiges" : "Notiz"; }

const REPORT_VARS = new Set([
  "name", "vorname", "nachname", "anredename", "anrede", "geburtsdatum", "alter", "adresse", "svnr", "versicherung",
  "beruf", "beginn", "ende", "heute", "ort_datum", "zeitraum", "sitzungen", "sitzungen_zeitraum", "sitzungsliste",
  "sitzungsdaten", "erste_sitzung", "letzte_sitzung", "termin_datum", "termin_von", "termin_bis", "diagnosen",
  "diagnosecodes", "status", "status_datum", "testliste", "testergebnisse", "praxis", "therapeut", "methode", "praxisadresse",
]);
const CLINICAL_VARS = new Set([
  "diagnosen", "diagnosecodes", "status", "status_datum", "testliste", "testergebnisse", "svnr", "versicherung",
  "sitzungsliste", "sitzungsdaten", "sitzungen", "sitzungen_zeitraum", "methode",
]);

function validateReportTemplate(kind: string, texts: string[]): void {
  const unknown = new Set<string>(), forbidden = new Set<string>();
  for (const text of texts) {
    for (const m of text.matchAll(/\$\{([^{}\n\r]+)\}/g)) {
      const inner = m[1];
      if (inner.startsWith("g:")) {
        const pipes = inner.slice(2).split("|").length - 1;
        if (pipes !== 1 && pipes !== 2) invalid(`Ungültige Geschlechtsform: \${${inner}}`);
      } else if (!REPORT_VARS.has(inner)) {
        unknown.add(`\${${inner}}`);
      } else if (kind === "ZB" && CLINICAL_VARS.has(inner)) {
        forbidden.add(`\${${inner}}`);
      }
    }
  }
  if (unknown.size) invalid(`Unbekannte Variable: ${[...unknown].sort().join(", ")}`);
  if (forbidden.size) invalid(`In einer Zeitbestätigung nicht erlaubt (Datenschutz): ${[...forbidden].sort().join(", ")}`);
}

function expandGender(text: string, gender: string): string {
  return text.replace(/\$\{g:([^{}]+)\}/g, (full, inner: string) => {
    const parts = inner.split("|");
    if (parts.length !== 2 && parts.length !== 3) return full;
    const [male, female, neutral] = parts;
    if (gender === "M" || gender === "m") return male;
    if (gender === "F" || gender === "f" || gender === "W" || gender === "w") return female;
    return neutral !== undefined ? neutral : `${male} / ${female}`;
  });
}

function fillReport(text: string, vals: Record<string, string>, gender: string): string {
  const marks: string[] = [];
  const pass1 = text.replace(/\0/g, "").replace(/\$\{([A-Za-z_]+)\}/g, (full, name: string) => {
    if (!(name in vals)) return full;
    const idx = marks.length;
    marks.push(vals[name]);
    return `\0${idx}\0`;
  });
  const pass2 = expandGender(pass1, gender);
  return pass2.replace(/\0(\d+)\0/g, (_, idx: string) => marks[Number(idx)] ?? "");
}

function practicePlace(address: string): string {
  for (const line of address.replace(/\r\n/g, "\n").split("\n").reverse()) {
    const m = /(?:^|[^\w])(\d{4,5})\s+([^,\d][^,]*)$/.exec(line.trim());
    if (m) return m[2].trim();
  }
  return "";
}

function stripRichHtml(text: string): string {
  return text.replace(/\r\n/g, "\n").split("\n").map((l) =>
    l.replace(/<\/?(?:b|i|u|ul|ol)>/g, "").replace(/<\/li>/g, "").replace(/<li>/g, "• ")
  ).join("\n");
}

function snippetText(text: string, maxChars: number): string {
  const clean = stripRichHtml(text).replace(/\s+/g, " ").trim();
  const chars = [...clean];
  return chars.length <= maxChars ? clean : `${chars.slice(0, maxChars).join("")}…`;
}

function composeStatusText(selections: Record<string, string[]>): string {
  const lines: string[] = [];
  const seen = new Set<string>();
  const emit = (name: string, phrases: string[]) => {
    const clean = phrases.map((p) => p.trim().replace(/\.+$/, "").trim()).filter(Boolean);
    if (clean.length) lines.push(`${name}: ${clean.join(", ")}.`);
  };
  for (const cat of sorted(s.t.status_category)) {
    if (selections[cat.name]) { emit(cat.name, selections[cat.name]); seen.add(cat.name); }
  }
  for (const [name, phrases] of Object.entries(selections)) {
    if (!seen.has(name) && name.trim()) emit(name.trim(), phrases);
  }
  return lines.join("\n");
}

function outReminder(r: Stored<Reminder>): Reminder {
  const { _pdf_id, ...rest } = r;
  const inv = s.t.invoice.get(r.invoice_id);
  const c = s.t.client.get(r.client_id);
  const totalCents = (inv ? centsOf(inv.amount) : 0) + centsOf(r.fee);
  return {
    ...clone(rest),
    title: reminderTitle(r.level),
    invoice_number: inv?.number ?? null,
    total: centsToMoney(totalCents),
    client_name: c ? `${c.last_name} ${c.first_name}`.trim() : "",
  };
}

function outBooking(b: Booking): Booking {
  const [net, vat] = splitVat(centsOf(b.amount), b.vat_rate ?? 0);
  const cat = b.category_id ? s.t.booking_category.get(b.category_id) : undefined;
  return { ...clone(b), net: centsToMoney(net), vat: centsToMoney(vat), category_name: cat?.name ?? null };
}

function recurringStepMonths(interval: string): number { return interval === "Q" ? 3 : interval === "J" ? 12 : 1; }

function recurringDueDates(r: RecurringBooking, until: string): string[] {
  if (!isDate(r.start) || !isDate(until)) return [];
  const limit = r.end && isDate(r.end) && r.end < until ? r.end : until;
  const step = recurringStepMonths(r.interval);
  const out: string[] = [];
  for (let n = 0; n <= 12000; n++) {
    const day = addMonths(r.start, n * step);
    if (day > limit) break;
    out.push(day);
  }
  return out;
}

function recurringNextDue(r: RecurringBooking): string | null {
  if (!isDate(r.start)) return null;
  const step = recurringStepMonths(r.interval);
  for (let n = 0; n <= 12000; n++) {
    const day = addMonths(r.start, n * step);
    if (r.end && day > r.end) return null;
    if (!r.booked_until || day > r.booked_until) return day;
  }
  return null;
}

function outRecurring(r: RecurringBooking): RecurringBooking {
  const [net, vat] = splitVat(centsOf(r.amount), r.vat_rate ?? 0);
  const cat = r.category_id ? s.t.booking_category.get(r.category_id) : undefined;
  return { ...clone(r), net: centsToMoney(net), vat: centsToMoney(vat), category_name: cat?.name ?? null, next_due: recurringNextDue(r) };
}

function outTrip(t: Trip): Trip {
  const rate = kmRateFor(t.date);
  const mins = tripDurationMinutes(t.date, t.start_time, t.end_date, t.end_time);
  const hours = mins === null ? null : Math.round((mins / 60) * 100) / 100;
  const c = t.client_id ? s.t.client.get(t.client_id) : undefined;
  return { ...clone(t), rate, km_money: kmMoney(t.km, rate), hours, client_name: c ? `${c.last_name} ${c.first_name}`.trim() : null };
}

function outReportTemplate(t: ReportTemplate): ReportTemplate {
  return { ...clone(t), kind_label: reportKindLabel(t.kind) };
}

function outReport(r: Stored<Report>): Report {
  const { _pdf_id, ...rest } = r;
  const c = s.t.client.get(r.client_id);
  return {
    ...clone(rest),
    locked: !!r.finalized_at,
    has_pdf: !!_pdf_id,
    kind_label: reportKindLabel(r.kind),
    label: r.title.trim() || reportKindLabel(r.kind),
    client_name: c ? `${c.last_name} ${c.first_name}`.trim() : "",
  };
}

function outApplication(a: InsuranceApplication): InsuranceApplication {
  const c = s.t.client.get(a.client_id);
  return {
    ...clone(a),
    status: appStatus(a),
    is_pending: appIsPending(a),
    insurer_label: insurerLabel(a),
    kind_label: appKindLabel(a.kind),
    client_name: c ? `${c.last_name} ${c.first_name}`.trim() : "",
  };
}

function outGroup(g: ClientGroup): ClientGroup {
  const member_ids = g.member_ids.filter((cid) => s.t.client.has(cid));
  const member_names = member_ids.map((cid) => fullName(s.t.client.get(cid)!));
  return { ...clone(g), member_ids, member_names, kind_label: groupKindLabel(g.kind) };
}

function outEvent(e: ClientEvent): ClientEvent {
  return { ...clone(e), kind_label: eventKindLabel(e.kind) };
}

function syncQuotaForApplication(app: InsuranceApplication): void {
  const existing = [...s.t.approved_quota.values()].find((q) => q.application_id === app.id);
  const sessions = app.approved_on && !app.rejected_on && app.approved_sessions && app.approved_sessions > 0 ? app.approved_sessions : null;
  if (!sessions) {
    if (existing) s.t.approved_quota.delete(existing.id);
    return;
  }
  const approved_on = appApprovalStart(app);
  const note = `${appKindLabel(app.kind)} ${insurerLabel(app)}`;
  if (existing) {
    existing.sessions = sessions;
    existing.approved_on = approved_on;
    existing.note = note;
  } else {
    const q: ApprovedQuota = { id: uuid7(), client_id: app.client_id, sessions, approved_on, note, application_id: app.id, created_at: nowIso() };
    s.t.approved_quota.set(q.id, q);
  }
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

type Prefill = Pick<Invoice, "kind"> & { vat_rate: number; kind_fee: Money | null; service: string; extra_text: string; print_diagnosis: boolean; print_svnr: boolean; print_address: boolean };

/** What an invoice takes over once from its session's kind (as `prefill` in the core): layout kind, service text, extra
 *  text, diagnosis (kind's "Diagnose auf Rechnung", else psychotherapy as client / practice say), SVNR on psychotherapy only, address on. */
function prefillOf(c: Client, sessionId?: Id, kind?: InvoiceKind): Prefill {
  const x = sessionId ? s.t.session.get(sessionId) : undefined;
  const k = x?.kind_id ? s.t.session_kind.get(x.kind_id) : undefined;
  const layout: InvoiceKind = k ? invoiceKindOf(k) : x ? "T" : kind && ["T", "E", "A"].includes(kind) ? kind : "T";
  const rule = c.invoice_diagnosis ? c.invoice_diagnosis === "J" : practice().show_diagnosis;
  return {
    kind: layout, vat_rate: k?.vat_rate ?? 0, kind_fee: k?.fee ?? null, service: k?.name.trim() || DEFAULT_SERVICE[layout], extra_text: k?.invoice_text ?? "",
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

const MEDICAL_FILE_LABEL = "Ärztliche Bestätigung";
function isMedicalLabel(label: string | undefined): boolean {
  const l = (label ?? "").trim().toLowerCase();
  return l.includes("ärztliche bestätigung") || l.includes("aerztliche bestaetigung");
}
function unifiedClientFiles(c: Client): BlobRef[] {
  const out: BlobRef[] = clone(c.files ?? []);
  for (const m of c.medical_files ?? []) {
    if (out.some((f) => f.id === m.id)) continue;
    const mapped = clone(m);
    if (!(mapped.label ?? "").trim()) mapped.label = MEDICAL_FILE_LABEL;
    out.push(mapped);
  }
  return out;
}
function hasMedicalFile(c: Client): boolean {
  return !!(c.medical_files?.length) || (c.files ?? []).some((f) => isMedicalLabel(f.label));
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
  const quota_approved = [...s.t.approved_quota.values()].filter((q) => q.client_id === c.id && q.sessions > 0).reduce((sum, q) => sum + q.sessions, 0);
  const quota_covered = quota_approved > 0 ? practice().free_sessions + quota_approved : null;
  const quota_left = quota_covered !== null ? Math.max(0, quota_covered - counting.length) : null;
  const quota_over = quota_covered !== null ? Math.max(0, counting.length - quota_covered) : 0;
  return {
    ...clone(c), custom_fields: clone(c.custom_fields ?? {}), full_name: fullName(c), svnr_full: svnrFull(c), unit_fee: unitFee(c), salutation_text: anrede(c),
    session_count: counting.length, sitting_count: sittings.length, unit_total: unitTotal,
    quota_approved, quota_covered, quota_left, quota_over,
    start, kuerzel: short, kuerzel_duplicate: same > 1,
    last_date: lastDate(c.id), retention_over: retentionOver(c.id),
    files: unifiedClientFiles(c),
    medical_files: clone(c.medical_files ?? []), medical_seen: !!c.medical_seen, medical_seen_note: c.medical_seen_note ?? "", client_info: c.client_info ?? "",
    medical_uploaded: hasMedicalFile(c), medical: !!c.medical_seen || hasMedicalFile(c),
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
  const grp = x.group_id ? s.t.client_group.get(x.group_id) : undefined;
  const validKind = x.kind_id ? s.t.session_kind.get(x.kind_id) : undefined;
  return {
    ...clone(x), group_id: grp?.id ?? null, group_name: grp?.name ?? null,
    kind_id: validKind?.id ?? null, kind_key: validKind?.key ?? null,
    units: unitsOf(x), counts: sessionCounts(x), counts_session: sessionIsSitting(x), nr: sessionNr(x), total_nr: totalNr(x), missing_fields: missing, invoice_id: inv?.id ?? null, texts,
  };
}

/** Running number within the client: by date, then created_at, then id (as the core); non-sittings are omitted. */
function sessionNr(x: Session): number | null {
  if (!sessionIsSitting(x)) return null;
  const key = (y: Session) => `${y.date}\u0000${y.created_at}\u0000${y.id}`;
  const own = [...s.t.session.values()].filter((y) => y.client_id === x.client_id && sessionIsSitting(y)).map(key).sort();
  return own.indexOf(key(x)) + 1;
}

/** Running number over all counting sittings: by date, then created_at, then id (as the core); non-sittings are omitted. */
function totalNr(x: Session): number | null {
  if (!sessionIsSitting(x)) return null;
  const key = (y: Session) => `${y.date}\u0000${y.created_at}\u0000${y.id}`;
  return [...s.t.session.values()].filter(sessionIsSitting).map(key).sort().indexOf(key(x)) + 1;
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
  for (const b of s.t.booking.values()) if (b.number && b.number > start && b.number < start + 1000) last = Math.max(last, b.number);
  if (last + 1 >= start + 1000) invalid(`Für ${year} sind alle 999 Rechnungsnummern vergeben.`);
  return last + 1;
}

function cancelledById(invoiceId: Id): Id | null {
  for (const i of s.t.invoice.values()) if (i.cancels_id === invoiceId) return i.id;
  return null;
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
  if (cur.cancels_id) invalid("Eine Stornorechnung lässt sich nicht bearbeiten.");
  if (cancelledById(id)) invalid("Eine stornierte Rechnung lässt sich nicht bearbeiten.");
  if (cur.sent_at || [...s.t.mail_log.values()].some((m) => m.invoice_id === id && m.ok)) fail("already_sent", "Diese Rechnung wurde schon verschickt und lässt sich nicht mehr bearbeiten.");
  const { session_id: _, ...f } = fields;
  if ("client_id" in f && f.client_id !== cur.client_id) invalid("Zu welcher Person die Rechnung gehört, lässt sich nach dem Abschließen nicht mehr ändern.");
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
  const c = s.t.client.get(id) ?? fail("not_found", "Diese Person gibt es nicht (mehr).");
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
  for (const ap of [...s.t.appointment.values()].filter((y) => y.client_id === id)) {
    s.t.appointment.delete(ap.id);
  }
  for (const rem of [...s.t.reminder.values()].filter((y) => y.client_id === id)) {
    if (rem._pdf_id) { s.blobs.delete(rem._pdf_id); s.refs.delete(rem._pdf_id); }
    s.t.reminder.delete(rem.id);
  }
  for (const rep of [...s.t.report.values()].filter((y) => y.client_id === id)) {
    if (rep._pdf_id) { s.blobs.delete(rep._pdf_id); s.refs.delete(rep._pdf_id); }
    s.t.report.delete(rep.id);
  }
  for (const m of [s.t.status_finding, s.t.test_result, s.t.insurance_application, s.t.approved_quota, s.t.client_event] as Map<Id, { client_id: Id }>[]) {
    for (const [k, v] of [...m.entries()]) if (v.client_id === id) m.delete(k);
  }
  for (const g of s.t.client_group.values()) g.member_ids = g.member_ids.filter((m) => m !== id);
  for (const tr of s.t.trip.values()) if (tr.client_id === id) tr.client_id = null;
  drop([...(c.files ?? []), ...(c.medical_files ?? [])]);
  s.t.client.delete(id);
  changed();
  return out;
}

function outInvoice(i: Stored<Invoice>): Invoice {
  const { _send_failed, _imported, ...rest } = i;
  const locked = !!i.finalized_at;
  const cash = i.payment_method !== "U";
  const is_storno = !!i.cancels_id;
  const cancelled_by = cancelledById(i.id);
  const is_open = locked && !is_storno && !cancelled_by && !cash && !i.paid_on;
  const due = i.due_on ?? addDays(i.date, practice().payment_term_days);
  const is_overdue = is_open && due < today();
  const c = s.t.client.get(i.client_id);
  // The linked session's kind: shown instead of the invoice kind; a draft takes its kind from it (as the core).
  const x = i.session_id ? s.t.session.get(i.session_id) : undefined;
  const k = x?.kind_id ? s.t.session_kind.get(x.kind_id) : undefined;
  // Since 0.2.2 the invoice keeps its own kind and texts; only older drafts (service null) follow the session.
  const kind = x && !locked && i.service == null ? invoiceKindOfSession(x) : i.kind;
  const session_kind_label = k ? (k.label?.trim() || k.name.split("\n")[0].trim()) : null;
  const vat_rate = i.vat_rate ?? 0;
  const [netCents, vatCents] = splitVat(centsOf(i.amount), vat_rate);
  return {
    ...clone(rest), kind, vat_rate, cancels_id: i.cancels_id ?? null, cancel_reason: i.cancel_reason ?? "",
    net: centsToMoney(netCents), vat: centsToMoney(vatCents), cancelled_by,
    locked, imported: locked && !!_imported && !i.anonymized, cash, is_open, is_overdue, session_kind_label,
    service_label: i.service != null ? (i.service.split("\n").map((l) => l.trim()).find((l) => l) ?? null) : session_kind_label,
    provisional_number: locked ? undefined : nextNumber(Number(i.date.slice(0, 4))),
    // "überfällig" is no status of its own (Stefan 2026-12-08): overdue invoices are open, `is_overdue` on top.
    status: is_storno ? "storno" : cancelled_by ? "storniert" : !locked ? "entwurf" : cash ? "bar" : i.paid_on ? "bezahlt" : "offen",
    not_sent: locked && !i.sent_at && !!_send_failed,
    client_name: i.anonymized ? "anonymisiert" : c ? `${c.last_name} ${c.first_name}` : "",
    anonymized: !!i.anonymized, edited_at: i.edited_at ?? null,
    versions: (i.versions ?? []).map((v) => ({ ...v, sent: v.current && !!i.sent_at })),
  };
}

const MOCK_FONTS = ["DejaVu Sans", "Open Sans", "Source Sans 3", "Roboto", "Comfortaa", "Libertinus Serif"];

function outPractice(): Practice {
  const p = clone(practice());
  const due_date_mode = p.due_date_mode === "date" || p.due_date_mode === "text" || p.due_date_mode === "none"
    ? p.due_date_mode
    : p.show_due_date !== false ? "date" : "none";
  return { ...p, due_date_mode, smtp_password: "", smtp_password_set: s.smtp_password !== "", fonts: [...MOCK_FONTS] };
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
  const c = s.t.client.get(a.client_id) ?? fail("not_found", "Diese Person gibt es nicht (mehr).");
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
  const pre = prefillOf(c, a.session_id, kind);
  const amount = pre.kind_fee ?? (kind === "T" && !c.fee && durationFee ? durationFee : (kind === "T" ? money(timesUnits(Math.round(Number(unitFee(c)) * 100), units) / 100) : money(Number(unitFee(c)))));
  return {
    date, kind, units, amount, payment_method,
    due_on: payment_method === "U" && p.payment_term_days ? addDays(date, p.payment_term_days) : null,
    vat_rate: pre.vat_rate,
    service: pre.service, extra_text: pre.extra_text, print_diagnosis: pre.print_diagnosis, print_svnr: pre.print_svnr, print_address: pre.print_address,
  };
}

const isDate = (v: unknown): v is string => typeof v === "string" && /^\d{4}-\d{2}-\d{2}$/.test(v) && !Number.isNaN(Date.parse(v));
const isMoney = (v: unknown): v is string => typeof v === "string" && /^\d+(\.\d{1,2})?$/.test(v);
function invalid(message: string): never {
  fail("invalid", message);
}

function checkTexts(fields: Record<string, unknown>, names: string[], known: Set<string>, oldForm: boolean): void {
  for (const n of names) {
    const bad = typeof fields[n] === "string" ? unknownVariables(fields[n] as string, known, oldForm) : [];
    if (bad.length) invalid(`Unbekannte Variable: ${bad.map((b) => `\${${b}}`).join(", ")}`);
  }
}

function changed(): void { if (s.sync.server_url) s.sync.pending += 1; }

/** The UI's file list as stored refs: every file must have been uploaded with `blob_put`. Preserves optional labels. */
function filesIn(value: unknown): BlobRef[] {
  if (value === null) return [];
  if (!Array.isArray(value)) invalid("Ungültige Datei-Angabe.");
  const out: BlobRef[] = [];
  for (const x of value as { id?: Id; label?: unknown }[]) {
    const ref = s.refs.get(String(x?.id)) ?? fail("not_found", "Diese Datei ist nicht (mehr) vorhanden.");
    if (out.some((o) => o.id === ref.id)) continue;
    const entry = clone(ref);
    if (x && "label" in x) {
      if (x.label !== null && x.label !== undefined && typeof x.label !== "string") invalid("Datei-Label: bitte nur Text angeben.");
      const label = typeof x.label === "string" ? x.label.trim() : "";
      if ([...label].length > 120) invalid("Datei-Label: höchstens 120 Zeichen.");
      if (label) entry.label = label;
      else delete entry.label;
    }
    out.push(entry);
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
      checkTexts(f, ["vat_note", "text_transfer", "text_cash", "invoice_text", "due_date_text"], NAMES, false);
      checkTexts(f, ["invoice_password_pattern"], PASSWORD_NAMES, false);
      if ("due_date_mode" in f) {
        const mode = String(f.due_date_mode ?? "").trim();
        if (!["date", "text", "none"].includes(mode)) invalid("Zahlungsziel-Anzeige: Datum, eigener Text oder nichts.");
        f.due_date_mode = mode;
        f.show_due_date = mode === "date";
      } else if ("show_due_date" in f) {
        f.due_date_mode = f.show_due_date ? "date" : "none";
      }
      if ("due_date_text" in f) {
        f.due_date_text = String(f.due_date_text ?? "").trim();
        if ([...String(f.due_date_text)].length > 300) invalid("Eigener Text zum Zahlungsziel: höchstens 300 Zeichen.");
      }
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
      if ("supervision_period" in f && !["year", "years", "custom", "training"].includes(String(f.supervision_period))) invalid("Zeitraum: pro Jahr, X Jahre, eigener Zeitraum oder während der Ausbildung unter Supervision.");
      if ("supervision_years" in f && f.supervision_years !== null && !(Number.isInteger(f.supervision_years) && Number(f.supervision_years) >= 1 && Number(f.supervision_years) <= 20)) {
        invalid("Supervisionen (Jahre): bitte eine ganze Zahl zwischen 1 und 20 eingeben.");
      }
      for (const k of ["supervision_from", "supervision_until"]) {
        if (k in f) { if (f[k] === "") f[k] = null; if (f[k] !== null && !isDate(f[k])) invalid("Datum (Supervisionen): bitte ein gültiges Datum eingeben (oder leer lassen)."); }
      }
      const supFrom = "supervision_from" in f ? f.supervision_from : p.supervision_from;
      const supUntil = "supervision_until" in f ? f.supervision_until : p.supervision_until;
      if (supFrom && supUntil && String(supFrom) > String(supUntil)) invalid("Supervisionen (Zeitraum): das Startdatum liegt nach dem Enddatum.");
      if ("supervision_hours" in f) {
        const h = typeof f.supervision_hours === "string" ? parseUnits(f.supervision_hours) : f.supervision_hours;
        if (h === "" || h === undefined) f.supervision_hours = null;
        else if (h !== null && !(typeof h === "number" && hasTwoPlaces(h) && h >= 0.01)) invalid("Benötigte Supervisionsstunden: bitte eine Zahl über 0 eingeben (oder leer lassen).");
        else f.supervision_hours = h;
      }
      if ("trainings_needed" in f) {
        const n = typeof f.trainings_needed === "string" ? parseUnits(f.trainings_needed) : f.trainings_needed;
        if (n === "" || n === undefined) f.trainings_needed = null;
        else if (n !== null && !(typeof n === "number" && hasTwoPlaces(n) && n >= 0.01 && n <= 10000)) invalid("Benötigte ECTS: bitte eine Zahl über 0 eingeben (oder leer lassen).");
        else f.trainings_needed = n;
      }
      for (const k of ["trainings_until", "trainings_from"]) {
        if (k in f) { if (f[k] === "") f[k] = null; if (f[k] !== null && !isDate(f[k])) invalid("Datum: bitte ein gültiges Datum eingeben (oder leer lassen)."); }
      }
      const until = "trainings_until" in f ? f.trainings_until : p.trainings_until;
      const from = "trainings_from" in f ? f.trainings_from : p.trainings_from;
      const needed = "trainings_needed" in f ? f.trainings_needed : p.trainings_needed;
      if (needed !== null && needed !== undefined && !until) invalid("Ausbildungen: bitte auch das Datum eingeben, bis wann sie nötig sind.");
      if (from && until && String(from) > String(until)) invalid("Zählen ab: das Datum liegt nach dem Fälligkeitsdatum.");
      if ("address" in f) {
        f.address = String(f.address ?? "").replace(/\r\n/g, "\n").trim();
        if ([...String(f.address)].length > 500) invalid("Adresse: höchstens 500 Zeichen.");
      }
      if ("per_diem_rate" in f && !isMoney(String(f.per_diem_rate))) invalid("Taggeld: bitte einen Betrag ab 0 eingeben.");
      if ("per_diem_rate" in f) f.per_diem_rate = money(Number(f.per_diem_rate));
      if ("per_diem_min_hours" in f && !(Number.isInteger(f.per_diem_min_hours) && Number(f.per_diem_min_hours) >= 0 && Number(f.per_diem_min_hours) <= 240)) invalid("Taggeld-Mindestdauer: 0 bis 24 Stunden.");
      if ("per_diem_parts" in f && !(Number.isInteger(f.per_diem_parts) && Number(f.per_diem_parts) >= 1 && Number(f.per_diem_parts) <= 24)) invalid("Taggeld-Teile: 1 bis 24.");
      if ("reminder_term_days" in f && !(Number.isInteger(f.reminder_term_days) && Number(f.reminder_term_days) >= 1 && Number(f.reminder_term_days) <= 90)) invalid("Mahnfrist: 1 bis 90 Tage.");
      if ("reminder_fee" in f && !isMoney(String(f.reminder_fee))) invalid("Mahnspesen: bitte einen Betrag ab 0 eingeben.");
      if ("reminder_fee" in f) f.reminder_fee = money(Number(f.reminder_fee));
      if ("letterhead_top_mm" in f && !(Number.isInteger(f.letterhead_top_mm) && Number(f.letterhead_top_mm) >= 5 && Number(f.letterhead_top_mm) <= 100)) invalid("Briefpapier oberer Rand: 5 bis 100 mm.");
      if ("letterhead_bottom_mm" in f && !(Number.isInteger(f.letterhead_bottom_mm) && Number(f.letterhead_bottom_mm) >= 5 && Number(f.letterhead_bottom_mm) <= 100)) invalid("Briefpapier unterer Rand: 5 bis 100 mm.");
      for (const k of ["approval_warn_sessions", "application_first_sessions", "free_sessions"]) {
        if (k in f && !(Number.isInteger(f[k]) && Number(f[k]) >= 0 && Number(f[k]) <= 100)) invalid("Sitzungsgrenzen: 0 bis 100.");
      }
      for (const k of ["approval_warn_days", "application_open_days"]) {
        if (k in f && !(Number.isInteger(f[k]) && Number(f[k]) >= 0 && Number(f[k]) <= 365)) invalid("Tagesgrenzen: 0 bis 365 Tage.");
      }
      if ("backup_warn_days" in f && !(Number.isInteger(f.backup_warn_days) && Number(f.backup_warn_days) >= 0 && Number(f.backup_warn_days) <= 365)) {
        invalid("Sicherungserinnerung: 0 (aus) bis 365 Tage.");
      }
      if ("letterhead_file" in f && f.letterhead_file !== null) {
        const ref = s.refs.get(String((f.letterhead_file as { id?: Id })?.id)) ?? fail("not_found", "Diese Datei ist nicht (mehr) vorhanden.");
        if (!["image/png", "image/jpeg"].includes(ref.mime)) invalid("Bitte ein PNG- oder JPEG-Bild wählen.");
        f.letterhead_file = clone(ref);
      }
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
      const next: SessionField = { id: cur?.id ?? uuid7(), label: "", position: s.t.session_field.size + 1, public: false, required: false, field_type: "text", options: [], ...cur, ...f } as SessionField;
      next.public = !!next.public; next.required = !!next.required;
      if (next.rows == null) delete next.rows;
      else if (!Number.isInteger(next.rows) || next.rows < 3 || next.rows > 60) invalid("Die Zeilenzahl muss zwischen 3 und 60 liegen.");
      next.label = String(next.label).trim();
      if (!next.label) invalid("Die Überschrift fehlt.");
      const ft = String(next.field_type ?? "").trim() || "text";
      if (ft !== "text" && ft !== "select") invalid("Feldtyp: bitte Text oder Auswahl wählen.");
      next.field_type = ft;
      const rawOpts = Array.isArray(next.options) ? next.options : [];
      const cleaned: string[] = [];
      for (const o of rawOpts) {
        const t = String(o ?? "").trim();
        if (!t) continue;
        if ([...t].length > 100) invalid("Auswahloptionen: höchstens 100 Zeichen pro Eintrag.");
        if (!cleaned.includes(t)) cleaned.push(t);
      }
      if (cleaned.length > 200) invalid("Auswahloptionen: höchstens 200 Einträge.");
      next.options = next.field_type === "text" ? [] : cleaned;
      s.t.session_field.set(next.id, next); changed();
      return clone(next);
    }
    case "session_kind": {
      const cur = id ? s.t.session_kind.get(id) ?? fail("not_found", "Diese Dienstleistung gibt es nicht (mehr).") : null;
      const next: SessionKind = { id: cur?.id ?? uuid7(), name: "", label: "", counts: true, counts_session: true, position: s.t.session_kind.size + 1, key: "", invoice_text: "", invoice_diagnosis: false, fee: null, ...cur, ...f } as SessionKind;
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
      next.vat_rate = Number(next.vat_rate ?? 0);
      if (!Number.isInteger(next.vat_rate) || next.vat_rate < 0 || next.vat_rate > 990) invalid("USt-Satz: 0 bis 99 %.");
      if (next.fee === null || next.fee === undefined || String(next.fee).trim() === "") {
        next.fee = null;
      } else {
        const normalized = String(next.fee).trim().replace(",", ".");
        if (!isMoney(normalized)) invalid("Honorar: bitte einen Betrag ab 0 eingeben (oder leer lassen).");
        next.fee = money(Number(normalized));
      }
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
      const next: MailTemplate = { id: cur?.id ?? uuid7(), name: "", kind: "invoice", subject: "Rechnung {nummer} vom {datum}", body: "", body_cash: "", informal: false, is_default: false, ...cur, ...f } as MailTemplate;
      next.name = String(next.name).trim();
      const kind = templateKindOf(next);
      next.kind = kind;
      if (!next.name) invalid("Der Name der Vorlage fehlt.");
      if (!next.subject.trim() || !next.body.trim()) invalid("Betreff und E-Mail-Text werden gebraucht.");
      if (kind === "invoice" && !next.body_cash.trim()) invalid("Betreff und beide E-Mail-Texte werden gebraucht.");
      if ([...s.t.mail_template.values()].some((m) => m.id !== next.id && templateKindOf(m) === kind && m.name.toLowerCase() === next.name.toLowerCase())) invalid("Jede Vorlage dieses Typs braucht einen eigenen Namen.");
      checkTexts(next as unknown as Record<string, unknown>, ["subject", "body", "body_cash"], NAMES, true);
      if (cur && templateKindOf(cur) === "invoice" && kind !== "invoice" && ![...s.t.mail_template.values()].some((m) => m.id !== next.id && templateKindOf(m) === "invoice")) {
        invalid("Mindestens eine Rechnungsvorlage wird gebraucht.");
      }
      if (next.is_default) {
        for (const m of s.t.mail_template.values()) if (templateKindOf(m) === kind) m.is_default = false;
      }
      s.t.mail_template.set(next.id, next);
      if (![...s.t.mail_template.values()].some((m) => templateKindOf(m) === kind && m.is_default)) next.is_default = true;
      if (cur && templateKindOf(cur) !== kind && cur.is_default) {
        const oldKind = templateKindOf(cur);
        const firstOld = [...s.t.mail_template.values()].find((m) => m.id !== next.id && templateKindOf(m) === oldKind);
        if (firstOld) firstOld.is_default = true;
      }
      changed();
      return clone(next);
    }
    case "client": {
      for (const k of ["full_name", "svnr_full", "unit_fee", "session_count", "sitting_count", "unit_total", "quota_approved", "quota_covered", "quota_left", "quota_over", "salutation_text", "created_at", "start", "kuerzel_duplicate", "ended_on", "medical", "medical_uploaded", "video_links"]) delete f[k];
      const hasFiles = "files" in f;
      const hasMedFiles = "medical_files" in f;
      if (hasFiles) f.files = filesIn(f.files);
      if (hasMedFiles) f.medical_files = filesIn(f.medical_files);
      else if (hasFiles) f.medical_files = [];
      const cur = id ? s.t.client.get(id) ?? fail("not_found", "Diese Person gibt es nicht (mehr).") : null;
      const next: Client = {
        id: cur?.id ?? uuid7(), first_name: "", last_name: "", title_pre: "", title_post: "", gender: "", salutation: "", email: "",
        street: "", zip_code: "", city: "", phone: "", occupation: "", birth_date: null, svnr: "", insurer: "", diagnosis: "",
        invoice_diagnosis: "", fee: null, pays_cash: false, mail_template_id: null, started_on: "", closed: false, files: [], medical_files: [], medical_seen: false, medical_seen_note: "", client_info: "",
        custom_fields: {}, invoice_password: "", kuerzel: "", comment: "", created_at: cur?.created_at ?? nowIso(), ...cur, ...f,
      } as Client;
      if ("custom_fields" in f) {
        if (f.custom_fields === null) next.custom_fields = {};
        else if (typeof f.custom_fields === "object" && !Array.isArray(f.custom_fields)) {
          const cf: Record<string, string> = {};
          for (const [k, v] of Object.entries(f.custom_fields as Record<string, unknown>)) {
            const key = k.trim();
            if (!key) continue;
            if (v !== null && typeof v !== "string") invalid("Eigene Felder: bitte nur Text angeben.");
            const val = v === null ? "" : v.replace(/\r\n/g, "\n").trimEnd();
            if ([...val].length > 10000) invalid("Eigene Felder: höchstens 10000 Zeichen pro Feld.");
            if (val.trim()) cf[key] = val;
          }
          next.custom_fields = cf;
        } else invalid("Ungültige Angabe bei eigenen Feldern.");
      }
      next.started_on = (next.started_on ?? "").trim() as Client["started_on"];
      next.kuerzel = (next.kuerzel ?? "").trim();
      next.comment = String(next.comment ?? "").trim();
      next.client_info = String(next.client_info ?? "").trimEnd();
      splitSvnr(next);
      if ([...next.client_info].length > 20000) invalid("Informationen: höchstens 20000 Zeichen.");
      next.medical_seen = !!next.medical_seen;
      next.medical_seen_note = next.medical_seen ? String(next.medical_seen_note ?? "").trim() : "";
      if ([...next.medical_seen_note].length > 500) invalid("Notiz zur ärztlichen Bestätigung: höchstens 500 Zeichen.");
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
      for (const k of ["end_time", "client_name", "client_kuerzel", "group_name", "label", "place", "overlaps", "session_id", "created_at", "updated_at"]) delete f[k];
      const cur = id ? s.t.appointment.get(id) ?? fail("not_found", "Dieser Termin ist nicht (mehr) vorhanden.") : null;
      const next: Appointment = {
        id: cur?.id ?? uuid7(), client_id: null, group_id: null, title: "", date: today(), start_time: "09:00",
        minutes: Math.max(5, practice().minutes_per_unit || 50), location: "praxis", location_text: "", status: "planned",
        note: "", series_id: null, series_interval_weeks: null, created_at: cur?.created_at ?? nowIso(), updated_at: nowIso(), ...cur, ...f,
      } as Appointment;
      next.client_id = next.client_id ? String(next.client_id).trim() || null : null;
      next.group_id = next.group_id ? String(next.group_id).trim() || null : null;
      next.title = String(next.title ?? "").trim();
      next.date = String(next.date ?? "").trim();
      next.start_time = String(next.start_time ?? "").trim();
      next.location = String(next.location ?? "").trim() as Appointment["location"];
      next.location_text = String(next.location_text ?? "").trim();
      next.status = String(next.status ?? "").trim() as Appointment["status"];
      next.note = String(next.note ?? "").replace(/\r\n/g, "\n").trimEnd();
      next.minutes = Number(next.minutes);
      if (!isDate(next.date)) invalid("Datum: bitte ein gültiges Datum eingeben.");
      if (!/^([01]\d|2[0-3]):[0-5]\d$/.test(next.start_time)) invalid("Uhrzeit: bitte im Format HH:MM eingeben (z. B. 09:00).");
      if (!Number.isInteger(next.minutes) || next.minutes < 5 || next.minutes > 1440) invalid("Dauer: 5 bis 1440 Minuten.");
      if (!["praxis", "online", "other"].includes(next.location)) invalid("Ort: Praxis, Online oder Anderer Ort.");
      if (!["planned", "done", "cancelled", "no_show"].includes(next.status)) invalid("Status: geplant, stattgefunden, nicht erschienen oder abgesagt.");
      if ([...next.title].length > 200) invalid("Titel: höchstens 200 Zeichen.");
      if ([...next.location_text].length > 200) invalid("Ortsangabe: höchstens 200 Zeichen.");
      if ([...next.note].length > 2000) invalid("Notiz: höchstens 2000 Zeichen.");
      if (next.group_id && !s.t.client_group.has(next.group_id)) invalid("Die gewählte Gruppe gibt es nicht (mehr).");
      if (next.client_id) {
        if (!s.t.client.has(next.client_id)) invalid("Die gewählte Person gibt es nicht (mehr).");
      } else if (!next.title && !next.group_id) {
        invalid("Bitte eine Person, eine Gruppe oder einen Titel für den Termin angeben.");
      }
      next.updated_at = nowIso();
      s.t.appointment.set(next.id, next); changed();
      return outAppointment(next);
    }
    case "session": {
      for (const k of ["invoice_id", "texts", "created_at", "updated_at", "nr", "total_nr", "kind_key", "missing_fields", "group_name"]) delete f[k];
      if ("files" in f) f.files = filesIn(f.files);
      const cur = id ? s.t.session.get(id) ?? fail("not_found", "Diese Sitzung gibt es nicht (mehr).") : null;
      const at = nowIso();
      const next: Session = { id: cur?.id ?? uuid7(), client_id: "", date: today(), minutes: null, units: null, kind_id: null, counts: null, counts_session: null, files: [], group_id: null, entries: {}, created_at: at, ...cur, ...f, updated_at: at } as Session;
      if (next.units !== null && !validUnits(next.units, 99.99)) invalid("Einheiten: bitte eine Zahl von 0,01 bis 99,99 eingeben (oder leer lassen).");
      if (next.units !== null) next.units = unitsHundredths(next.units) / 100;
      if (next.units && !next.minutes) next.minutes = durationOf(next.units)?.minutes ?? Math.max(1, unitsMinutes(next.units, practice().minutes_per_unit));
      if (cur && next.client_id !== cur.client_id) invalid("Die Sitzung gehört zu einer anderen Person und lässt sich nicht verschieben.");
      if (!s.t.client.has(next.client_id)) invalid("Bitte eine Klientin / einen Klienten wählen.");
      if (!isDate(next.date)) invalid("Datum: bitte ein Datum eingeben.");
      if (next.kind_id && !s.t.session_kind.has(next.kind_id)) next.kind_id = null;
      next.group_id = next.group_id ? String(next.group_id).trim() || null : null;
      if (next.group_id && !s.t.client_group.has(next.group_id)) next.group_id = null;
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
        "finalized_at", "sent_at", "sent_to", "paid_on", "last_paid_on", "created_at", "session_kind_label", "service_label", "anonymized", "edited_at", "versions",
        "net", "vat", "cancelled_by", "cancels_id", "cancel_reason"]) delete f[k];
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
        vat_rate: d?.vat_rate ?? 0, cancels_id: null, cancel_reason: "",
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
      next.vat_rate = Number(next.vat_rate ?? 0);
      if (!Number.isInteger(next.vat_rate) || next.vat_rate < 0 || next.vat_rate > 990) invalid("USt-Satz: 0 bis 99 %.");
      if (next.session_id) {
        if (!s.t.session.has(next.session_id)) next.session_id = null;
        else if (s.t.session.get(next.session_id)!.client_id !== next.client_id) invalid("Die Sitzung gehört zu einer anderen Person.");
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
    case "meet_room":
    case "reminder":
      return fail("read_only", "Das lässt sich so nicht ändern.");
    case "booking_category": {
      const cur = id ? s.t.booking_category.get(id) ?? fail("not_found", "Diese Kategorie gibt es nicht (mehr).") : null;
      const next: BookingCategory = { id: cur?.id ?? uuid7(), name: "", position: s.t.booking_category.size + 1, ...cur, ...f } as BookingCategory;
      next.name = String(next.name ?? "").trim();
      if (!next.name) invalid("Der Name der Kategorie fehlt.");
      if ([...next.name].length > 100) invalid("Kategorie: höchstens 100 Zeichen.");
      s.t.booking_category.set(next.id, next); changed();
      return clone(next);
    }
    case "booking": {
      for (const k of ["net", "vat", "category_name", "recurring_id", "due_on", "created_at"]) delete f[k];
      const cur = id ? s.t.booking.get(id) ?? fail("not_found", "Diese Buchung gibt es nicht (mehr).") : null;
      const next: Booking = {
        id: cur?.id ?? uuid7(), kind: "A", date: today(), amount: "0.00", text: "", category_id: null,
        payment_method: "U", vat_rate: 0, number: null, receipt: null, recurring_id: cur?.recurring_id ?? null,
        due_on: cur?.due_on ?? null, created_at: cur?.created_at ?? nowIso(), ...cur, ...f,
      } as Booking;
      if (!isDate(next.date)) invalid("Datum: bitte ein gültiges Datum eingeben.");
      if (!["A", "E"].includes(next.kind)) invalid("Art: Ausgabe (A) oder Zusatzeinnahme (E).");
      const rawAmt = typeof next.amount === "number" ? String(next.amount) : String(next.amount ?? "");
      if (!isMoney(rawAmt) || centsOf(rawAmt) < 1) invalid("Betrag: bitte mindestens 0,01 € eingeben.");
      next.amount = money(Number(rawAmt));
      next.text = String(next.text ?? "").trim();
      if (!next.text) invalid("Der Buchungstext fehlt.");
      if ([...next.text].length > 300) invalid("Text: höchstens 300 Zeichen.");
      if (!["U", "B", "K"].includes(next.payment_method)) invalid("Unbekannte Zahlungsart.");
      next.vat_rate = Number(next.vat_rate ?? 0);
      if (!Number.isInteger(next.vat_rate) || next.vat_rate < 0 || next.vat_rate > 990) invalid("USt-Satz: 0 bis 99 %.");
      next.category_id = next.category_id ? String(next.category_id).trim() || null : null;
      if (next.category_id && !s.t.booking_category.has(next.category_id)) invalid("Die gewählte Kategorie gibt es nicht (mehr).");
      if (next.kind !== "E") {
        if (next.number !== null && next.number !== undefined) invalid("Rechnungsnummern sind nur bei Zusatzeinnahmen möglich.");
        next.number = null;
      } else if (next.number !== null && next.number !== undefined) {
        const n = Number(next.number);
        if (!Number.isInteger(n) || n <= 0) invalid("Rechnungsnummer: bitte eine positive ganze Zahl eingeben.");
        const taken = [...s.t.invoice.values()].some((i) => i.number === n) || [...s.t.booking.values()].some((b) => b.id !== next.id && b.number === n);
        if (taken) invalid(`Die Rechnungsnummer ${n} ist schon vergeben.`);
        next.number = n;
      } else next.number = null;
      if ("receipt" in f) {
        if (f.receipt === null) next.receipt = null;
        else {
          const ref = s.refs.get(String((f.receipt as { id?: Id })?.id)) ?? fail("not_found", "Diese Datei ist nicht (mehr) vorhanden.");
          next.receipt = clone(ref);
        }
      }
      s.t.booking.set(next.id, next); changed();
      return outBooking(next);
    }
    case "recurring_booking": {
      for (const k of ["net", "vat", "category_name", "next_due", "booked_until", "created_at"]) delete f[k];
      const cur = id ? s.t.recurring_booking.get(id) ?? fail("not_found", "Dieser Dauerauftrag gibt es nicht (mehr).") : null;
      const next: RecurringBooking = {
        id: cur?.id ?? uuid7(), kind: "A", amount: "0.00", text: "", category_id: null, payment_method: "U",
        vat_rate: 0, interval: "M", start: today(), end: null, booked_until: cur?.booked_until ?? null,
        created_at: cur?.created_at ?? nowIso(), ...cur, ...f,
      } as RecurringBooking;
      if (!["A", "E"].includes(next.kind)) invalid("Art: Ausgabe (A) oder Zusatzeinnahme (E).");
      const rawAmt = typeof next.amount === "number" ? String(next.amount) : String(next.amount ?? "");
      if (!isMoney(rawAmt) || centsOf(rawAmt) < 1) invalid("Betrag: bitte mindestens 0,01 € eingeben.");
      next.amount = money(Number(rawAmt));
      next.text = String(next.text ?? "").trim();
      if (!next.text) invalid("Der Buchungstext fehlt.");
      if ([...next.text].length > 300) invalid("Text: höchstens 300 Zeichen.");
      if (!["U", "B", "K"].includes(next.payment_method)) invalid("Unbekannte Zahlungsart.");
      next.vat_rate = Number(next.vat_rate ?? 0);
      if (!Number.isInteger(next.vat_rate) || next.vat_rate < 0 || next.vat_rate > 990) invalid("USt-Satz: 0 bis 99 %.");
      next.category_id = next.category_id ? String(next.category_id).trim() || null : null;
      if (next.category_id && !s.t.booking_category.has(next.category_id)) invalid("Die gewählte Kategorie gibt es nicht (mehr).");
      if (!["M", "Q", "J"].includes(next.interval)) invalid("Rhythmus: monatlich (M), vierteljährlich (Q) oder jährlich (J).");
      if (!isDate(next.start)) invalid("Erste Buchung am: bitte ein gültiges Datum eingeben.");
      next.end = next.end ? String(next.end).trim() || null : null;
      if (next.end) {
        if (!isDate(next.end)) invalid("Letzte Buchung bis: bitte ein gültiges Datum eingeben.");
        if (next.end < next.start) invalid("Das Enddatum darf nicht vor dem Startdatum liegen.");
      }
      s.t.recurring_booking.set(next.id, next); changed();
      return outRecurring(next);
    }
    case "mileage_rate": {
      const cur = id ? s.t.mileage_rate.get(id) ?? fail("not_found", "Diesen Kilometergeld-Satz gibt es nicht (mehr).") : null;
      const next: MileageRate = { id: cur?.id ?? uuid7(), valid_from: "", rate: "0.00", ...cur, ...f } as MileageRate;
      if (!isDate(next.valid_from)) invalid("Gültig ab: bitte ein gültiges Datum eingeben.");
      const rawRate = typeof next.rate === "number" ? String(next.rate) : String(next.rate ?? "");
      if (!isMoney(rawRate) || centsOf(rawRate) > 10000) invalid("Kilometergeld: bitte einen Betrag zwischen 0,00 und 100,00 € eingeben.");
      next.rate = money(Number(rawRate));
      if ([...s.t.mileage_rate.values()].some((r) => r.id !== next.id && r.valid_from === next.valid_from)) invalid("Für dieses Datum gibt es schon einen Kilometergeld-Satz.");
      s.t.mileage_rate.set(next.id, next); changed();
      return clone(next);
    }
    case "trip": {
      for (const k of ["per_diem", "created_at", "rate", "km_money", "hours", "client_name"]) delete f[k];
      const cur = id ? s.t.trip.get(id) ?? fail("not_found", "Diese Fahrt gibt es nicht (mehr).") : null;
      const next: Trip = {
        id: cur?.id ?? uuid7(), date: today(), start_time: null, end_date: null, end_time: null,
        origin: "", destination: "", purpose: "", km: 0, client_id: null, per_diem: "0.00",
        created_at: cur?.created_at ?? nowIso(), ...cur, ...f,
      } as Trip;
      if (!isDate(next.date)) invalid("Datum: bitte ein gültiges Datum eingeben.");
      next.start_time = next.start_time ? String(next.start_time).trim() || null : null;
      next.end_time = next.end_time ? String(next.end_time).trim() || null : null;
      next.end_date = next.end_date ? String(next.end_date).trim() || null : null;
      if (next.end_date === next.date) next.end_date = null;
      if (next.end_date) {
        if (!isDate(next.end_date)) invalid("Rückkehrdatum: bitte ein gültiges Datum eingeben.");
        if (next.end_date < next.date) invalid("Das Rückkehrdatum darf nicht vor dem Fahrtdatum liegen.");
      }
      if ((next.start_time !== null) !== (next.end_time !== null)) invalid("Für das Taggeld bitte sowohl Abfahrts- als auch Rückkehrzeit angeben (oder beide leer lassen).");
      if (next.start_time && next.end_time) {
        if (parseHhmm(next.start_time) === null || parseHhmm(next.end_time) === null) invalid("Uhrzeit: bitte im Format HH:MM eingeben.");
        const mins = tripDurationMinutes(next.date, next.start_time, next.end_date, next.end_time) ?? 0;
        if (mins <= 0) invalid("Die Rückkehr muss nach der Abfahrt liegen.");
      }
      next.origin = String(next.origin ?? "").trim();
      next.destination = String(next.destination ?? "").trim();
      next.purpose = String(next.purpose ?? "").trim();
      if (!next.origin || !next.destination) invalid("Bitte Abfahrtsort („Von“) und Zielort („Nach“) angeben.");
      if ([...next.origin].length > 200 || [...next.destination].length > 200) invalid("Von / Nach: höchstens 200 Zeichen.");
      if (!next.purpose) invalid("Bitte den Zweck der Fahrt angeben.");
      if ([...next.purpose].length > 300) invalid("Zweck: höchstens 300 Zeichen.");
      next.km = Number(next.km ?? 0);
      if (!Number.isInteger(next.km) || next.km < 0 || next.km > 10_000_000) invalid("Kilometer: Wert zu groß.");
      next.client_id = next.client_id ? String(next.client_id).trim() || null : null;
      if (next.client_id && !s.t.client.has(next.client_id)) next.client_id = null;
      next.per_diem = computePerDiem(practice(), tripDurationMinutes(next.date, next.start_time, next.end_date, next.end_time));
      s.t.trip.set(next.id, next); changed();
      return outTrip(next);
    }
    case "report_template": {
      delete f.kind_label;
      const cur = id ? s.t.report_template.get(id) ?? fail("not_found", "Diese Berichtsvorlage gibt es nicht (mehr).") : null;
      const next: ReportTemplate = { id: cur?.id ?? uuid7(), kind: "BR", name: "", title: "", body: "", position: s.t.report_template.size + 1, ...cur, ...f } as ReportTemplate;
      next.kind = String(next.kind ?? "").trim() as ReportKind;
      next.name = String(next.name ?? "").trim();
      next.title = String(next.title ?? "").trim();
      next.body = String(next.body ?? "").replace(/\r\n/g, "\n").trimEnd();
      if (!["ZB", "BB", "BF", "SP", "TB", "BR"].includes(next.kind)) invalid("Art: bitte eine gültige Berichtsart wählen (ZB, BB, BF, SP, TB oder BR).");
      if (!next.name) invalid("Der Name der Vorlage fehlt.");
      if ([...next.name].length > 100) invalid("Name der Vorlage: höchstens 100 Zeichen.");
      if ([...next.title].length > 200) invalid("Titel des Dokuments: höchstens 200 Zeichen.");
      if (!next.body.trim()) invalid("Der Text der Vorlage fehlt.");
      if ([...next.body].length > 50000) invalid("Text: höchstens 50000 Zeichen.");
      validateReportTemplate(next.kind, [next.title, next.body]);
      s.t.report_template.set(next.id, next); changed();
      return outReportTemplate(next);
    }
    case "report": {
      for (const k of ["finalized_at", "created_at", "updated_at", "locked", "has_pdf", "kind_label", "label", "client_name"]) delete f[k];
      const cur = id ? s.t.report.get(id) ?? fail("not_found", "Dieses Dokument gibt es nicht (mehr).") : null;
      if (cur?.finalized_at) fail("finalized", "Ein abgeschlossenes Dokument kann nicht mehr geändert werden.");
      const at = nowIso();
      const next: Stored<Report> = {
        id: cur?.id ?? uuid7(), client_id: "", template_id: null, kind: "BR", title: "", date: today(), recipient: "", body: "",
        finalized_at: null, created_at: cur?.created_at ?? at, ...cur, ...f, updated_at: at,
      } as Stored<Report>;
      if (cur && next.client_id !== cur.client_id) invalid("Das Dokument gehört zu einer anderen Person und lässt sich nicht verschieben.");
      if (!s.t.client.has(next.client_id)) invalid("Bitte eine Klientin / einen Klienten wählen.");
      next.kind = String(next.kind ?? "").trim() as ReportKind;
      next.title = String(next.title ?? "").trim();
      next.date = String(next.date ?? "").trim();
      next.recipient = String(next.recipient ?? "").replace(/\r\n/g, "\n").trimEnd();
      next.body = String(next.body ?? "").replace(/\r\n/g, "\n").trimEnd();
      next.template_id = next.template_id ? String(next.template_id).trim() || null : null;
      if (!["ZB", "BB", "BF", "SP", "TB", "BR"].includes(next.kind)) invalid("Art: bitte eine gültige Berichtsart wählen.");
      if (!isDate(next.date)) invalid("Datum: bitte ein gültiges Datum eingeben.");
      if ([...next.title].length > 200) invalid("Titel: höchstens 200 Zeichen.");
      if ([...next.recipient].length > 2000) invalid("Empfänger:in: höchstens 2000 Zeichen.");
      if ([...next.body].length > 100000) invalid("Text: höchstens 100000 Zeichen.");
      if (next.template_id && !s.t.report_template.has(next.template_id)) next.template_id = null;
      s.t.report.set(next.id, next); changed();
      return outReport(next);
    }
    case "status_category": {
      const cur = id ? s.t.status_category.get(id) ?? fail("not_found", "Diese Befundkategorie gibt es nicht (mehr).") : null;
      const next: StatusCategory = { id: cur?.id ?? uuid7(), name: "", phrases: [], position: s.t.status_category.size + 1, ...cur, ...f } as StatusCategory;
      next.name = String(next.name ?? "").trim();
      if (!next.name) invalid("Der Name der Befundkategorie fehlt.");
      if ([...next.name].length > 100) invalid("Kategorie: höchstens 100 Zeichen.");
      const cleaned: string[] = [];
      for (const p of (Array.isArray(next.phrases) ? next.phrases : [])) {
        const t = String(p).trim();
        if (t && !cleaned.includes(t)) cleaned.push(t);
      }
      next.phrases = cleaned;
      s.t.status_category.set(next.id, next); changed();
      return clone(next);
    }
    case "status_finding": {
      for (const k of ["created_at", "updated_at"]) delete f[k];
      const cur = id ? s.t.status_finding.get(id) ?? fail("not_found", "Dieser Status psychicus ist nicht (mehr) vorhanden.") : null;
      const at = nowIso();
      const next: StatusFinding = {
        id: cur?.id ?? uuid7(), client_id: "", session_id: null, date: today(), selections: {}, text: "",
        created_at: cur?.created_at ?? at, ...cur, ...f, updated_at: at,
      } as StatusFinding;
      if (cur && next.client_id !== cur.client_id) invalid("Der Befund gehört zu einer anderen Person und lässt sich nicht verschieben.");
      if (!s.t.client.has(next.client_id)) invalid("Bitte eine Klientin / einen Klienten wählen.");
      if (!isDate(next.date)) invalid("Datum: bitte ein gültiges Datum eingeben.");
      next.session_id = next.session_id ? String(next.session_id).trim() || null : null;
      if (next.session_id) {
        const sess = s.t.session.get(next.session_id);
        if (!sess) next.session_id = null;
        else if (sess.client_id !== next.client_id) invalid("Die gewählte Sitzung gehört zu einer anderen Person.");
      }
      const cleanSel: Record<string, string[]> = {};
      for (const [k, vals] of Object.entries(next.selections ?? {})) {
        const key = k.trim();
        if (!key || !Array.isArray(vals)) continue;
        const clean = vals.map((v) => String(v).trim()).filter(Boolean);
        if (clean.length) cleanSel[key] = clean;
      }
      next.selections = cleanSel;
      next.text = String(next.text ?? "").replace(/\r\n/g, "\n").trimEnd();
      if (!next.text.trim() && Object.keys(next.selections).length) next.text = composeStatusText(next.selections);
      if ([...next.text].length > 50000) invalid("Befundtext: höchstens 50000 Zeichen.");
      s.t.status_finding.set(next.id, next); changed();
      return clone(next);
    }
    case "test_catalog_entry": {
      const cur = id ? s.t.test_catalog_entry.get(id) ?? fail("not_found", "Dieses Testverfahren gibt es nicht (mehr).") : null;
      const next: TestCatalogEntry = { id: cur?.id ?? uuid7(), name: "", position: s.t.test_catalog_entry.size + 1, ...cur, ...f } as TestCatalogEntry;
      next.name = String(next.name ?? "").trim();
      if (!next.name) invalid("Der Name des Testverfahrens fehlt.");
      if ([...next.name].length > 150) invalid("Testverfahren: höchstens 150 Zeichen.");
      s.t.test_catalog_entry.set(next.id, next); changed();
      return clone(next);
    }
    case "test_result": {
      delete f.created_at;
      const cur = id ? s.t.test_result.get(id) ?? fail("not_found", "Dieses Testergebnis gibt es nicht (mehr).") : null;
      const next: TestResult = {
        id: cur?.id ?? uuid7(), client_id: "", name: "", date: today(), scores: "", interpretation: "",
        created_at: cur?.created_at ?? nowIso(), ...cur, ...f,
      } as TestResult;
      if (cur && next.client_id !== cur.client_id) invalid("Das Testergebnis gehört zu einer anderen Person und lässt sich nicht verschieben.");
      if (!s.t.client.has(next.client_id)) invalid("Bitte eine Klientin / einen Klienten wählen.");
      next.name = String(next.name ?? "").trim();
      if (!next.name) invalid("Bitte ein Testverfahren angeben.");
      if ([...next.name].length > 150) invalid("Testverfahren: höchstens 150 Zeichen.");
      if (!isDate(next.date)) invalid("Datum: bitte ein gültiges Datum eingeben.");
      next.scores = String(next.scores ?? "").replace(/\r\n/g, "\n").trimEnd();
      next.interpretation = String(next.interpretation ?? "").replace(/\r\n/g, "\n").trimEnd();
      if ([...next.scores].length > 10000) invalid("Werte: höchstens 10000 Zeichen.");
      if ([...next.interpretation].length > 20000) invalid("Interpretation: höchstens 20000 Zeichen.");
      s.t.test_result.set(next.id, next); changed();
      return clone(next);
    }
    case "insurance_application": {
      for (const k of ["created_at", "status", "is_pending", "insurer_label", "kind_label", "client_name"]) delete f[k];
      const cur = id ? s.t.insurance_application.get(id) ?? fail("not_found", "Dieser Kassenantrag ist nicht (mehr) vorhanden.") : null;
      const next: InsuranceApplication = {
        id: cur?.id ?? uuid7(), client_id: "", insurer: "OEGK", land: "", insurer_name: "", kind: "E",
        requested: null, period_from: "", period_to: "", diagnosis: "", note: "",
        submitted_on: "", approved_on: "", rejected_on: "", approved_sessions: null,
        approved_from: "", approved_until: "", created_at: cur?.created_at ?? nowIso(), ...cur, ...f,
      } as InsuranceApplication;
      for (const k of ["insurer", "land", "insurer_name", "kind", "period_from", "period_to", "diagnosis", "submitted_on", "approved_on", "rejected_on", "approved_from", "approved_until"] as const) {
        (next as unknown as Record<string, string>)[k] = String(next[k] ?? "").trim();
      }
      next.note = String(next.note ?? "").replace(/\r\n/g, "\n").trimEnd();
      if (cur && next.client_id !== cur.client_id) invalid("Der Antrag gehört zu einer anderen Person und lässt sich nicht verschieben.");
      if (!s.t.client.has(next.client_id)) invalid("Bitte eine Klientin / einen Klienten wählen.");
      if (!["OEGK", "SVS", "BVAEB", "KFA", "X"].includes(next.insurer)) invalid("Versicherungsträger: ÖGK, SVS, BVAEB, KFA oder andere.");
      if (next.insurer === "OEGK") {
        if (!landLabel(next.land)) invalid("Bei der ÖGK bitte die Landesstelle wählen.");
      } else if (next.land && !landLabel(next.land)) invalid("Ungültige Landesstelle.");
      if (!["E", "F"].includes(next.kind)) invalid("Antragsart: Erstantrag oder Folgeantrag.");
      if ([...next.insurer_name].length > 100) invalid("Name des Trägers: höchstens 100 Zeichen.");
      if ([...next.note].length > 10000) invalid("Anmerkungen: höchstens 10000 Zeichen.");
      if (next.requested !== null && (!Number.isInteger(next.requested) || next.requested < 1 || next.requested > 500)) invalid("Beantragte Sitzungen: 1 bis 500.");
      if (next.approved_sessions !== null && (!Number.isInteger(next.approved_sessions) || next.approved_sessions < 1 || next.approved_sessions > 500)) invalid("Bewilligte Sitzungen: 1 bis 500.");
      const icd = cleanIcd(next.diagnosis);
      if (icd.error) invalid(icd.error);
      next.diagnosis = icd.value;
      for (const [label, d] of [
        ["Zeitraum von", next.period_from], ["Zeitraum bis", next.period_to], ["Eingereicht am", next.submitted_on],
        ["Bewilligt am", next.approved_on], ["Abgelehnt am", next.rejected_on], ["Bewilligung gilt ab", next.approved_from], ["Bewilligung gilt bis", next.approved_until],
      ] as [string, string][]) {
        if (d && !isDate(d)) invalid(`${label}: bitte ein gültiges Datum eingeben.`);
      }
      if (next.period_from && next.period_to && next.period_to < next.period_from) invalid("Das Ende des Zeitraums liegt vor dem Beginn.");
      if (next.approved_on && next.rejected_on) invalid("Ein Antrag ist entweder bewilligt oder abgelehnt.");
      if (!next.approved_on && (next.approved_sessions !== null || next.approved_from || next.approved_until)) invalid("Bewilligungsangaben sind nur mit einem Datum bei „bewilligt am“ möglich.");
      const start = appApprovalStart(next);
      if (start && next.approved_until && next.approved_until < start) invalid("Das Ende der Bewilligung liegt vor ihrem Beginn.");
      s.t.insurance_application.set(next.id, next);
      syncQuotaForApplication(next);
      changed();
      return outApplication(next);
    }
    case "approved_quota": {
      for (const k of ["application_id", "created_at"]) delete f[k];
      const cur = id ? s.t.approved_quota.get(id) ?? fail("not_found", "Dieses Kontingent gibt es nicht (mehr).") : null;
      const next: ApprovedQuota = {
        id: cur?.id ?? uuid7(), client_id: "", sessions: 0, approved_on: today(), note: "",
        application_id: cur?.application_id ?? null, created_at: cur?.created_at ?? nowIso(), ...cur, ...f,
      } as ApprovedQuota;
      next.approved_on = String(next.approved_on ?? "").trim();
      next.note = String(next.note ?? "").trim();
      if (cur && next.client_id !== cur.client_id) invalid("Das Kontingent gehört zu einer anderen Person und lässt sich nicht verschieben.");
      if (!s.t.client.has(next.client_id)) invalid("Bitte eine Klientin / einen Klienten wählen.");
      next.sessions = Number(next.sessions);
      if (!Number.isInteger(next.sessions) || next.sessions < 1 || next.sessions > 500) invalid("Bewilligte Sitzungen: 1 bis 500.");
      if (!isDate(next.approved_on)) invalid("Datum „bewilligt am“: bitte ein gültiges Datum eingeben.");
      if ([...next.note].length > 200) invalid("Notiz: höchstens 200 Zeichen.");
      s.t.approved_quota.set(next.id, next); changed();
      return clone(next);
    }
    case "insurer_form": {
      delete f.uploaded_at;
      const cur = id ? s.t.insurer_form.get(id) ?? fail("not_found", "Dieses Formular gibt es nicht (mehr).") : null;
      const next: InsurerForm = {
        id: cur?.id ?? uuid7(), title: "", file: cur?.file as BlobRef, uploaded_at: cur?.uploaded_at ?? nowIso(), ...cur, ...f,
      } as InsurerForm;
      next.title = String(next.title ?? "").trim();
      if (!next.title) invalid("Die Bezeichnung des Formulars fehlt.");
      if ([...next.title].length > 150) invalid("Bezeichnung: höchstens 150 Zeichen.");
      if ("file" in f) {
        const fid = String((f.file as { id?: Id } | null)?.id ?? "");
        if (!fid) invalid("Bitte eine PDF-Datei hochladen.");
        const ref = s.refs.get(fid) ?? fail("not_found", "Diese Datei ist nicht (mehr) vorhanden.");
        const blob = s.blobs.get(fid);
        if (!blob) invalid("Die PDF-Datei wurde auf diesem Gerät nicht gefunden.");
        let header = "";
        try { header = atob(blob.data.slice(0, 12)); } catch { /* ignore */ }
        if (!header.startsWith("%PDF-")) invalid("Bitte eine PDF-Datei hochladen.");
        next.file = clone(ref);
      }
      if (!next.file || !next.file.id) invalid("Bitte eine PDF-Datei hochladen.");
      s.t.insurer_form.set(next.id, next); changed();
      return clone(next);
    }
    case "waitlist_entry": {
      delete f.created_at;
      const cur = id ? s.t.waitlist_entry.get(id) ?? fail("not_found", "Dieser Wartelisteneintrag ist nicht (mehr) vorhanden.") : null;
      const maxPrio = [...s.t.waitlist_entry.values()].reduce((m, w) => Math.max(m, w.priority), 0);
      const next: WaitlistEntry = {
        id: cur?.id ?? uuid7(), first_name: "", last_name: "", phone: "", email: "", insurer: "", note: "",
        priority: maxPrio + 1, created_at: cur?.created_at ?? nowIso(), ...cur, ...f,
      } as WaitlistEntry;
      for (const k of ["first_name", "last_name", "phone", "email", "insurer"] as const) next[k] = String(next[k] ?? "").trim();
      next.note = String(next.note ?? "").replace(/\r\n/g, "\n").trimEnd();
      if (!next.first_name && !next.last_name) invalid("Vorname oder Nachname wird gebraucht.");
      if ([...next.first_name].length > 100 || [...next.last_name].length > 100) invalid("Name: höchstens 100 Zeichen.");
      if (next.email && !/^[^\s@]+@[^\s@]+\.[^\s@]+$/.test(next.email)) invalid("E-Mail: bitte eine gültige E-Mail-Adresse eingeben.");
      if ([...next.note].length > 5000) invalid("Notiz: höchstens 5000 Zeichen.");
      s.t.waitlist_entry.set(next.id, next); changed();
      return clone(next);
    }
    case "client_group": {
      for (const k of ["created_at", "member_names", "kind_label"]) delete f[k];
      const cur = id ? s.t.client_group.get(id) ?? fail("not_found", "Diese Gruppe gibt es nicht (mehr).") : null;
      const next: ClientGroup = {
        id: cur?.id ?? uuid7(), name: "", kind: "paar", member_ids: [], note: "",
        created_at: cur?.created_at ?? nowIso(), ...cur, ...f,
      } as ClientGroup;
      next.name = String(next.name ?? "").trim();
      next.kind = String(next.kind ?? "").trim() as ClientGroupKind;
      next.note = String(next.note ?? "").replace(/\r\n/g, "\n").trimEnd();
      if (!next.name) invalid("Der Name der Gruppe fehlt.");
      if ([...next.name].length > 150) invalid("Name: höchstens 150 Zeichen.");
      if (!["paar", "familie", "gruppe"].includes(next.kind)) invalid("Art: Paar, Familie oder Gruppe.");
      if ([...next.note].length > 5000) invalid("Notiz: höchstens 5000 Zeichen.");
      const unique: Id[] = [];
      for (const cid of (Array.isArray(next.member_ids) ? next.member_ids : [])) {
        const clean = String(cid).trim();
        if (!clean || unique.includes(clean)) continue;
        if (!s.t.client.has(clean)) invalid("Ein gewähltes Mitglied gibt es nicht (mehr).");
        unique.push(clean);
      }
      next.member_ids = unique;
      s.t.client_group.set(next.id, next); changed();
      return outGroup(next);
    }
    case "client_field": {
      const cur = id ? s.t.client_field.get(id) ?? fail("not_found", "Dieses Feld gibt es nicht (mehr).") : null;
      const next: ClientField = { id: cur?.id ?? uuid7(), label: "", multiline: false, position: s.t.client_field.size + 1, ...cur, ...f } as ClientField;
      next.label = String(next.label ?? "").trim();
      next.multiline = !!next.multiline;
      if (!next.label) invalid("Die Bezeichnung des Feldes fehlt.");
      if ([...next.label].length > 100) invalid("Bezeichnung: höchstens 100 Zeichen.");
      s.t.client_field.set(next.id, next); changed();
      return clone(next);
    }
    case "client_event": {
      for (const k of ["created_at", "kind_label"]) delete f[k];
      const cur = id ? s.t.client_event.get(id) ?? fail("not_found", "Dieser Eintrag ist nicht (mehr) vorhanden.") : null;
      const next: ClientEvent = {
        id: cur?.id ?? uuid7(), client_id: "", date: today(), kind: "notiz", title: "", note: "",
        created_at: cur?.created_at ?? nowIso(), ...cur, ...f,
      } as ClientEvent;
      if (cur && next.client_id !== cur.client_id) invalid("Der Eintrag gehört zu einer anderen Person und lässt sich nicht verschieben.");
      if (!s.t.client.has(next.client_id)) invalid("Bitte eine Klientin / einen Klienten wählen.");
      next.date = String(next.date ?? "").trim();
      next.kind = String(next.kind ?? "").trim() as ClientEventKind;
      next.title = String(next.title ?? "").trim();
      next.note = String(next.note ?? "").replace(/\r\n/g, "\n").trimEnd();
      if (!isDate(next.date)) invalid("Datum: bitte ein gültiges Datum eingeben.");
      if (!["notiz", "telefonat", "mail", "sonstiges"].includes(next.kind)) invalid("Art: Notiz, Telefonat, E-Mail oder Sonstiges.");
      if (!next.title) invalid("Der Titel fehlt.");
      if ([...next.title].length > 200) invalid("Titel: höchstens 200 Zeichen.");
      if ([...next.note].length > 10000) invalid("Notiz: höchstens 10000 Zeichen.");
      s.t.client_event.set(next.id, next); changed();
      return outEvent(next);
    }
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
      if (!s.t.client.has(id)) fail("not_found", "Diese Person gibt es nicht (mehr).");
      const n = [...s.t.invoice.values()].filter((i) => i.client_id === id).length;
      if (n) fail("has_invoices", `Zu dieser Person gibt es ${n === 1 ? "eine Rechnung" : `${n} Rechnungen`}: Sie lässt sich wegen der Aufbewahrungspflicht nicht löschen. Stattdessen als abgeschlossen markieren (Häkchen „Abgeschlossen“ beim Bearbeiten).`);
      const reps = [...s.t.report.values()].filter((r) => r.client_id === id);
      if (reps.some((r) => !!r.finalized_at)) fail("has_reports", "Zu dieser Person gibt es abgeschlossene Dokumente: Sie lässt sich nicht löschen. Stattdessen als abgeschlossen markieren (Häkchen „Abgeschlossen“ beim Bearbeiten).");
      for (const r of reps) s.t.report.delete(r.id);
      for (const x of [...s.t.session.values()]) if (x.client_id === id) s.t.session.delete(x.id);
      for (const ap of [...s.t.appointment.values()]) if (ap.client_id === id) s.t.appointment.delete(ap.id);
      for (const m of [s.t.status_finding, s.t.test_result, s.t.insurance_application, s.t.approved_quota, s.t.client_event] as Map<Id, { client_id: Id }>[]) {
        for (const [k, v] of [...m.entries()]) if (v.client_id === id) m.delete(k);
      }
      for (const g of s.t.client_group.values()) g.member_ids = g.member_ids.filter((m) => m !== id);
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
    case "reminder": {
      const rem = s.t.reminder.get(id) ?? fail("not_found", "Diese Mahnung gibt es nicht (mehr).");
      if (rem.sent_at) fail("already_sent", "Eine verschickte Mahnung lässt sich nicht löschen.");
      s.t.reminder.delete(id);
      break;
    }
    case "booking_category": {
      const cat = s.t.booking_category.get(id) ?? fail("not_found", "Diese Kategorie gibt es nicht (mehr).");
      const inUse = [...s.t.booking.values()].some((b) => b.category_id === id) || [...s.t.recurring_booking.values()].some((r) => r.category_id === id);
      if (inUse) fail("in_use", `„${cat.name}“ wird noch von Buchungen oder Daueraufträgen verwendet und kann nicht gelöscht werden.`);
      s.t.booking_category.delete(id);
      break;
    }
    case "booking": {
      const b = s.t.booking.get(id) ?? fail("not_found", "Diese Buchung gibt es nicht (mehr).");
      if (b.recurring_id && b.due_on) s.deletedRecurringKeys.add(`${b.recurring_id}:${b.due_on}`);
      s.t.booking.delete(id);
      break;
    }
    case "recurring_booking":
      if (!s.t.recurring_booking.delete(id)) fail("not_found", "Dieser Dauerauftrag gibt es nicht (mehr).");
      break;
    case "mileage_rate":
      if (!s.t.mileage_rate.delete(id)) fail("not_found", "Diesen Kilometergeld-Satz gibt es nicht (mehr).");
      break;
    case "trip":
      if (!s.t.trip.delete(id)) fail("not_found", "Diese Fahrt gibt es nicht (mehr).");
      break;
    case "report_template":
      if (!s.t.report_template.delete(id)) fail("not_found", "Diese Berichtsvorlage gibt es nicht (mehr).");
      break;
    case "report": {
      const r = s.t.report.get(id) ?? fail("not_found", "Dieses Dokument gibt es nicht (mehr).");
      if (r.finalized_at) fail("finalized", "Ein abgeschlossenes Dokument kann nicht gelöscht werden.");
      s.t.report.delete(id);
      break;
    }
    case "status_category":
      if (!s.t.status_category.delete(id)) fail("not_found", "Diese Befundkategorie gibt es nicht (mehr).");
      break;
    case "status_finding":
      if (!s.t.status_finding.delete(id)) fail("not_found", "Dieser Status psychicus ist nicht (mehr) vorhanden.");
      break;
    case "test_catalog_entry":
      if (!s.t.test_catalog_entry.delete(id)) fail("not_found", "Dieses Testverfahren gibt es nicht (mehr).");
      break;
    case "test_result":
      if (!s.t.test_result.delete(id)) fail("not_found", "Dieses Testergebnis gibt es nicht (mehr).");
      break;
    case "insurance_application": {
      if (!s.t.insurance_application.has(id)) fail("not_found", "Dieser Kassenantrag ist nicht (mehr) vorhanden.");
      for (const q of [...s.t.approved_quota.values()]) if (q.application_id === id) s.t.approved_quota.delete(q.id);
      s.t.insurance_application.delete(id);
      break;
    }
    case "approved_quota":
      if (!s.t.approved_quota.delete(id)) fail("not_found", "Dieses Kontingent gibt es nicht (mehr).");
      break;
    case "insurer_form":
      if (!s.t.insurer_form.delete(id)) fail("not_found", "Dieses Formular gibt es nicht (mehr).");
      break;
    case "waitlist_entry":
      if (!s.t.waitlist_entry.delete(id)) fail("not_found", "Dieser Wartelisteneintrag ist nicht (mehr) vorhanden.");
      break;
    case "client_group":
      if (!s.t.client_group.delete(id)) fail("not_found", "Diese Gruppe gibt es nicht (mehr).");
      break;
    case "client_field":
      if (!s.t.client_field.delete(id)) fail("not_found", "Dieses Feld gibt es nicht (mehr).");
      break;
    case "client_event":
      if (!s.t.client_event.delete(id)) fail("not_found", "Dieser Eintrag ist nicht (mehr) vorhanden.");
      break;
    case "mail_template": {
      const m = s.t.mail_template.get(id) ?? fail("not_found", "Diese Vorlage gibt es nicht (mehr).");
      const kind = templateKindOf(m);
      if (kind === "invoice" && [...s.t.mail_template.values()].filter((x) => templateKindOf(x) === "invoice").length <= 1) {
        invalid("Mindestens eine Rechnungsvorlage wird gebraucht.");
      }
      s.t.mail_template.delete(id);
      for (const c of s.t.client.values()) if (c.mail_template_id === id) c.mail_template_id = null;
      if (m.is_default) {
        const nextSame = [...s.t.mail_template.values()].find((x) => templateKindOf(x) === kind);
        if (nextSame) nextSame.is_default = true;
      }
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
  s.t.appointment.clear();
  s.t.meet_room.clear();
  s.t.reminder.clear();
  s.t.booking.clear();
  s.t.recurring_booking.clear();
  s.deletedRecurringKeys.clear();
  s.t.trip.clear();
  s.t.report.clear();
  s.t.status_finding.clear();
  s.t.test_result.clear();
  s.t.insurance_application.clear();
  s.t.approved_quota.clear();
  s.t.waitlist_entry.clear();
  s.t.client_group.clear();
  s.t.client_event.clear();
  const mail_log = s.t.mail_log.size;
  s.t.mail_log.clear();
  if (resetSettings) {
    // What a new practice gets: seed a throwaway state and take over its settings, the name kept.
    const saved = s;
    s = freshState();
    seed(p.name);
    const fresh = s;
    s = saved;
    for (const k of ["session_field", "session_kind", "session_duration", "mail_template", "booking_category", "mileage_rate", "report_template", "status_category", "test_catalog_entry"] as const) {
      (s.t as Record<string, unknown>)[k] = fresh.t[k];
    }
    s.t.insurer_form.clear();
    s.t.client_field.clear();
    s.practice = {
      ...fresh.practice!, id: p.id, name: p.name, letterhead: p.name, sender_name: p.name, registration_note: "", therapy_method: "",
      account_holder: "", iban: "", bic: "", default_fee: "0.00", sender_email: "", smtp_host: "", smtp_user: "", address: "",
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
      return clone([...s.t.mail_template.values()].sort((x, y) =>
        (TEMPLATE_KIND_ORDER[templateKindOf(x)] ?? 9) - (TEMPLATE_KIND_ORDER[templateKindOf(y)] ?? 9)
        || Number(y.is_default) - Number(x.is_default)
        || x.name.localeCompare(y.name, "de")));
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
    case "reminder":
      return [...s.t.reminder.values()]
        .filter((r) => !a.client_id || r.client_id === a.client_id)
        .sort((x, y) => y.date.localeCompare(x.date) || y.level - x.level || y.id.localeCompare(x.id))
        .map(outReminder);
    case "booking_category": return clone(sorted(s.t.booking_category));
    case "booking":
      return [...s.t.booking.values()].sort((x, y) => y.date.localeCompare(x.date) || y.id.localeCompare(x.id)).map(outBooking);
    case "recurring_booking":
      return [...s.t.recurring_booking.values()].sort((x, y) => x.text.localeCompare(y.text, "de") || x.id.localeCompare(y.id)).map(outRecurring);
    case "mileage_rate":
      return clone([...s.t.mileage_rate.values()].sort((x, y) => y.valid_from.localeCompare(x.valid_from) || x.id.localeCompare(y.id)));
    case "trip":
      return [...s.t.trip.values()].sort((x, y) => y.date.localeCompare(x.date) || y.id.localeCompare(x.id)).map(outTrip);
    case "report_template": return sorted(s.t.report_template).map(outReportTemplate);
    case "report":
      return [...s.t.report.values()]
        .filter((r) => !a.client_id || r.client_id === a.client_id)
        .sort((x, y) => y.date.localeCompare(x.date) || y.created_at.localeCompare(x.created_at) || y.id.localeCompare(x.id))
        .map(outReport);
    case "status_category": return clone(sorted(s.t.status_category));
    case "status_finding":
      return clone([...s.t.status_finding.values()]
        .filter((r) => !a.client_id || r.client_id === a.client_id)
        .sort((x, y) => y.date.localeCompare(x.date) || y.created_at.localeCompare(x.created_at) || y.id.localeCompare(x.id)));
    case "test_catalog_entry": return clone(sorted(s.t.test_catalog_entry));
    case "test_result":
      return clone([...s.t.test_result.values()]
        .filter((r) => !a.client_id || r.client_id === a.client_id)
        .sort((x, y) => y.date.localeCompare(x.date) || y.created_at.localeCompare(x.created_at) || y.id.localeCompare(x.id)));
    case "insurance_application":
      return [...s.t.insurance_application.values()]
        .filter((r) => !a.client_id || r.client_id === a.client_id)
        .sort((x, y) => y.created_at.localeCompare(x.created_at) || y.id.localeCompare(x.id))
        .map(outApplication);
    case "approved_quota":
      return clone([...s.t.approved_quota.values()]
        .filter((r) => !a.client_id || r.client_id === a.client_id)
        .sort((x, y) => x.approved_on.localeCompare(y.approved_on) || x.id.localeCompare(y.id)));
    case "insurer_form":
      return clone([...s.t.insurer_form.values()].sort((x, y) => x.title.localeCompare(y.title, "de") || x.id.localeCompare(y.id)));
    case "waitlist_entry":
      return clone([...s.t.waitlist_entry.values()].sort((x, y) => x.priority - y.priority || x.created_at.localeCompare(y.created_at) || x.id.localeCompare(y.id)));
    case "client_group":
      return [...s.t.client_group.values()].sort((x, y) => x.name.localeCompare(y.name, "de") || x.id.localeCompare(y.id)).map(outGroup);
    case "client_field": return clone(sorted(s.t.client_field));
    case "client_event":
      return [...s.t.client_event.values()]
        .filter((r) => !a.client_id || r.client_id === a.client_id)
        .sort((x, y) => y.date.localeCompare(x.date) || y.created_at.localeCompare(x.created_at) || y.id.localeCompare(x.id))
        .map(outEvent);
  }
}

function outAppointment(a: Appointment): Appointment {
  const c = a.client_id ? s.t.client.get(a.client_id) : undefined;
  const g = a.group_id ? s.t.client_group.get(a.group_id) : undefined;
  const parseM = (hhmm: string) => { const [h, m] = hhmm.split(":").map(Number); return (h || 0) * 60 + (m || 0); };
  const st = parseM(a.start_time), en = st + a.minutes;
  const end_time = `${String(Math.floor((en % 1440) / 60)).padStart(2, "0")}:${String(en % 60).padStart(2, "0")}`;
  const client_name = c ? `${c.last_name} ${c.first_name}`.trim() : "";
  const client_kuerzel = c ? shortOf(c) : "";
  const group_id = g?.id ?? null;
  const group_name = g?.name ?? null;
  const label = client_name ? (a.title ? `${client_name} – ${a.title}` : client_name)
    : group_name ? (a.title ? `${group_name} – ${a.title}` : group_name)
    : (a.title || "Termin");
  const place = a.location === "online" ? (a.location_text || "Online (Videotermin)") : a.location === "other" ? a.location_text : (a.location_text || "Praxis");
  const inactive = (st: string) => st === "cancelled" || st === "no_show";
  const overlaps = inactive(a.status) ? [] : [...s.t.appointment.values()]
    .filter((o) => o.id !== a.id && !inactive(o.status) && o.date === a.date && parseM(o.start_time) < en && parseM(o.start_time) + o.minutes > st)
    .map((o) => o.id);
  const sess = [...s.t.session.values()].find((x) => x.appointment_id === a.id || (a.client_id && x.client_id === a.client_id && x.date === a.date));
  return { ...clone(a), group_id, group_name, end_time, client_name, client_kuerzel, label, place, overlaps, session_id: sess?.id ?? null };
}

function getRecord(type: RecordType, id?: Id): unknown {
  if (type === "practice") return outPractice();
  const missing = () => fail("not_found", "Dieser Eintrag ist nicht (mehr) vorhanden.");
  if (!id) return missing();
  switch (type) {
    case "client": return outClient(s.t.client.get(id) ?? missing());
    case "session": return outSession(s.t.session.get(id) ?? missing());
    case "invoice": return outInvoice(s.t.invoice.get(id) ?? missing());
    case "reminder": return outReminder(s.t.reminder.get(id) ?? missing());
    case "supervision": return outSupervision(s.t.supervision.get(id) ?? missing());
    case "appointment": return outAppointment(s.t.appointment.get(id) ?? missing());
    case "booking": return outBooking(s.t.booking.get(id) ?? missing());
    case "recurring_booking": return outRecurring(s.t.recurring_booking.get(id) ?? missing());
    case "trip": return outTrip(s.t.trip.get(id) ?? missing());
    case "report_template": return outReportTemplate(s.t.report_template.get(id) ?? missing());
    case "report": return outReport(s.t.report.get(id) ?? missing());
    case "insurance_application": return outApplication(s.t.insurance_application.get(id) ?? missing());
    case "client_group": return outGroup(s.t.client_group.get(id) ?? missing());
    case "client_event": return outEvent(s.t.client_event.get(id) ?? missing());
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
  if (!(c.client_info ?? "").trim()) invalid("Bei dieser Person stehen noch keine Informationen (Bearbeiten → Informationen).");
  if (needEmail && !c.email) fail("no_email", "Bei dieser Person ist keine E-Mail-Adresse eingetragen.");
  if (!c.invoice_password) invalid("Bei dieser Person fehlt das Passwort für Rechnungen.");
}

function infoSubject(): string {
  const p = practice();
  const sender = (p.sender_name || p.name).trim();
  return sender ? `Informationen von ${sender}` : "Informationen";
}

function infoPdf(c: Client): string {
  const text = (c.client_info ?? "").trim();
  if (!text) invalid("Bei dieser Person stehen noch keine Informationen (Bearbeiten → Informationen).");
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
  if (!c.email) fail("no_email", "Bei dieser Person ist keine E-Mail-Adresse eingetragen.");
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

const OPEN = new Set(["open_website", "open_support", "open_release_notes", "update_check", "update_install", "update_status", "update_channel", "update_channel_set", "app_state", "setup_begin", "setup_info", "setup_recovery_sheet", "pairing_cancel", "setup_confirm", "setup_cancel", "unlock", "lock",
  "passphrase_strength", "pairing_join", "pairing_state", "recover", "backup_restore", "recovery_key_check", "disk_check"]);

function filterIcsAppointments(a: { id?: Id; from?: string; to?: string }): Appointment[] {
  if (a.id) {
    const ap = s.t.appointment.get(a.id) ?? fail("not_found", "Dieser Termin ist nicht (mehr) vorhanden.");
    return [outAppointment(ap)];
  }
  return (listRecords({ type: "appointment" }) as Appointment[]).filter((x) => {
    if (x.status === "cancelled") return false;
    if (a.from && x.date < a.from) return false;
    if (a.to && x.date > a.to) return false;
    return true;
  });
}

function alreadyReminded(clientId: Id, date: string, startTime: string): boolean {
  const needle = `${formatDate(date)} um ${startTime} Uhr`;
  for (const l of s.t.mail_log.values()) {
    if (l.ok && l.client_id === clientId && (l.kind === "remind" || l.kind === "invite") && l.subject.includes(needle)) return true;
  }
  return false;
}

function dueReminders() {
  const tmr = addDays(today(), 1);
  return (listRecords({ type: "appointment" }) as Appointment[])
    .filter((x) => x.date === tmr && x.status === "planned" && x.client_id && s.t.client.get(x.client_id)?.email && !alreadyReminded(x.client_id, x.date, x.start_time))
    .map((x) => ({ id: x.id, client_id: x.client_id!, client_name: x.client_name ?? "", email: s.t.client.get(x.client_id!)!.email, date: x.date, start_time: x.start_time, minutes: x.minutes }));
}

function sendAppointmentMail(a: { id?: Id; kind?: string; subject?: string; body?: string; mode?: string }): { to: string } {
  const ap = outAppointment(s.t.appointment.get(a.id ?? "") ?? fail("not_found", "Termin nicht gefunden."));
  const c = (ap.client_id ? s.t.client.get(ap.client_id) : undefined) ?? fail("invalid", "Dieser Termin ist keiner Person zugeordnet.");
  const kind = (a.kind || "invite") as "invite" | "remind" | "cancel";
  if (!["invite", "remind", "cancel"].includes(kind)) invalid("Unbekannte E-Mail-Art (invite, remind oder cancel).");
  const viaProgram = a.mode === "program";
  if (!viaProgram && !c.email) fail("no_email", "Bei dieser Person ist keine E-Mail-Adresse eingetragen.");
  if (!viaProgram) smtpReady();
  const defSubject = `${kind === "cancel" ? "Terminabsage" : kind === "remind" ? "Terminerinnerung" : "Terminbestätigung"}: ${formatDate(ap.date)} um ${ap.start_time} Uhr`;
  const subject = typeof a.subject === "string" && a.subject.trim() ? a.subject.trim() : defSubject;
  if (!viaProgram && c.email.toLowerCase().includes("fehler")) {
    const error = "Der Mailserver hat die Verbindung abgelehnt (Demo: Adresse enthält „fehler“).";
    addLog({ client_id: c.id, invoice_id: null, recipient: c.email, kind, subject, ok: false, error });
    fail("smtp_failed", `Die E-Mail wurde nicht verschickt: ${error}`);
  }
  addLog({ client_id: c.id, invoice_id: null, recipient: c.email, kind, subject, ok: true, error: "", via: viaProgram ? "program" : "" });
  changed();
  return { to: c.email };
}

// ---------- Stage 2A & 2B command helpers ----------

function resolveYear(y?: unknown): number {
  const year = y === undefined || y === null || y === "" ? Number(today().slice(0, 4)) : Number(y);
  if (!Number.isInteger(year) || year < 1900 || year > 3000) invalid("Ungültiges Jahr.");
  return year;
}

function invoiceIncomeEntries(yearFilter?: number): { day: string; inv: Stored<Invoice> }[] {
  const out: { day: string; inv: Stored<Invoice> }[] = [];
  for (const inv of s.t.invoice.values()) {
    if (!inv.finalized_at) continue;
    if (inv.cancels_id) {
      const orig = s.t.invoice.get(inv.cancels_id);
      if (!orig || !(orig.payment_method !== "U" || orig.paid_on)) continue;
      if (yearFilter === undefined || Number(inv.date.slice(0, 4)) === yearFilter) out.push({ day: inv.date, inv });
    } else {
      const day = inv.payment_method !== "U" ? inv.date : inv.paid_on;
      if (!day) continue;
      if (yearFilter === undefined || Number(day.slice(0, 4)) === yearFilter) out.push({ day, inv });
    }
  }
  return out.sort((a, b) => a.day.localeCompare(b.day) || (a.inv.number ?? 0) - (b.inv.number ?? 0));
}

function addRateAcc(map: Map<number, { rate: number; count: number; net: number; vat: number; gross: number }>, grossCents: number, rate: number): void {
  const [net, vat] = splitVat(grossCents, rate);
  const cur = map.get(rate) ?? { rate, count: 0, net: 0, vat: 0, gross: 0 };
  cur.count += 1; cur.net += net; cur.vat += vat; cur.gross += grossCents;
  map.set(rate, cur);
}

function rateRowsOut(map: Map<number, { rate: number; count: number; net: number; vat: number; gross: number }>): FinanceRateRow[] {
  return [...map.values()].sort((a, b) => a.rate - b.rate).map((r) => ({
    rate: r.rate, count: r.count, net: centsToMoney(r.net), vat: centsToMoney(r.vat), gross: centsToMoney(r.gross),
  }));
}

function buildFinanceSummary(year: number): FinanceSummary {
  const months = Array.from({ length: 12 }, (_, i) => ({ month: i + 1, invoices: 0, extra: 0, expenses: 0 }));
  let totInv = 0, totExtra = 0, totExp = 0;
  const incRates = new Map<number, { rate: number; count: number; net: number; vat: number; gross: number }>();
  const expRates = new Map<number, { rate: number; count: number; net: number; vat: number; gross: number }>();

  for (const e of invoiceIncomeEntries(year)) {
    const cents = centsOf(e.inv.amount);
    const m = Number(e.day.slice(5, 7));
    if (m >= 1 && m <= 12) months[m - 1].invoices += cents;
    totInv += cents;
    addRateAcc(incRates, cents, e.inv.vat_rate ?? 0);
  }
  for (const b of s.t.booking.values()) {
    if (Number(b.date.slice(0, 4)) !== year) continue;
    const cents = centsOf(b.amount);
    const m = Number(b.date.slice(5, 7));
    if (b.kind === "E") {
      if (m >= 1 && m <= 12) months[m - 1].extra += cents;
      totExtra += cents;
      addRateAcc(incRates, cents, b.vat_rate ?? 0);
    } else {
      if (m >= 1 && m <= 12) months[m - 1].expenses += cents;
      totExp += cents;
      addRateAcc(expRates, cents, b.vat_rate ?? 0);
    }
  }
  let tripCount = 0, kmTenths = 0, kmMoneyCents = 0, perDiemCents = 0;
  for (const tr of s.t.trip.values()) {
    if (Number(tr.date.slice(0, 4)) !== year) continue;
    tripCount++;
    kmTenths += tr.km;
    kmMoneyCents += centsOf(kmMoney(tr.km, kmRateFor(tr.date)));
    perDiemCents += centsOf(tr.per_diem);
  }
  const years = new Set<number>([year]);
  for (const e of invoiceIncomeEntries()) years.add(Number(e.day.slice(0, 4)));
  for (const b of s.t.booking.values()) years.add(Number(b.date.slice(0, 4)));
  for (const tr of s.t.trip.values()) years.add(Number(tr.date.slice(0, 4)));

  const totInc = totInv + totExtra;
  const totRes = totInc - totExp;
  const monthsOut: FinanceMonth[] = months.map((m) => ({
    month: m.month,
    invoices: centsToMoney(m.invoices),
    extra: centsToMoney(m.extra),
    income: centsToMoney(m.invoices + m.extra),
    expenses: centsToMoney(m.expenses),
    result: centsToMoney(m.invoices + m.extra - m.expenses),
  }));
  const totalOut: FinanceTotals = {
    invoices: centsToMoney(totInv), extra: centsToMoney(totExtra), income: centsToMoney(totInc),
    expenses: centsToMoney(totExp), result: centsToMoney(totRes),
  };
  return {
    year,
    months: monthsOut,
    total: totalOut,
    trips: {
      count: tripCount,
      km_tenths: kmTenths,
      km_money: centsToMoney(kmMoneyCents),
      per_diem: centsToMoney(perDiemCents),
      after_trips: centsToMoney(totRes - kmMoneyCents - perDiemCents),
      over_limit: kmTenths > 300_000,
    },
    income_rates: rateRowsOut(incRates),
    expense_rates: rateRowsOut(expRates),
    years: [...years].sort((a, b) => b - a),
  };
}

function buildFinanceVat(year: number, byPayment: boolean): FinanceVat {
  type RMap = Map<number, { rate: number; count: number; net: number; vat: number; gross: number }>;
  const qInc: RMap[] = [new Map(), new Map(), new Map(), new Map()];
  const qExp: RMap[] = [new Map(), new Map(), new Map(), new Map()];
  const yInc: RMap = new Map();
  const yExp: RMap = new Map();

  if (byPayment) {
    for (const e of invoiceIncomeEntries(year)) {
      const q = Math.floor((Number(e.day.slice(5, 7)) - 1) / 3);
      const cents = centsOf(e.inv.amount);
      if (q >= 0 && q < 4) addRateAcc(qInc[q], cents, e.inv.vat_rate ?? 0);
      addRateAcc(yInc, cents, e.inv.vat_rate ?? 0);
    }
  } else {
    for (const inv of s.t.invoice.values()) {
      if (!inv.finalized_at || Number(inv.date.slice(0, 4)) !== year) continue;
      const q = Math.floor((Number(inv.date.slice(5, 7)) - 1) / 3);
      const cents = centsOf(inv.amount);
      if (q >= 0 && q < 4) addRateAcc(qInc[q], cents, inv.vat_rate ?? 0);
      addRateAcc(yInc, cents, inv.vat_rate ?? 0);
    }
  }
  for (const b of s.t.booking.values()) {
    if (Number(b.date.slice(0, 4)) !== year) continue;
    const q = Math.floor((Number(b.date.slice(5, 7)) - 1) / 3);
    const cents = centsOf(b.amount);
    if (b.kind === "E") {
      if (q >= 0 && q < 4) addRateAcc(qInc[q], cents, b.vat_rate ?? 0);
      addRateAcc(yInc, cents, b.vat_rate ?? 0);
    } else {
      if (q >= 0 && q < 4) addRateAcc(qExp[q], cents, b.vat_rate ?? 0);
      addRateAcc(yExp, cents, b.vat_rate ?? 0);
    }
  }
  const sums = (m: RMap) => {
    let n = 0, v = 0, g = 0;
    for (const r of m.values()) { n += r.net; v += r.vat; g += r.gross; }
    return [n, v, g] as const;
  };
  const quarters: FinanceVatQuarter[] = [0, 1, 2, 3].map((q) => {
    const [ns, vs, gs] = sums(qInc[q]);
    const [en, ev, eg] = sums(qExp[q]);
    return {
      quarter: q + 1,
      rates: rateRowsOut(qInc[q]), net_sum: centsToMoney(ns), vat_sum: centsToMoney(vs), gross_sum: centsToMoney(gs),
      expense_rates: rateRowsOut(qExp[q]), expense_net_sum: centsToMoney(en), expense_vat_sum: centsToMoney(ev), expense_gross_sum: centsToMoney(eg),
      payable_vat: centsToMoney(vs - ev),
    };
  });
  const [ns, vs, gs] = sums(yInc);
  const [en, ev, eg] = sums(yExp);
  return {
    year, by_payment: byPayment, quarters,
    rates: rateRowsOut(yInc), net_sum: centsToMoney(ns), vat_sum: centsToMoney(vs), gross_sum: centsToMoney(gs),
    expense_rates: rateRowsOut(yExp), expense_net_sum: centsToMoney(en), expense_vat_sum: centsToMoney(ev), expense_gross_sum: centsToMoney(eg),
    payable_vat: centsToMoney(vs - ev),
  };
}

function buildBankPreview(text: string, textCol?: number, amountCol?: number, dateCol?: number, partnerCol?: number): BankPreview {
  const n = (h: string) => h.toLowerCase().normalize("NFD").replace(/[^a-z0-9]/g, "");
  const PARTNER = ["partner", "partnername", "empfanger", "empfaenger", "auftraggeber", "gegenkonto", "name", "begunstigter", "beguenstigter", "zahlungsempfanger", "zahlungsempfaenger", "sender"];
  const lines = text.replace(/^\uFEFF/, "").split(/\r?\n/).map((l, i) => ({ line: i + 1, raw: l })).filter((l) => l.raw.trim());
  if (!lines.length) {
    return { header: [], text_column: -1, amount_column: -1, date_column: -1, partner_column: -1, rows: [], problems: ["Keine Zeilen gefunden: bitte Zeilen aus dem Bankexport einfügen."], ok: 0, importable: 0, truncated: false };
  }
  const first = lines[0].raw;
  const isKnown = (cells: string[]) => cells.some((c) => [...PAY_REF, ...PAY_AMOUNT, ...PAY_DATE, ...PARTNER].includes(n(c)));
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
  const idx = (v: number | undefined) => (v === undefined ? undefined : v < 0 || v >= width ? -1 : v);
  const find = (al: string[]) => header.findIndex((h) => al.includes(n(h)));
  const amountOf = (v: string): number | null => {
    const t = v.trim(); const neg = t.startsWith("-"); const m = t.replace(/^[+-]/, "").replace(/EUR|€|\s/g, "");
    const normalized = m.includes(",") ? m.replace(/\./g, "").replace(",", ".") : m;
    if (!/^\d+(\.\d{1,2})?$/.test(normalized)) return null;
    return Math.round(Number(normalized) * 100) * (neg ? -1 : 1);
  };
  const likeAmount = (v: string) => amountOf(v) !== null && /[.,]/.test(v) && v.trim().length > 3;
  let tc = idx(textCol) ?? (width === 1 ? 0 : find(PAY_REF));
  if (tc < 0 && idx(textCol) === undefined) tc = [...Array(width).keys()].sort((a, b) => rows.reduce((s, r) => s + r.cells[b].length, 0) - rows.reduce((s, r) => s + r.cells[a].length, 0))[0] ?? -1;
  const pcRaw = idx(partnerCol) ?? find(PARTNER);
  const pc = pcRaw === tc ? -1 : pcRaw;
  const used = (c: number) => c === tc || c === pc;
  const guess = (al: string[], ok: (v: string) => boolean, skip: number): number => {
    const f = find(al);
    if (f >= 0 && !used(f) && f !== skip) return f;
    if (hasHeader && f >= 0) return -1;
    return [...Array(width).keys()].find((c) => {
      const cells = rows.map((r) => r.cells[c]).filter(Boolean);
      return !used(c) && c !== skip && cells.length > 0 && cells.every(ok);
    }) ?? -1;
  };
  const ac = idx(amountCol) ?? guess(PAY_AMOUNT, likeAmount, -2);
  const dc = idx(dateCol) ?? guess(PAY_DATE, (v) => parseDateLoose(v) !== "", ac);

  const invoiceNumbers = new Set<number>();
  for (const i of s.t.invoice.values()) if (i.number) invoiceNumbers.add(i.number);
  const existing = new Set<string>();
  const history: [string, Id][] = [];
  for (const b of s.t.booking.values()) {
    existing.add(`${b.date}|${centsOf(b.amount)}|${importNorm(b.text)}`);
    if (b.category_id) history.push([importNorm(b.text), b.category_id]);
  }
  const suggestCat = (txt: string): Id | null => {
    const needle = importNorm(txt);
    if (!needle) return null;
    let best: [number, Id] | null = null;
    for (const [past, cat] of history) {
      if (past.length < 4) continue;
      if (needle === past || needle.includes(past) || past.includes(needle)) {
        const score = Math.min(past.length, needle.length);
        if (!best || score > best[0]) best = [score, cat];
      }
    }
    return best ? best[1] : null;
  };

  const now = today();
  const seenPaste = new Set<string>();
  const outRows: BankPreviewRow[] = rows.map((r) => {
    const rawText = tc >= 0 ? r.cells[tc].trim() : "";
    const partner = pc >= 0 ? r.cells[pc].trim() : "";
    const combined = !partner ? rawText : !rawText ? partner : importNorm(rawText).includes(importNorm(partner)) ? rawText : `${partner}: ${rawText}`;
    const txt = [...combined].slice(0, 300).join("");
    const date = (dc >= 0 ? parseDateLoose(r.cells[dc]) : "") || now;
    const signed = ac >= 0 ? amountOf(r.cells[ac]) : null;
    let kind: "A" | "E" = "A", absCents = 0, importable = false, checked = false, message = "";
    let invoiceMatch: number | null = null;
    if (signed !== null && signed < 0) {
      kind = "A"; absCents = -signed; importable = !!txt.trim(); checked = importable;
    } else if (signed !== null && signed > 0) {
      kind = "E"; absCents = signed; importable = !!txt.trim(); checked = false;
      const runs = (txt.match(/\d+/g) ?? []).filter((x) => x.length <= 12).map(Number);
      invoiceMatch = runs.find((x) => invoiceNumbers.has(x)) ?? null;
      message = invoiceMatch ? `Passt zu Rechnung ${invoiceMatch} (über Zahlungsimport verbuchen, nicht doppelt).` : "Gutschrift / Einnahme (bei Bedarf anhaken).";
    } else {
      message = "Kein gültiger Betrag gefunden.";
    }
    const key = `${date}|${absCents}|${importNorm(txt)}`;
    const duplicate = importable && (existing.has(key) || seenPaste.has(key));
    if (importable) seenPaste.add(key);
    if (duplicate) { checked = false; message = "Mögliches Duplikat: Buchung mit Datum, Betrag und Text existiert bereits."; }
    return {
      line: r.line, date, text: txt, kind, amount: centsToMoney(absCents), signed_amount: signed ?? 0,
      category_id: suggestCat(txt), invoice_match: invoiceMatch, duplicate, importable, checked, message,
    };
  });
  return {
    header, text_column: tc, amount_column: ac, date_column: dc, partner_column: pc, rows: outRows,
    problems: rows.length ? [] : ["Keine Zeilen gefunden: bitte Zeilen aus dem Bankexport einfügen."],
    ok: outRows.filter((r) => r.checked).length, importable: outRows.filter((r) => r.importable).length, truncated: false,
  };
}

function buildStatement(a: { client_id: Id; from?: string | null; to?: string | null; all_sessions?: boolean; insurer?: boolean; diagnosis_titles?: Record<string, string> }): { pdf: string; filename: string; count: number } {
  const from = a.from?.trim() || "";
  const to = a.to?.trim() || "";
  if (from && !isDate(from)) invalid("Von-Datum: bitte ein gültiges Datum eingeben.");
  if (to && !isDate(to)) invalid("Bis-Datum: bitte ein gültiges Datum eingeben.");
  if (from && to && from > to) invalid("Der Zeitraum ist ungültig: „Von“ liegt nach „Bis“.");
  const c = s.t.client.get(a.client_id) ?? fail("not_found", "Diese Person gibt es nicht (mehr).");
  const sessions = [...s.t.session.values()]
    .filter((x) => x.client_id === c.id && (!from || x.date >= from) && (!to || x.date <= to) && (a.all_sessions || sessionCounts(x)))
    .sort((x, y) => x.date.localeCompare(y.date) || x.created_at.localeCompare(y.created_at) || x.id.localeCompare(y.id));
  const lines: PdfLine[] = [
    { text: a.insurer ? "Leistungsnachweis (Krankenkasse)" : "Leistungsnachweis", bold: true, size: 15 },
    { text: `${fullName(c)}${c.svnr ? ` · SVNR ${svnrFull(c)}` : ""}`, gap: 10 },
    ...sessions.map((x) => ({ text: `${formatDate(x.date)} · ${x.minutes ?? practice().minutes_per_unit} Min.` })),
  ];
  const tag = shortOf(c).replace(/[^A-Za-z0-9_-]/g, "") || "Klient";
  const filename = a.insurer ? `Leistungsnachweis-Kasse-${tag}.pdf` : `Leistungsnachweis-${tag}.pdf`;
  return { pdf: mockPdf(lines), filename, count: sessions.length };
}

function buildReportPrefill(a: Record<string, any>): ReportPrefill {
  const c = s.t.client.get(a.client_id) ?? fail("not_found", "Diese Person gibt es nicht (mehr).");
  const p = practice();
  const clean = (v: unknown) => (typeof v === "string" && v.trim() ? v.trim() : "");
  const dateStr = clean(a.date) || today();
  const from = clean(a.from), to = clean(a.to), day = clean(a.day);
  for (const [label, d] of [["Datum", clean(a.date)], ["Von", from], ["Bis", to], ["Termin-Datum", day]] as [string, string][]) {
    if (d && !isDate(d)) invalid(`${label}: bitte ein gültiges Datum eingeben.`);
  }
  if (from && to && from > to) invalid("Der Zeitraum ist ungültig: „Von“ liegt nach „Bis“.");

  let kind: ReportKind = "BR", tplTitle = "", tplBody = "";
  const tid = clean(a.template_id), kArg = clean(a.kind);
  if (tid) {
    const t = s.t.report_template.get(tid) ?? fail("not_found", "Diese Berichtsvorlage gibt es nicht (mehr).");
    kind = t.kind; tplTitle = t.title; tplBody = t.body;
  } else if (kArg) {
    const t = sorted(s.t.report_template).find((x) => x.kind === kArg);
    if (t) { kind = t.kind; tplTitle = t.title; tplBody = t.body; } else kind = kArg as ReportKind;
  }

  let timeFrom = clean(a.time_from), timeTo = clean(a.time_to);
  if (kind === "ZB" && day && !timeFrom && !timeTo) {
    const active = [...s.t.appointment.values()].filter((ap) => ap.client_id === c.id && ap.date === day && (ap.status === "planned" || ap.status === "done"));
    if (active.length === 1) {
      const o = outAppointment(active[0]);
      timeFrom = o.start_time;
      timeTo = o.end_time ?? "";
    }
  }

  const allOwn = [...s.t.session.values()].filter((x) => x.client_id === c.id);
  const allTreatments = allOwn.filter(sessionCounts).sort((x, y) => x.date.localeCompare(y.date) || x.created_at.localeCompare(y.created_at) || x.id.localeCompare(y.id));
  const filtered = allTreatments.filter((x) => (!from || x.date >= from) && (!to || x.date <= to));
  const tests = [...s.t.test_result.values()]
    .filter((t) => t.client_id === c.id && (!from || t.date >= from) && (!to || t.date <= to))
    .sort((x, y) => x.date.localeCompare(y.date) || x.id.localeCompare(y.id));
  const statusId = clean(a.status_id);
  const status = statusId
    ? (s.t.status_finding.get(statusId) ?? fail("not_found", "Dieser Status psychicus ist nicht (mehr) vorhanden."))
    : [...s.t.status_finding.values()].filter((sf) => sf.client_id === c.id).sort((x, y) => y.date.localeCompare(x.date) || y.created_at.localeCompare(x.created_at))[0];

  const lastWithTitle = [c.title_pre, c.last_name].filter(Boolean).join(" ");
  const anredename = c.gender === "F" ? `Frau ${lastWithTitle}` : c.gender === "M" ? `Herr ${lastWithTitle}` : `${c.first_name} ${c.last_name}`.trim();
  const period = from && to ? `${formatDate(from)} bis ${formatDate(to)}`
    : from ? `seit ${formatDate(from)}`
    : to ? `bis ${formatDate(to)}`
    : allTreatments.length ? `${formatDate(allTreatments[0].date)} bis ${formatDate(allTreatments[allTreatments.length - 1].date)}` : "";
  const town = practicePlace(p.address);
  const ortDatum = town ? `${town}, am ${formatDate(dateStr)}` : formatDate(dateStr);
  const diagTitles: Record<string, string> = a.diagnosis_titles ?? {};
  const diagCodes = c.diagnosis.split(/[,;\s]+/).filter(Boolean);
  const diagLines = diagCodes.map((code) => {
    const t = diagTitles[code] ?? diagTitles[code.replace(/[!*+]$/, "")];
    return t?.trim() ? `${code} ${t.trim()}` : code;
  });
  const co = outClient(c);
  const lastAny = allOwn.map((x) => x.date).filter(isDate).sort().at(-1) ?? "";
  const age = c.birth_date ? (() => {
    const [by, bm, bd] = c.birth_date.split("-").map(Number);
    const [oy, om, od] = dateStr.split("-").map(Number);
    const yrs = oy - by - (om < bm || (om === bm && od < bd) ? 1 : 0);
    return yrs >= 0 ? String(yrs) : "";
  })() : "";

  const vals: Record<string, string> = {
    name: fullName(c), vorname: c.first_name, nachname: c.last_name, anredename, anrede: anrede(c),
    geburtsdatum: c.birth_date ? formatDate(c.birth_date) : "", alter: age,
    adresse: [c.street, `${c.zip_code} ${c.city}`.trim()].filter(Boolean).join(", "),
    svnr: svnrFull(c), versicherung: c.insurer, beruf: c.occupation,
    beginn: co.start ? formatDate(co.start) : "", ende: c.closed && lastAny ? formatDate(lastAny) : "",
    heute: formatDate(dateStr), ort_datum: ortDatum, zeitraum: period,
    sitzungen: String(allTreatments.length), sitzungen_zeitraum: String(filtered.length),
    sitzungsliste: filtered.map((x) => {
      const k = x.kind_id ? s.t.session_kind.get(x.kind_id) : undefined;
      const kname = k ? (k.label.trim() || k.name.split("\n")[0].trim() || "Psychotherapie") : "Psychotherapie";
      return [formatDate(x.date), ...(x.minutes ? [`${x.minutes} Minuten`] : []), kname].join(", ");
    }).join("\n"),
    sitzungsdaten: filtered.map((x) => formatDate(x.date)).join(", "),
    erste_sitzung: allTreatments[0] ? formatDate(allTreatments[0].date) : "",
    letzte_sitzung: allTreatments.length ? formatDate(allTreatments[allTreatments.length - 1].date) : "",
    termin_datum: day ? formatDate(day) : "", termin_von: timeFrom, termin_bis: timeTo,
    diagnosen: diagLines.join("\n"), diagnosecodes: diagCodes.join(", "),
    status: status ? status.text.trim() : "", status_datum: status ? formatDate(status.date) : "",
    testliste: tests.map((t) => `${t.name} (${formatDate(t.date)})`).join("\n"),
    testergebnisse: tests.map((t) => [`${t.name} (${formatDate(t.date)})`, ...(t.scores ? [t.scores] : []), ...(t.interpretation ? [t.interpretation] : [])].join("\n")).join("\n\n"),
    praxis: p.name, therapeut: (p.letterhead.split("\n")[0] ?? "").trim(), methode: p.therapy_method, praxisadresse: p.address,
  };
  return {
    kind,
    title: [...fillReport(tplTitle, vals, c.gender)].slice(0, 200).join(""),
    date: dateStr,
    recipient: "",
    body: tidy(fillReport(tplBody, vals, c.gender)),
  };
}

function buildReportsReminders(todayStr: string): ReportsReminders {
  const p = practice();
  const activeClients = new Map<Id, Client>();
  for (const c of s.t.client.values()) if (!c.closed) activeClients.set(c.id, c);
  const treatmentCounts = new Map<Id, number>();
  for (const x of s.t.session.values()) {
    if (activeClients.has(x.client_id) && sessionCounts(x)) treatmentCounts.set(x.client_id, (treatmentCounts.get(x.client_id) ?? 0) + 1);
  }
  const apps = [...s.t.insurance_application.values()].filter((a) => activeClients.has(a.client_id));
  const quotas = new Map<Id, number>();
  for (const q of s.t.approved_quota.values()) {
    if (activeClients.has(q.client_id) && q.sessions > 0) quotas.set(q.client_id, (quotas.get(q.client_id) ?? 0) + q.sessions);
  }
  const items: ReportReminderItem[] = [];
  const waiting = new Set<Id>();
  const plural = (n: number, sing: string) => (n === 1 ? `${n} ${sing}` : `${n} ${sing}en`);

  // 1. Pending applications open too long
  for (const a of apps) {
    if (appIsPending(a)) {
      waiting.add(a.client_id);
      if (p.application_open_days > 0) {
        const days = diffDays(a.submitted_on, todayStr);
        if (days >= p.application_open_days) {
          items.push({
            client_id: a.client_id, client_name: fullName(activeClients.get(a.client_id)!),
            text: `${appKindLabel(a.kind)} (${insurerLabel(a)}) seit ${days} Tagen offen`,
            urgent: false, action: "Antrag öffnen", kind: "pending", application_id: a.id,
          });
        }
      }
    }
  }
  // 2. Latest approved application expiring or expired
  const latest = new Map<Id, InsuranceApplication>();
  for (const a of apps) {
    if (a.approved_on && !a.rejected_on) {
      const prev = latest.get(a.client_id);
      if (!prev || appApprovalStart(a) > appApprovalStart(prev) || (appApprovalStart(a) === appApprovalStart(prev) && a.id > prev.id)) latest.set(a.client_id, a);
    }
  }
  if (p.approval_warn_days > 0) {
    for (const [cid, a] of latest.entries()) {
      if (!a.approved_until || waiting.has(cid)) continue;
      const days = diffDays(todayStr, a.approved_until);
      const cname = fullName(activeClients.get(cid)!);
      if (days < 0) {
        items.push({ client_id: cid, client_name: cname, text: `Bewilligung seit ${formatDate(a.approved_until)} abgelaufen: Folgeantrag stellen`, urgent: true, action: "Antrag anlegen", kind: "expiring", application_id: null });
      } else if (days <= p.approval_warn_days) {
        items.push({ client_id: cid, client_name: cname, text: `Bewilligung läuft in ${days} ${days === 1 ? "Tag" : "Tagen"} aus (bis ${formatDate(a.approved_until)}): Folgeantrag stellen`, urgent: days <= 7, action: "Antrag anlegen", kind: "expiring", application_id: null });
      }
    }
  }
  // 3. Approved quota low, exhausted, or exceeded
  if (p.approval_warn_sessions > 0) {
    for (const [cid, approved] of quotas.entries()) {
      if (waiting.has(cid)) continue;
      const covered = p.free_sessions + approved;
      const total = treatmentCounts.get(cid) ?? 0;
      const left = Math.max(0, covered - total), over = Math.max(0, total - covered);
      const cname = fullName(activeClients.get(cid)!);
      if (over > 0) items.push({ client_id: cid, client_name: cname, text: `${plural(over, "Sitzung")} über der Bewilligung: Folgeantrag stellen`, urgent: true, action: "Antrag anlegen", kind: "quota", application_id: null });
      else if (left === 0) items.push({ client_id: cid, client_name: cname, text: "Bewilligte Sitzungen aufgebraucht: Folgeantrag stellen", urgent: true, action: "Antrag anlegen", kind: "quota", application_id: null });
      else if (left <= p.approval_warn_sessions) items.push({ client_id: cid, client_name: cname, text: `Noch ${plural(left, "bewilligte Sitzung")} (bis Sitzung ${covered}): Folgeantrag stellen`, urgent: true, action: "Antrag anlegen", kind: "quota", application_id: null });
    }
  }
  // 4. Erstantrag due
  if (p.application_first_sessions > 0) {
    const submitted = new Set(apps.filter((a) => a.submitted_on || a.approved_on).map((a) => a.client_id));
    const drafts = new Map<Id, Id>();
    for (const a of apps) if (!a.submitted_on && !a.approved_on && !a.rejected_on) drafts.set(a.client_id, a.id);
    const last = Math.max(p.free_sessions, p.application_first_sessions);
    for (const [cid, c] of activeClients.entries()) {
      if (!c.insurer.trim() || submitted.has(cid) || quotas.has(cid)) continue;
      const total = treatmentCounts.get(cid) ?? 0;
      if (total >= p.application_first_sessions) {
        const draft = drafts.get(cid) ?? null;
        items.push({
          client_id: cid, client_name: fullName(c),
          text: `Sitzung ${total}: Erstantrag stellen (zwischen Sitzung ${p.application_first_sessions} und ${last})`,
          urgent: total >= last, action: draft ? "Antrag öffnen" : "Antrag anlegen", kind: "first", application_id: draft,
        });
      }
    }
  }
  items.sort((a, b) => Number(b.urgent) - Number(a.urgent) || a.client_name.localeCompare(b.client_name, "de") || a.client_id.localeCompare(b.client_id));
  return { items };
}

function buildClientChronology(clientId: Id): ChronologyResult {
  if (!s.t.client.has(clientId)) fail("not_found", "Diese Person gibt es nicht (mehr).");
  const items: ChronologyItem[] = [];
  for (const x of (listRecords({ type: "session", client_id: clientId }) as Session[])) {
    const k = x.kind_id ? s.t.session_kind.get(x.kind_id) : undefined;
    const kname = k ? (k.label.trim() || k.name.split("\n")[0].trim()) : "";
    const title = `${x.nr ? `Sitzung ${x.nr}` : "Sitzung"}${kname ? ` · ${kname}` : ""}`;
    const parts: string[] = [];
    if (x.minutes) parts.push(`${x.minutes} Min.`);
    const firstText = (x.texts ?? []).map((t) => t.text).find((t) => t.trim());
    if (firstText) parts.push(snippetText(firstText, 120));
    items.push({ date: x.date, kind: "session", title, detail: parts.join(" · "), ref_type: "session", ref_id: x.id });
  }
  for (const inv of s.t.invoice.values()) {
    if (inv.client_id !== clientId) continue;
    const title = inv.cancels_id ? (inv.number ? `Stornorechnung ${inv.number}` : "Stornorechnung") : (inv.number ? `Rechnung ${inv.number}` : "Rechnungsentwurf");
    const st = inv.cancels_id ? "Storno" : inv.paid_on ? "bezahlt" : inv.finalized_at ? "offen" : "Entwurf";
    items.push({ date: inv.date, kind: "invoice", title, detail: `${formatMoney(inv.amount)} € · ${st}`, ref_type: "invoice", ref_id: inv.id });
  }
  for (const r of s.t.reminder.values()) {
    if (r.client_id !== clientId) continue;
    items.push({ date: r.date, kind: "reminder", title: reminderTitle(r.level), detail: r.sent_at ? `Fällig ${formatDate(r.due_on)} · verschickt` : `Fällig ${formatDate(r.due_on)}`, ref_type: "reminder", ref_id: r.id });
  }
  for (const ap of s.t.appointment.values()) {
    if (ap.client_id !== clientId) continue;
    const o = outAppointment(ap);
    const stDe = ap.status === "done" ? "stattgefunden" : ap.status === "cancelled" ? "abgesagt" : ap.status === "no_show" ? "nicht erschienen" : "geplant";
    const title = ap.title ? `Termin ${ap.start_time} · ${ap.title}` : `Termin ${ap.start_time} (${ap.minutes} Min.)`;
    items.push({ date: ap.date, kind: "appointment", title, detail: `${o.place} · ${stDe}`, ref_type: "appointment", ref_id: ap.id });
  }
  for (const r of s.t.report.values()) {
    if (r.client_id !== clientId) continue;
    items.push({ date: r.date, kind: "report", title: r.title.trim() || reportKindLabel(r.kind), detail: r.finalized_at ? "abgeschlossen" : "Entwurf", ref_type: "report", ref_id: r.id });
  }
  for (const sf of s.t.status_finding.values()) {
    if (sf.client_id !== clientId) continue;
    items.push({ date: sf.date, kind: "status_finding", title: "Status psychicus", detail: snippetText(sf.text, 140), ref_type: "status_finding", ref_id: sf.id });
  }
  for (const tr of s.t.test_result.values()) {
    if (tr.client_id !== clientId) continue;
    items.push({ date: tr.date, kind: "test_result", title: tr.name, detail: snippetText(tr.scores.trim() || tr.interpretation, 120), ref_type: "test_result", ref_id: tr.id });
  }
  for (const app of s.t.insurance_application.values()) {
    if (app.client_id !== clientId) continue;
    const date = [app.approved_on, app.rejected_on, app.submitted_on, app.period_from].find((d) => isDate(d)) ?? app.created_at.slice(0, 10);
    let detail = appStatus(app) ?? "in Vorbereitung";
    if (app.approved_sessions) detail += ` · ${app.approved_sessions} Sitzungen`;
    else if (app.requested) detail += ` · ${app.requested} beantragt`;
    items.push({ date, kind: "insurance_application", title: `${appKindLabel(app.kind)} (${insurerLabel(app)})`, detail, ref_type: "insurance_application", ref_id: app.id });
  }
  for (const m of s.t.mail_log.values()) {
    if (m.client_id !== clientId) continue;
    items.push({ date: m.at.slice(0, 10), kind: "mail_log", title: m.subject.trim() || `E-Mail (${m.kind})`, detail: `an ${m.recipient} · ${m.ok ? "gesendet" : "fehlgeschlagen"}`, ref_type: "mail_log", ref_id: m.id });
  }
  for (const ev of s.t.client_event.values()) {
    if (ev.client_id !== clientId) continue;
    items.push({ date: ev.date, kind: ev.kind, title: ev.title, detail: ev.note, ref_type: "client_event", ref_id: ev.id });
  }
  items.sort((a, b) => b.date.localeCompare(a.date) || b.ref_id.localeCompare(a.ref_id) || b.ref_type.localeCompare(a.ref_type));
  return { items };
}

function buildClientNotesText(clientId: Id): string {
  if (!s.t.client.has(clientId)) fail("not_found", "Diese Person gibt es nicht (mehr).");
  const sessions = (listRecords({ type: "session", client_id: clientId }) as Session[]).reverse();
  return sessions.map((x) => {
    const k = x.kind_id ? s.t.session_kind.get(x.kind_id) : undefined;
    const kname = k ? (k.label.trim() || k.name.split("\n")[0].trim() || "Psychotherapie") : "Psychotherapie";
    const head = [formatDate(x.date), kname, ...(x.minutes ? [`${x.minutes} Min.`] : [])].join(" · ");
    const lines = [`=== ${head} ===`];
    for (const t of x.texts ?? []) {
      const clean = stripRichHtml(t.text).trim();
      if (clean) lines.push(`${t.label || "Notiz"}:\n${clean}`);
    }
    return lines.join("\n");
  }).join("\n\n");
}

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
    case "invoice_cancel": {
      const reason = String(a.reason ?? "").trim();
      if ([...reason].length > 500) invalid("Stornogrund: höchstens 500 Zeichen.");
      const orig = named(a.id);
      if (!orig.finalized_at) invalid("Nur abgeschlossene Rechnungen können storniert werden.");
      if (orig.cancels_id) invalid("Eine Stornorechnung kann nicht storniert werden.");
      if (cancelledById(orig.id)) fail("already_cancelled", "Diese Rechnung wurde schon storniert.");
      if (multiDeviceOffline()) fail("offline_multi_device", "Zum Stornieren ist eine Verbindung zum Sync-Server nötig.");
      const date = today();
      const number = nextNumber(Number(date.slice(0, 4)));
      const now = nowIso();
      const storno: Stored<Invoice> = {
        id: uuid7(), client_id: orig.client_id, number, date, kind: orig.kind, units: orig.units,
        amount: centsToMoney(-centsOf(orig.amount)), payment_method: orig.payment_method, due_on: null,
        show_diagnosis: "N", remarks: "", session_id: null, paid_on: null, last_paid_on: null,
        finalized_at: now, sent_at: null, sent_to: "", created_at: now,
        vat_rate: orig.vat_rate ?? 0, cancels_id: orig.id, cancel_reason: reason,
        service: orig.service, extra_text: "", print_diagnosis: false, print_svnr: false, print_address: orig.print_address,
      };
      s.t.invoice.set(storno.id, storno);
      changed();
      return outInvoice(storno);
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
      if (!c.invoice_password) invalid("Bei dieser Person fehlt das Passwort für Rechnungen.");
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
    case "reminder_create": {
      const inv = named(a.invoice_id);
      if (!inv.finalized_at) invalid("Für einen Entwurf kann keine Mahnung erstellt werden.");
      if (inv.cancels_id) invalid("Für eine Stornorechnung kann keine Mahnung erstellt werden.");
      if (cancelledById(inv.id)) invalid("Für eine stornierte Rechnung kann keine Mahnung erstellt werden.");
      if (!outInvoice(inv).is_open) invalid("Die Rechnung ist bereits bezahlt.");
      const existing = [...s.t.reminder.values()].filter((r) => r.invoice_id === inv.id);
      const level = (existing.reduce((m, r) => Math.max(m, r.level), 0) + 1) as 1 | 2 | 3;
      if (level > 3) invalid("Es wurden bereits alle 3 Mahnstufen erstellt.");
      const p = practice();
      const date = today();
      let dueOn = a.due_on ? String(a.due_on).trim() : "";
      if (dueOn) { if (!isDate(dueOn)) invalid("Fällig am: bitte ein gültiges Datum eingeben."); }
      else dueOn = addDays(date, p.reminder_term_days);
      let fee = p.reminder_fee;
      if (a.fee !== undefined && a.fee !== null && a.fee !== "") {
        const raw = typeof a.fee === "number" ? String(a.fee) : String(a.fee);
        if (!isMoney(raw)) invalid("Mahnspesen: bitte einen Betrag ab 0 eingeben.");
        fee = money(Number(raw));
      }
      const configured = level === 1 ? p.reminder_text_1 : level === 2 ? p.reminder_text_2 : p.reminder_text_3;
      const body = a.body && String(a.body).trim() ? String(a.body).trim() : ((configured && configured.trim()) || reminderDefaultBody(level));
      if ([...body].length > 10000) invalid("Text: höchstens 10000 Zeichen.");
      const c = s.t.client.get(inv.client_id)!;
      const pdf = mockPdf(letterLines(`${reminderTitle(level)} – Rechnung Nr. ${inv.number}`, [body, `Gesamtbetrag: ${formatMoney(centsToMoney(centsOf(inv.amount) + centsOf(fee)))} €`, `Zahlbar bis: ${formatDate(dueOn)}`], true));
      const pdfId = uuid7();
      s.blobs.set(pdfId, { data: pdf, mime: "application/pdf", name: reminderFilename(inv.number ?? "Rechnung", level) });
      const rem: Stored<Reminder> = {
        id: uuid7(), client_id: c.id, invoice_id: inv.id, level, date, due_on: dueOn, fee, body,
        sent_at: null, created_at: nowIso(), _pdf_id: pdfId,
      };
      s.t.reminder.set(rem.id, rem);
      changed();
      return outReminder(rem);
    }
    case "reminder_pdf": {
      const rem = s.t.reminder.get(a.id) ?? fail("not_found", "Diese Mahnung gibt es nicht (mehr).");
      const inv = s.t.invoice.get(rem.invoice_id);
      const num = inv?.number ?? "Rechnung";
      const pdf = (rem._pdf_id && s.blobs.get(rem._pdf_id)?.data) || mockPdf(letterLines(reminderTitle(rem.level), [rem.body], true));
      return { pdf, filename: reminderFilename(num, rem.level) };
    }
    case "reminder_export": {
      if (!s.t.reminder.has(a.id)) fail("not_found", "Diese Mahnung gibt es nicht (mehr).");
      return {};
    }
    case "reminder_mail_preview": {
      const rem = s.t.reminder.get(a.id) ?? fail("not_found", "Diese Mahnung gibt es nicht (mehr).");
      const inv = named(rem.invoice_id);
      const c = s.t.client.get(rem.client_id) ?? fail("not_found", "Diese Person gibt es nicht (mehr).");
      const { subject, body, attachment, uses_invoice_pdf } = reminderMailTexts(rem, inv, c);
      return { to: c.email, subject, body, attachment, uses_invoice_pdf };
    }
    case "reminder_send":
    case "reminder_mail_open": {
      const rem = s.t.reminder.get(a.id) ?? fail("not_found", "Diese Mahnung gibt es nicht (mehr).");
      const inv = named(rem.invoice_id);
      const c = s.t.client.get(rem.client_id) ?? fail("not_found", "Diese Person gibt es nicht (mehr).");
      const viaProgram = cmd === "reminder_mail_open" || String(a.mode ?? "").trim() === "program";
      if (!viaProgram && !c.email) fail("no_email", "Bei dieser Person ist keine E-Mail-Adresse eingetragen.");
      if (!c.invoice_password) invalid("Bei dieser Person fehlt das Passwort für Rechnungen.");
      if (!viaProgram) smtpReady();
      const texts = reminderMailTexts(rem, inv, c);
      const subject = (!viaProgram && typeof a.subject === "string" && a.subject.trim()) ? a.subject.trim() : texts.subject;
      if (!viaProgram && c.email.toLowerCase().includes("fehler")) {
        const error = "Der Mailserver hat die Verbindung abgelehnt (Demo: Adresse enthält „fehler“).";
        addLog({ client_id: c.id, invoice_id: inv.id, recipient: c.email, kind: "reminder", subject, ok: false, error });
        fail("smtp_failed", `Die Zahlungserinnerung wurde nicht verschickt: ${error}`);
      }
      rem.sent_at = nowIso();
      addLog({ client_id: c.id, invoice_id: inv.id, recipient: c.email, kind: "reminder", subject, ok: true, error: "", via: viaProgram ? "program" : "" });
      changed();
      return outReminder(rem);
    }
    case "file_export":
      if (!s.blobs.has(a.id)) fail("not_found", "Diese Datei ist nicht (mehr) vorhanden.");
      return {}; // no file system in the browser: the UI offers a download instead
    case "client_notes_pdf": {
      const c = s.t.client.get(a.client_id) ?? fail("not_found", "Diese Person gibt es nicht (mehr).");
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
      if (!s.t.client.has(a.client_id)) fail("not_found", "Diese Person gibt es nicht (mehr).");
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
      const c = s.t.client.get(a.client_id) ?? fail("not_found", "Diese Person gibt es nicht (mehr).");
      return { pdf: infoPdf(c), filename: "Informationen.pdf" };
    }
    case "client_info_send": {
      const c = s.t.client.get(a.client_id) ?? fail("not_found", "Diese Person gibt es nicht (mehr).");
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
      const c = s.t.client.get(a.client_id) ?? fail("not_found", "Diese Person gibt es nicht (mehr).");
      infoReady(c, false);
      addLog({ client_id: c.id, invoice_id: null, recipient: c.email, kind: "info", subject: infoSubject(), ok: true, error: "", via: "program" });
      changed();
      return { to: c.email };
    }
    case "client_statement_pdf": return buildStatement(a as { client_id: Id });
    case "client_statement_export": return { count: buildStatement(a as { client_id: Id }).count };
    case "finance_summary": return buildFinanceSummary(resolveYear(a.year));
    case "finance_vat": return buildFinanceVat(resolveYear(a.year), a.by_payment !== false);
    case "finance_book_recurring": {
      const until = typeof a.until === "string" && a.until.trim() ? a.until.trim() : today();
      if (!isDate(until)) invalid("Datum: bitte ein gültiges Datum eingeben.");
      let created = 0;
      for (const rec of s.t.recurring_booking.values()) {
        if (rec.start > until) continue;
        const due = recurringDueDates(rec, until).filter((d) => !rec.booked_until || d > rec.booked_until);
        if (!due.length) continue;
        for (const day of due) {
          const key = `${rec.id}:${day}`;
          const exists = s.deletedRecurringKeys.has(key) || [...s.t.booking.values()].some((b) => b.recurring_id === rec.id && b.due_on === day);
          if (exists) continue;
          const booking: Booking = {
            id: uuid7(), kind: rec.kind, date: day, amount: rec.amount, text: rec.text, category_id: rec.category_id,
            payment_method: rec.payment_method, vat_rate: rec.vat_rate, number: null, receipt: null,
            recurring_id: rec.id, due_on: day, created_at: nowIso(),
          };
          s.t.booking.set(booking.id, booking);
          created++;
        }
        rec.booked_until = due[due.length - 1];
      }
      if (created) changed();
      return { created };
    }
    case "finance_next_income_number": return { number: nextNumber(resolveYear(a.year)) };
    case "finance_export_xlsx": resolveYear(a.year); return {};
    case "finance_trips_pdf": {
      const year = resolveYear(a.year);
      const trips = [...s.t.trip.values()].filter((tr) => Number(tr.date.slice(0, 4)) === year).sort((x, y) => x.date.localeCompare(y.date));
      const lines: PdfLine[] = [
        { text: `Fahrtenbuch ${year}`, bold: true, size: 15 },
        ...trips.map((tr) => ({ text: `${formatDate(tr.date)} · ${tr.origin} – ${tr.destination} · ${(tr.km / 10).toFixed(1)} km · Taggeld ${formatMoney(tr.per_diem)} €` })),
      ];
      return { pdf: mockPdf(lines), filename: `Fahrtenbuch-${year}.pdf` };
    }
    case "finance_trips_export": resolveYear(a.year); return {};
    case "finance_bank_preview": return buildBankPreview(String(a.text ?? ""), a.text_column, a.amount_column, a.date_column, a.partner_column);
    case "finance_bank_import": {
      const rows = (a.rows ?? []) as BankImportRow[];
      if (!rows.length) invalid("Nichts zu übernehmen: keine Zeile ist angehakt.");
      const snap = new Map(s.t.booking);
      try {
        for (const r of rows) {
          saveRecord("booking", undefined, {
            kind: r.kind ?? "A", date: r.date, amount: r.amount, text: r.text,
            category_id: r.category_id ?? null, payment_method: r.payment_method ?? "U", vat_rate: r.vat_rate ?? 0,
          });
        }
      } catch (e) {
        s.t.booking = snap;
        throw e;
      }
      return { imported: rows.length };
    }
    case "report_prefill": return buildReportPrefill(a);
    case "report_finalize": {
      const r = s.t.report.get(a.id) ?? fail("not_found", "Dieses Dokument gibt es nicht (mehr).");
      if (r.finalized_at) fail("finalized", "Dieses Dokument ist schon abgeschlossen.");
      const c = s.t.client.get(r.client_id) ?? fail("not_found", "Diese Person gibt es nicht (mehr).");
      const pdf = mockPdf(letterLines(r.title || reportKindLabel(r.kind), r.body.split(/\n\n+/), true));
      const pdfId = uuid7();
      const base = (r.title.trim() || reportKindLabel(r.kind)).replace(/[^A-Za-z0-9_-]/g, "-").replace(/^-+|-+$/g, "") || "Dokument";
      const short = shortOf(c).replace(/[^A-Za-z0-9_-]/g, "") || "Klient";
      s.blobs.set(pdfId, { data: pdf, mime: "application/pdf", name: `${base}-${short}-${r.date}.pdf` });
      r._pdf_id = pdfId;
      r.finalized_at = nowIso();
      r.updated_at = r.finalized_at;
      changed();
      return outReport(r);
    }
    case "report_pdf": {
      const r = s.t.report.get(a.id) ?? fail("not_found", "Dieses Dokument gibt es nicht (mehr).");
      const c = s.t.client.get(r.client_id) ?? fail("not_found", "Diese Person gibt es nicht (mehr).");
      const base = (r.title.trim() || reportKindLabel(r.kind)).replace(/[^A-Za-z0-9_-]/g, "-").replace(/^-+|-+$/g, "") || "Dokument";
      const short = shortOf(c).replace(/[^A-Za-z0-9_-]/g, "") || "Klient";
      const pdf = (r._pdf_id && s.blobs.get(r._pdf_id)?.data) || mockPdf(letterLines(r.title || reportKindLabel(r.kind), r.body.split(/\n\n+/), true));
      return { pdf, filename: `${base}-${short}-${r.date}.pdf` };
    }
    case "report_export": {
      if (!s.t.report.has(a.id)) fail("not_found", "Dieses Dokument gibt es nicht (mehr).");
      return {};
    }
    case "status_compose": return { text: composeStatusText((a.selections ?? {}) as Record<string, string[]>) };
    case "application_pdf": {
      const app = s.t.insurance_application.get(a.id) ?? fail("not_found", "Dieser Kassenantrag ist nicht (mehr) vorhanden.");
      const c = s.t.client.get(app.client_id) ?? fail("not_found", "Diese Person gibt es nicht (mehr).");
      const short = shortOf(c).replace(/[^A-Za-z0-9_-]/g, "") || "Klient";
      const pdf = mockPdf(letterLines(`Datenblatt ${appKindShort(app.kind)} (${insurerLabel(app)})`, [`Klient:in: ${fullName(c)}`, `Status: ${appStatus(app)}`, ...(app.note ? [app.note] : [])], true));
      return { pdf, filename: `Datenblatt-${appKindShort(app.kind)}-${short}.pdf` };
    }
    case "application_export": {
      if (!s.t.insurance_application.has(a.id)) fail("not_found", "Dieser Kassenantrag ist nicht (mehr) vorhanden.");
      return {};
    }
    case "reports_reminders": {
      const d = typeof a.today === "string" && a.today.trim() ? a.today.trim() : today();
      if (!isDate(d)) invalid("Datum: bitte ein gültiges Datum eingeben.");
      return buildReportsReminders(d);
    }
    case "waitlist_convert": {
      const w = s.t.waitlist_entry.get(a.id) ?? fail("not_found", "Dieser Wartelisteneintrag ist nicht (mehr) vorhanden.");
      const saved = saveRecord("client", undefined, {
        first_name: w.first_name || "Unbekannt",
        last_name: w.last_name || "Unbekannt",
        phone: w.phone, email: w.email, insurer: w.insurer,
        comment: [...w.note].slice(0, 2000).join(""),
      });
      s.t.waitlist_entry.delete(w.id);
      changed();
      return saved;
    }
    case "waitlist_reorder": {
      const ids = Array.isArray(a.ids) ? (a.ids as Id[]) : [];
      const current = (listRecords({ type: "waitlist_entry" }) as WaitlistEntry[]).map((w) => w.id);
      const order: Id[] = [];
      for (const wanted of ids) if (current.includes(wanted) && !order.includes(wanted)) order.push(wanted);
      for (const id of current) if (!order.includes(id)) order.push(id);
      order.forEach((id, idx) => { const w = s.t.waitlist_entry.get(id); if (w) w.priority = idx + 1; });
      changed();
      return listRecords({ type: "waitlist_entry" });
    }
    case "client_chronology": return buildClientChronology(String(a.client_id ?? ""));
    case "client_notes_text": return { text: buildClientNotesText(String(a.client_id ?? "")) };
    case "copy_invoice_password": {
      const c = s.t.client.get(a.client_id) ?? fail("not_found", "Diese Person gibt es nicht (mehr).");
      const clip = typeof navigator !== "undefined" ? navigator.clipboard : undefined;
      try { await clip?.writeText(c.invoice_password); } catch { /* no clipboard permission in this browser */ }
      if (s.clipboard_timer) clearTimeout(s.clipboard_timer);
      s.clipboard_timer = clip ? setTimeout(() => { clip.writeText("").catch(() => {}); }, 60000) : null;
      return {};
    }
    case "smtp_detect": {
      const email = String(a.email ?? "").trim();
      const m = /^[^\s@]+@([^\s@]+\.[^\s@]+)$/.exec(email);
      if (!m) invalid("Bitte zuerst eine gültige Absender-Adresse eingeben.");
      const domain = m[1].toLowerCase();
      const KNOWN: Record<string, { host: string; port: number; security: "starttls" | "tls"; provider: string; hint?: string }> = {
        "mailbox.org": { host: "smtp.mailbox.org", port: 465, security: "tls", provider: "mailbox.org" },
        "gmx.at": { host: "mail.gmx.net", port: 587, security: "starttls", provider: "GMX", hint: "Bei GMX muss „POP3/IMAP Zugriff erlauben“ aktiviert sein." },
        "gmx.de": { host: "mail.gmx.net", port: 587, security: "starttls", provider: "GMX", hint: "Bei GMX muss „POP3/IMAP Zugriff erlauben“ aktiviert sein." },
        "a1.net": { host: "smtp.a1.net", port: 587, security: "starttls", provider: "A1" },
        "aon.at": { host: "smtp.a1.net", port: 587, security: "starttls", provider: "A1" },
        "gmail.com": { host: "smtp.gmail.com", port: 587, security: "starttls", provider: "Gmail", hint: "Bei Gmail ist ein Google-App-Passwort nötig." },
        "posteo.de": { host: "posteo.de", port: 587, security: "starttls", provider: "Posteo" },
        "icloud.com": { host: "smtp.mail.me.com", port: 587, security: "starttls", provider: "iCloud", hint: "Bei iCloud ist ein anwendungsspezifisches Passwort nötig." },
      };
      const hit = KNOWN[domain];
      if (hit) return { found: true, host: hit.host, port: hit.port, security: hit.security, user: email, provider: hit.provider, source: "known", hint: hit.hint ?? "" };
      return { found: false, host: "", port: 587, security: "starttls", user: email, provider: "", source: "none", hint: "Keine automatischen Einstellungen gefunden – bitte die SMTP-Daten Ihres Mailanbieters eintragen." };
    }
    case "spellcheck_check":
      return { errors: [] };
    case "spellcheck_autocorrect": {
      const w = String(a.word ?? "").trim();
      const COMMON: Record<string, string> = {
        udn: "und", nciht: "nicht", ihc: "ich", dne: "den", sidn: "sind", wrid: "wird", scih: "sich", acuh: "auch",
        eien: "eine", eienr: "einer", eienm: "einem", eienn: "einen", kien: "kein", kiene: "keine",
        therpaie: "Therapie", psychotherpaie: "Psychotherapie", psychoterapie: "Psychotherapie",
        sitzugn: "Sitzung", rechnugn: "Rechnung", behandlugn: "Behandlung",
      };
      const hit = COMMON[w.toLowerCase()];
      if (hit) {
        const rep = /^[A-ZÄÖÜ]/.test(hit) ? hit : (/^[A-ZÄÖÜ]/.test(w) ? hit[0].toUpperCase() + hit.slice(1) : hit);
        return { replacement: rep !== w ? rep : null };
      }
      if (/^[A-ZÄÖÜ]{2}[a-zäöüß]+$/.test(w)) {
        return { replacement: w[0] + w[1].toLowerCase() + w.slice(2) };
      }
      return { replacement: null };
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
    case "sync_compact": {
      if (!s.sync.server_url) fail("sync_off", "Die Synchronisierung ist nicht eingerichtet.");
      if (s.sync.server_url.includes("ausfall")) fail("offline", "Der Sync-Server ist nicht erreichbar.");
      s.sync.pending = 0; s.sync.last_sync = nowIso();
      return { seq: 1, dropped_envelopes: 4, dropped_blobs: 1 };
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
      const warn_days = practice().backup_warn_days ?? 7;
      const due = warn_days > 0 && (!s.last_backup || (Date.now() - Date.parse(s.last_backup)) >= warn_days * 86400000);
      const sync_active = !!s.sync.server_url;
      return {
        last_backup: s.last_backup,
        due,
        warn_days,
        sync_active,
        auto_backup_enabled: sync_active,
        last_auto_backup: sync_active ? s.last_backup : null,
        last_cloud_backup: sync_active && s.last_backup ? s.last_backup.slice(0, 10) : null,
        local_count: sync_active && s.last_backup ? 1 : 0,
        retention: "7 täglich · 4 wöchentlich · 12 monatlich",
      };
    }
    case "backup_list": {
      const sync_active = !!s.sync.server_url;
      const backups = sync_active && s.last_backup
        ? [{ date: s.last_backup.slice(0, 10), size: 32768, local: true, cloud: true }]
        : [];
      return { backups, sync_active, cloud_available: sync_active };
    }
    case "backup_download": {
      return { date: String(a.date ?? today()), size: 32768 };
    }
    case "backup_auto_run": {
      if (!s.sync.server_url) fail("sync_required", "Automatische Cloud-Sicherungen sind nur mit aktivierter Synchronisierung verfügbar.");
      s.last_backup = nowIso();
      changed();
      return { date: today(), size: 32768, records: s.t.client.size + s.t.session.size + s.t.invoice.size, blobs: s.blobs.size, missing_blobs: 0, last_backup: s.last_backup, cloud_uploaded: true, local_pruned: [], cloud_pruned: [] };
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
      const all = filterIcsAppointments(a);
      const ics = ["BEGIN:VCALENDAR", "VERSION:2.0", "PRODID:-//easyPrax//Kalender//DE",
        ...all.flatMap((x) => ["BEGIN:VEVENT", `UID:${x.id}@easyprax`, `SUMMARY:${a.names === "full" ? x.label : a.names === "initials" && x.client_kuerzel ? `Termin ${x.client_kuerzel}` : x.client_id ? "Termin" : x.title}`, "END:VEVENT"]),
        "END:VCALENDAR"].join("\r\n") + "\r\n";
      return { ics, filename: a.id ? "Termin.ics" : `easyPrax-Kalender-${today()}.ics`, count: all.length };
    }
    case "calendar_export": return { count: filterIcsAppointments(a).length };
    case "appointment_mail_preview": {
      const ap = outAppointment(s.t.appointment.get(a.id) ?? fail("not_found", "Termin nicht gefunden."));
      const c = (ap.client_id ? s.t.client.get(ap.client_id) : undefined) ?? fail("invalid", "Dieser Termin ist keiner Person zugeordnet.");
      const kind = a.kind || "invite";
      return {
        to: c.email,
        subject: `${kind === "cancel" ? "Terminabsage" : kind === "remind" ? "Terminerinnerung" : "Terminbestätigung"}: ${formatDate(ap.date)} um ${ap.start_time} Uhr`,
        body: `${anrede(c)},\n\nTermin am ${formatDate(ap.date)} um ${ap.start_time} Uhr (${ap.minutes} Minuten).\nOrt: ${ap.place}`,
        attachment: kind === "invite" ? "termin.ics" : "",
      };
    }
    case "appointment_mail_send": return sendAppointmentMail(a);
    case "calendar_reminders_due": return dueReminders();
    case "calendar_reminders_send": {
      const targets: Id[] = a.ids?.length ? a.ids : dueReminders().map((r) => r.id);
      let sent = 0, failed = 0;
      const errors: string[] = [];
      for (const id of targets) {
        try {
          sendAppointmentMail({ id, kind: "remind", mode: "smtp" });
          sent++;
        } catch (e) {
          failed++;
          errors.push((e as ApiError).message ?? String(e));
        }
      }
      return { sent, failed, errors };
    }
    case "video_status": return { enabled: s.meet_enabled, key_registered: s.meet_enabled, server_denied: false, meet_url: "https://meet.easyprax.at" };
    case "video_client_create": {
      const c = s.t.client.get(a.client_id) ?? fail("not_found", "Diese Person gibt es nicht (mehr).");
      s.meet_enabled = true;
      const exp = new Date(Date.now() + 365 * 86400000).toISOString();
      const room = b32encode(randomBytes(12)).toLowerCase();
      c.video_links = {
        therapist: `https://meet.easyprax.at/#${s.practice_id}.${room}.t.${Math.floor(Date.now() / 1000) + 31536000}.${"a".repeat(86)}`,
        client: `https://meet.easyprax.at/#${s.practice_id}.${room}.c.${Math.floor(Date.now() / 1000) + 31536000}.${"b".repeat(86)}`,
        expires: exp,
      };
      changed();
      return { ...c.video_links, key_registered: true, server_denied: false };
    }
    case "video_client_remove": {
      const c = s.t.client.get(a.client_id) ?? fail("not_found", "Diese Person gibt es nicht (mehr).");
      c.video_links = null;
      changed();
      return {};
    }
    case "video_client_send": {
      const c = s.t.client.get(a.client_id) ?? fail("not_found", "Diese Person gibt es nicht (mehr).");
      if (!c.video_links) invalid("Für diese Person gibt es noch keinen gültigen Videolink.");
      const viaProgram = a.mode === "program";
      if (!viaProgram && !c.email) fail("no_email", "Bei dieser Person ist keine E-Mail-Adresse eingetragen.");
      if (!viaProgram) smtpReady();
      const sender = (practice().sender_name || practice().name).trim();
      const subject = `Videolink für unsere Sitzungen – ${sender}`;
      if (!viaProgram && c.email.toLowerCase().includes("fehler")) {
        const error = "Der Mailserver hat die Verbindung abgelehnt (Demo: Adresse enthält „fehler“).";
        addLog({ client_id: c.id, invoice_id: null, recipient: c.email, kind: "video", subject, ok: false, error });
        fail("smtp_failed", `Die E-Mail wurde nicht verschickt: ${error}`);
      }
      addLog({ client_id: c.id, invoice_id: null, recipient: c.email, kind: "video", subject, ok: true, error: "", via: viaProgram ? "program" : "" });
      changed();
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
    case "video_rotate_key": { s.meet_enabled = true; return { key_registered: true, server_denied: false }; }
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
    case "open_release_notes":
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
        else if (found.length > 1) { row.errors.push(`Kürzel „${kz}“ haben mehrere Klient:innen (Kürzel eindeutig machen): übersprungen`); flag("kuerzel"); }
      }
      const ids = v.last_name && !target && !row.errors.length ? existing.get(key) : undefined;
      if (ids) {
        if (overwrite && ids.length === 1) {
          target = ids[0];
          if (kz !== undefined) { row.warnings.push(`Kürzel „${kz}“ nicht gefunden: Person über den Namen erkannt, das Kürzel wird übernommen`); flag("kuerzel"); }
        }
        else { row.errors.push(overwrite ? "mehrere Klient:innen mit diesem Namen: übersprungen" : "gibt es schon (gleicher Vor- und Nachname): übersprungen"); flag("last_name"); }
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
            : by === "kuerzel" ? `Kürzel „${v.client}“ haben mehrere Klient:innen (Kürzel eindeutig machen)` : `Klient:in „${v.client}“ ist mehrdeutig`);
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
          else if (patch.date !== undefined) { row.warnings.push(`Nr. ${nr} gibt es bei dieser Person nicht: Sitzung über das Datum gesucht`); flag("nr"); }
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
