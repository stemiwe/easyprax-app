// The contract between the UI and the Rust core (client/crates/core). One Tauri command, `core`, takes
// {cmd, args} and answers with the result or throws {code, message}. The core's `dispatch(cmd, args)` implements
// exactly the commands listed in `Commands` below; `mock.ts` implements the same in the browser for UI work.
//
// Conventions: ids are UUIDv7 strings; dates "YYYY-MM-DD"; timestamps ISO 8601 UTC; money and rates are decimal
// strings ("90.00"); empty optional text is "", empty optional date/reference is null; bytes are base64.

import { invoke } from "@tauri-apps/api/core";
import { mockCall } from "./mock";
import type { DictationModels, DictationState } from "./dictation";

export type Id = string;
export type DateStr = string;
export type Money = string;

// ---------- records (synced, encrypted; saved with `save`, read with `list` / `get`) ----------

export interface BlobRef { id: Id; size: number; mime: string; name: string; label?: string }

/** Singleton: `get("practice")` needs no id. */
export interface Practice {
  id: Id;
  name: string;
  letterhead: string;            // one line per letterhead line; <b>, <i>, <u> allowed (none at all = first line bold)
  registration_note: string;     // <b>, <i>, <u> allowed
  status: "registered" | "training";   // "Eingetragen" (default) / "In Ausbildung unter Supervision"
  therapy_method: string;
  vat_note: string;
  account_holder: string;
  iban: string;
  bic: string;
  minutes_per_unit: number;      // default 50
  default_fee: Money;
  terminology: "K" | "P";        // Klient:in / Patient:in
  logo: BlobRef | null;          // set with `blob_put`
  signature: BlobRef | null;
  signature_align: "left" | "center" | "right";
  invoice_font: string;          // one of `fonts`
  session_measure: "units" | "minutes";   // what the session list shows per session (default units)
  page_size_clients: number;     // rows per page in the lists; 0 = all on one page (default 100)
  page_size_sessions: number;
  page_size_invoices: number;
  fonts?: string[];              // computed: the invoice fonts to choose from, the default first
  // invoice settings
  text_transfer: string;
  text_cash: string;
  invoice_text: string;
  invoice_password_pattern: string;
  payment_term_days: number;     // default 14, 0 = no due date
  show_diagnosis: boolean;
  invoice_qr: boolean;            // EPC QR code (GiroCode) for the transfer on invoices paid by transfer
  show_due_date: boolean;         // legacy flag synced with `due_date_mode === "date"`
  due_date_mode?: "date" | "text" | "none";   // payment-term display on transfer invoices (default "date")
  due_date_text?: string;         // custom payment-term text when `due_date_mode === "text"`
  uid: string;
  // mail
  sender_name: string;
  sender_email: string;
  mail_copy: boolean;            // BCC to sender_email
  smtp_host: string;
  smtp_port: number;             // 587 or 465
  smtp_security: "starttls" | "tls";
  smtp_user: string;
  smtp_password: string;         // write-only for the UI: `get` answers "" and `smtp_password_set`
  smtp_password_set?: boolean;
  mail_signature: string;        // "Signatur": appended under "-- " to every mail the app sends or opens; "" = none
  // optional modules (Einstellungen → Supervisionen / Ausbildungen / Finanzen / Kalender); switching off hides, never deletes
  supervision_active: boolean;   // default false: main tab "Supervisionen" + dashboard counter
  supervision_hours: Units | null;   // needed hours (decimal); null = no counter
  supervision_period: "year" | "years" | "custom" | "training";   // count calendar year, X years, custom date range, or all hours during training
  supervision_years?: number | null;   // 1..20 (default 5) when `supervision_period === "years"`
  supervision_from?: DateStr | null;   // start date for `"custom"` (and optional start for `"years"`)
  supervision_until?: DateStr | null;  // end date for `"custom"`
  training_active: boolean;      // default false: main tab "Ausbildungen" + dashboard counter
  trainings_needed: Units | null;    // needed ECTS until `trainings_until` (decimal); null = no counter
  trainings_until: DateStr | null;
  trainings_from: DateStr | null;    // only trainings dated from here on count; null = all
  finance_active?: boolean;      // default false: main tab "Finanzen"
  calendar_active?: boolean;     // default false: main tab "Kalender" + dashboard calendar cards
  // address, per-diem (Taggeld), reminders, letterhead background, insurer application thresholds
  address: string;
  per_diem_rate: Money;          // full daily rate (default "30.00"; "0.00" disables)
  per_diem_min_hours: number;    // tenths of an hour (default 30 = 3.0 h)
  per_diem_parts: number;        // parts per 24h (default 12, range 1..24)
  reminder_term_days: number;    // default 14 (1..90)
  reminder_fee: Money;           // default "0.00"
  reminder_attachment?: "reminder_pdf" | "invoice_pdf"; // level-1 attachment mode (default "reminder_pdf")
  reminder_text_1?: string;      // editable default PDF text for Zahlungserinnerung (empty = built-in)
  reminder_text_2?: string;      // editable default PDF text for 1. Mahnung (empty = built-in)
  reminder_text_3?: string;      // editable default PDF text for 2. Mahnung (empty = built-in)
  letterhead_file: BlobRef | null;
  letterhead_hide_head: boolean;
  letterhead_top_mm: number;     // default 20 (5..100)
  letterhead_bottom_mm: number;  // default 18 (5..100)
  approval_warn_sessions: number;
  approval_warn_days: number;
  application_first_sessions: number;
  free_sessions: number;
  application_open_days: number;
  backup_warn_days?: number;     // default 7 (0 = off, 0..365)
}

/** public: "öffentlich" (in the notes PDF with "nur öffentliche Felder"); required: "Pflichtfeld" (empty = session not fully
 *  documented: list column, filter, dashboard; saving still works). Both false in older fields. */
export interface SessionField { id: Id; label: string; position: number; public: boolean; required: boolean;
  /** "Zeilen": height of the text editor in the session form (3 to 60; unset = 12). */
  rows?: number | null;
  field_type?: "text" | "select";
  options?: string[] }
/** key: one letter, unique (import, short lists); invoice_text: own paragraph on the invoice under the method. */
/** invoice_diagnosis: invoices from a session of this kind print the ICD-10 diagnosis as its own paragraph. */
/** name: the "Dienstleistung" on the invoice (several lines); label: "Bezeichnung", short name for lists and selects
 *  (one line, max 60 chars; empty in older kinds: show `kindLabel(k)`); counts_session: "zählt als Sitzung"
 *  (sitting_count / unit_total; true for older kinds). invoice_kind: "Abrechnung als", the kind of invoices from a
 *  session of this kind; kept readable for older data only, the UI neither shows nor edits it (0.2.2). counts / counts_session are
 *  only defaults for new sessions (each session has its own). */
export interface SessionKind {
  id: Id; name: string; label: string; counts: boolean; counts_session: boolean; position: number; key: string; invoice_text: string; invoice_diagnosis: boolean;
  invoice_kind: InvoiceKind;
  vat_rate: number;              // tenths of a percent (0..990; 0 = VAT-exempt)
  fee?: Money | null;            // optional fixed invoice amount for this kind (null = standard fee)
}
/** Units: up to two decimals (1.5, 1.25); the core sends whole ones as integers. Show with `formatUnits`. */
export type Units = number;
/** A session length to choose in the session form; fee null = fee per unit × units. Units (0.01–99.99) are unique. */
export interface SessionDuration { id: Id; units: Units; minutes: number; fee: Money | null; position: number }

export type MailTemplateKind = "invoice" | "reminder_1" | "reminder_2" | "reminder_3";

export interface MailTemplate {
  id: Id;
  name: string;
  kind?: MailTemplateKind;       // "invoice" (default) | "reminder_1" | "reminder_2" | "reminder_3"
  subject: string;
  body: string;
  body_cash: string;
  informal: boolean;
  is_default: boolean;           // exactly one per kind; saving one as default clears the others of the same kind
}

export interface Client {
  id: Id;
  first_name: string;
  last_name: string;
  title_pre: string;
  title_post: string;
  gender: "" | "F" | "M" | "N";
  salutation: string;
  email: string;
  street: string;
  zip_code: string;
  city: string;
  phone: string;
  occupation: string;
  birth_date: DateStr | null;
  svnr: string;                  // the first 4 digits; a longer one is cut on saving and gives the birth date if there is none
  insurer: string;
  diagnosis: string;             // comma-separated ICD-10 codes
  invoice_diagnosis: "" | "J" | "N";
  fee: Money | null;             // null = practice default_fee
  pays_cash: boolean;
  mail_template_id: Id | null;   // null = default template
  started_on: DateStr | "";      // typed or imported start; may be empty (the shown start is `start`)
  kuerzel: string;               // short code (anonymised lists, import matching); empty on save = from the name
  closed: boolean;               // "Abgeschlossen" (read: also true for an old end date from before 0.1.3)
  files: BlobRef[];              // attachments (`blob_put` with purpose "file")
  invoice_password: string;      // empty on save = generated by the core
  comment: string;               // "Kommentar" (max 2000 chars), list shows it as an icon with hover text
  medical_files: BlobRef[];      // "Ärztliche Bestätigung" as uploaded files (`blob_put` with purpose "file"); [] in older records
  medical_seen: boolean;         // "Ärztliche Bestätigung gesehen" (not uploaded); false in older records
  medical_seen_note?: string;    // optional note when/where the confirmation was seen (max 500 chars)
  client_info: string;           // "Informationen für Klient:in": free text, mailed as an AES-encrypted ZIP (`client_info_send`), max 20000 chars
  custom_fields: Record<Id, string>;
  created_at: string;
  // computed by the core (read-only)
  full_name?: string;
  svnr_full?: string;            // "1234 050390": the 4 digits with the birth date, as printed
  unit_fee?: Money;
  salutation_text?: string;      // ${anrede} as this client gets it
  session_count?: number;        // sessions that count as treatment
  sitting_count?: number;        // sessions whose kind "zählt als Sitzung" (a session without kind counts too)
  unit_total?: Units;            // sum of the units of those same sessions (decimal, e.g. 12.5)
  quota_approved?: number;       // sum of approved insurer quota sessions
  quota_covered?: number | null; // free_sessions + quota_approved (null when quota_approved === 0)
  quota_left?: number | null;    // remaining covered sessions (null when quota_approved === 0)
  quota_over?: number;           // sessions exceeding quota_covered (0 when none)
  start?: DateStr | null;        // start of therapy: earlier of started_on and the first counting session
  kuerzel_duplicate?: boolean;   // another client has the same short code
  last_date?: DateStr | null;    // last session of any kind; without sessions the date of the last invoice
  retention_over?: boolean;      // that is at least 10 years ago: the data has to be destroyed (`client_destroy`)
  medical?: boolean;             // a medical confirmation is there: uploaded or ticked as seen
  medical_uploaded?: boolean;    // a medical confirmation file is uploaded (labeled "Ärztliche Bestätigung" or legacy medical_files)
  video_links?: VideoLinks | null;   // signed meet.easyprax.at v2 links (therapist + client), null if none/expired
}

export interface VideoLinks { therapist: string; client: string; expires: string }

export interface SessionEntry { label: string; text: string }

export interface Session {
  id: Id;
  client_id: Id;
  date: DateStr;
  minutes: number | null;
  units: Units | null;            // 0.01–99.99, chosen from the session durations; read: whole units from minutes when not set
  kind_id: Id | null;
  // "zählt als Behandlung" / "zählt als Sitzung" of this session: prefilled from the kind, editable per session.
  // Read: always the value in force (the session's own, else its kind's for older sessions); save null = follow the kind.
  counts?: boolean | null;
  counts_session?: boolean | null;
  files: BlobRef[];              // attachments (`blob_put` with purpose "file")
  appointment_id?: Id | null;    // linked calendar appointment (set when created via Kalender -> "Sitzung dokumentieren")
  group_id?: Id | null;          // linked family / couple / group
  entries: Record<Id, SessionEntry>;   // key = SessionField id; label = heading when saved
  created_at: string;
  updated_at: string;
  // computed
  group_name?: string | null;
  kind_key?: string | null;      // key of the session's kind (shown in Nr. column when counts_session === false)
  nr?: number | null;            // running number within the client (1 = first sitting by date; null when counts_session === false), computed, never stored
  total_nr?: number | null;      // running number over all sittings (oldest = 1; null when counts_session === false), computed, never stored ("Lfd. Nr." in the list)
  missing_fields?: Id[];         // required session fields left empty (none = fully documented)
  invoice_id?: Id | null;        // the invoice made from this session (or, without one, an unlinked invoice of the same client and day)
  texts?: { label: string; text: string }[];   // current fields in order, then texts of deleted fields
}

export type InvoiceKind = "T" | "E" | "A";      // Psychotherapie, Erstgespräch, Ausfallhonorar
export type PaymentMethod = "U" | "B" | "K";    // Überweisung, Bar, Karte

export interface Invoice {
  id: Id;
  client_id: Id;
  number: number | null;         // null while a draft; YYYYnnn once final
  date: DateStr;
  kind: InvoiceKind;
  units: Units;                  // 0.01–999.99
  amount: Money;
  payment_method: PaymentMethod;
  due_on: DateStr | null;
  show_diagnosis: "" | "J" | "N";
  remarks: string;
  session_id: Id | null;
  paid_on: DateStr | null;
  last_paid_on: DateStr | null;
  finalized_at: string | null;   // set = final and locked; only paid_on may still change
  sent_at: string | null;
  sent_to: string;
  created_at: string;
  vat_rate: number;              // tenths of a percent (0..990; 0 = VAT-exempt)
  cancels_id: Id | null;         // on a Storno invoice: id of the cancelled original invoice
  cancel_reason: string;         // optional cancellation reason on a Storno invoice
  // Own print texts and switches (since 0.2.2, Stefan 2026-12-08: the invoice is self-contained): prefilled from the
  // session's kind when the invoice is made or its session changes, then only these count. null = older invoice
  // (prints with its session's kind as before; the form prefills them from `invoice_defaults`).
  service: string | null;        // "Dienstleistung auf Rechnung", several lines; empty = built-in wording of `kind`
  extra_text: string | null;     // "Zusatztext auf Rechnung" (variables, <b><i><u>)
  print_diagnosis: boolean | null;
  print_svnr: boolean | null;
  print_address: boolean | null; // street + postcode / town; the name always prints
  // computed
  net?: Money;
  vat?: Money;
  cancelled_by?: Id | null;      // id of the Storno invoice that cancelled this invoice
  service_label?: string | null; // for lists: first line of `service`, older invoices the session kind's label (null: name of `kind`)
  provisional_number?: number;   // what a draft would get now
  locked?: boolean;
  imported?: boolean;            // final from an import (no stored PDF): still editable, number stays
  cash?: boolean;
  is_open?: boolean;
  is_overdue?: boolean;          // open and past due: an extra badge on top of "offen" (no status of its own)
  status?: "entwurf" | "offen" | "bezahlt" | "bar" | "storno" | "storniert";
  not_sent?: boolean;            // final, but the mail failed: offer "Erneut senden"
  session_kind_label?: string | null;   // label of the linked session's kind (shown instead of the invoice kind)
  client_name?: string;          // "anonymisiert" once `anonymized`
  anonymized?: boolean;          // the client's data was destroyed: client_id is "", no PDF, no mail, no editing
  edited_at?: string | null;     // when the version that counts was made, if the final invoice was edited
  versions?: InvoiceVersion[];   // every version with its PDF (`blob_get`), the original first; [] = never edited
}

/** One version of a final invoice that was edited before it was sent; no PDF is ever overwritten (§ 131 BAO). */
export interface InvoiceVersion {
  id: Id;                        // the PDF's blob id
  at: string;                    // when it was finalised or edited
  current: boolean;              // the one that counts
  late: boolean;                 // made after the one that counts: another device had already sent the invoice
  sent: boolean;                 // went out by mail
}

export interface MailLog {
  id: Id;
  at: string;
  client_id: Id | null;
  invoice_id: Id | null;
  recipient: string;
  kind: "rechnung" | "test" | "info" | "invite" | "remind" | "cancel" | "video" | "reminder";
  subject: string;
  ok: boolean;
  error: string;
  copy: boolean;
  via: "" | "program";           // "program": handed to the user's mail program ("Als Mail öffnen")
}

/** Optional module "Supervisionen". The session is optional; a session deleted later reads as null (the supervision stays). */
export interface Supervision {
  id: Id;
  supervisor: string;            // required, max 200 chars
  date: DateStr;
  hours: Units;                  // 0.01–24, default 1
  session_id: Id | null;
  created_at: string;
  updated_at: string;
  // computed (read-only)
  session_date?: DateStr | null;
  client_id?: Id | null;         // client of the session
  client_name?: string | null;   // "Nachname Vorname"
}

/** Optional module "Ausbildungen". */
export interface Training {
  id: Id;
  title: string;                 // required, max 300 chars
  date: DateStr;
  remarks: string;               // max 5000 chars
  ects: Units | null;            // 0.01–1000; null = not given
  files: BlobRef[];              // attachments (`blob_put` with purpose "file")
  created_at: string;
  updated_at: string;
}

export type AppointmentLocation = "praxis" | "online" | "other";
export type AppointmentStatus = "planned" | "done" | "cancelled" | "no_show";

export interface Appointment {
  id: Id;
  client_id: Id | null;
  title: string;
  date: DateStr;
  start_time: string;            // "HH:MM" wall-clock
  minutes: number;
  location: AppointmentLocation;
  location_text: string;
  status: AppointmentStatus;
  group_id?: Id | null;
  note: string;                  // internal, never in ICS or mails
  series_id: Id | null;
  series_interval_weeks: number | null;
  created_at: string;
  updated_at: string;
  // computed
  end_time?: string;
  client_name?: string;
  client_kuerzel?: string;
  group_name?: string | null;
  label?: string;
  place?: string;
  overlaps?: Id[];
  session_id?: Id | null;
}

export interface MeetRoom {
  id: Id;
  title: string;
  expires: string;
  valid_days: number;
  created_at: string;
  expired?: boolean;
  therapist_link?: string;
  client_link?: string;
}

/** Payment reminder (Mahnung, levels 1..3). Created via `reminder_create`. */
export interface Reminder {
  id: Id;
  client_id: Id;
  invoice_id: Id;
  level: 1 | 2 | 3;
  date: DateStr;
  due_on: DateStr;
  fee: Money;
  body: string;
  sent_at: string | null;
  created_at: string;
  // computed
  title?: string;
  invoice_number?: number | null;
  total?: Money;
  client_name?: string;
}

export interface BookingCategory {
  id: Id;
  name: string;
  position: number;
}

export interface Booking {
  id: Id;
  kind: "A" | "E";               // Ausgabe / Zusatzeinnahme
  date: DateStr;
  amount: Money;
  text: string;
  category_id: Id | null;
  payment_method: PaymentMethod;
  vat_rate: number;              // tenths of a percent (0..990)
  number: number | null;         // optional invoice number ("E" only)
  receipt: BlobRef | null;
  recurring_id: Id | null;
  due_on: DateStr | null;
  created_at: string;
  // computed
  net?: Money;
  vat?: Money;
  category_name?: string | null;
}

export interface RecurringBooking {
  id: Id;
  kind: "A" | "E";
  amount: Money;
  text: string;
  category_id: Id | null;
  payment_method: PaymentMethod;
  vat_rate: number;
  interval: "M" | "Q" | "J";     // monatlich / vierteljährlich / jährlich
  start: DateStr;
  end: DateStr | null;
  booked_until: DateStr | null;
  created_at: string;
  // computed
  net?: Money;
  vat?: Money;
  category_name?: string | null;
  next_due?: DateStr | null;
}

export interface MileageRate {
  id: Id;
  valid_from: DateStr;
  rate: Money;
}

export interface Trip {
  id: Id;
  date: DateStr;
  start_time: string | null;
  end_date: DateStr | null;
  end_time: string | null;
  origin: string;
  destination: string;
  purpose: string;
  km: number;                    // tenths of a km (125 = 12.5 km)
  client_id: Id | null;          // internal only, never in XLSX/PDF
  per_diem: Money;               // Austrian Taggeld
  created_at: string;
  // computed
  rate?: Money;
  km_money?: Money;
  hours?: number | null;
  client_name?: string | null;
}

export type ReportKind = "ZB" | "BB" | "BF" | "SP" | "TB" | "BR";

export interface ReportTemplate {
  id: Id;
  kind: ReportKind;
  name: string;
  title: string;
  body: string;
  position: number;
  // computed
  kind_label?: string;
}

export interface Report {
  id: Id;
  client_id: Id;
  template_id: Id | null;
  kind: ReportKind;
  title: string;
  date: DateStr;
  recipient: string;
  body: string;
  finalized_at: string | null;
  created_at: string;
  updated_at: string;
  // computed
  locked?: boolean;
  has_pdf?: boolean;
  kind_label?: string;
  label?: string;
  client_name?: string;
}

export interface StatusCategory {
  id: Id;
  name: string;
  phrases: string[];
  position: number;
}

export interface StatusFinding {
  id: Id;
  client_id: Id;
  session_id: Id | null;
  date: DateStr;
  selections: Record<string, string[]>;
  text: string;
  created_at: string;
  updated_at: string;
}

export interface TestCatalogEntry {
  id: Id;
  name: string;
  position: number;
}

export interface TestResult {
  id: Id;
  client_id: Id;
  name: string;
  date: DateStr;
  scores: string;
  interpretation: string;
  created_at: string;
}

export type InsuranceInsurer = "OEGK" | "SVS" | "BVAEB" | "KFA" | "X";
export type AustrianLand = "" | "B" | "K" | "N" | "O" | "S" | "ST" | "T" | "V" | "W";

export interface InsuranceApplication {
  id: Id;
  client_id: Id;
  insurer: InsuranceInsurer;
  land: AustrianLand;
  insurer_name: string;
  kind: "E" | "F";               // Erstantrag / Folgeantrag
  requested: number | null;
  period_from: DateStr | "";
  period_to: DateStr | "";
  diagnosis: string;
  note: string;
  submitted_on: DateStr | "";
  approved_on: DateStr | "";
  rejected_on: DateStr | "";
  approved_sessions: number | null;
  approved_from: DateStr | "";
  approved_until: DateStr | "";
  created_at: string;
  // computed
  status?: "in Vorbereitung" | "eingereicht" | "bewilligt" | "abgelehnt";
  is_pending?: boolean;
  insurer_label?: string;
  kind_label?: string;
  client_name?: string;
}

export interface ApprovedQuota {
  id: Id;
  client_id: Id;
  sessions: number;
  approved_on: DateStr;
  note: string;
  application_id: Id | null;
  created_at: string;
}

export interface InsurerForm {
  id: Id;
  title: string;
  file: BlobRef;
  uploaded_at: string;
}

export interface WaitlistEntry {
  id: Id;
  first_name: string;
  last_name: string;
  phone: string;
  email: string;
  insurer: string;
  note: string;
  priority: number;
  created_at: string;
}

export type ClientGroupKind = "paar" | "familie" | "gruppe";

export interface ClientGroup {
  id: Id;
  name: string;
  kind: ClientGroupKind;
  member_ids: Id[];
  note: string;
  created_at: string;
  // computed
  member_names?: string[];
  kind_label?: string;
}

export interface ClientField {
  id: Id;
  label: string;
  multiline: boolean;
  position: number;
}

export type ClientEventKind = "notiz" | "telefonat" | "mail" | "sonstiges";

export interface ClientEvent {
  id: Id;
  client_id: Id;
  date: DateStr;
  kind: ClientEventKind;
  title: string;
  note: string;
  created_at: string;
  // computed
  kind_label?: string;
}

export interface SmtpDetection {
  found: boolean;
  host: string;
  port: number;
  security: "starttls" | "tls";
  user: string;
  provider: string;
  source: "known" | "autoconfig" | "probe" | "none";
  hint: string;
}

export interface BackupStatus {
  last_backup: string | null;
  due: boolean;
  warn_days?: number;
  sync_active?: boolean;
  auto_backup_enabled?: boolean;
  last_auto_backup?: string | null;
  last_cloud_backup?: string | null;
  local_count?: number;
  retention?: string;
}
export interface AutoBackupEntry { date: DateStr; size: number; local: boolean; cloud: boolean }
export interface BackupListResult { backups: AutoBackupEntry[]; sync_active: boolean; cloud_available: boolean }
export interface AutoBackupRunResult { date: DateStr; size: number; records: number; blobs: number; missing_blobs: number; last_backup: string; cloud_uploaded: boolean; local_pruned: string[]; cloud_pruned: string[] }
export interface BackupResult { size: number; records: number; blobs: number; missing_blobs: number; last_backup: string }
export interface ExportResult { files: number; missing: string[] }
export interface ReminderDue { id: Id; client_id: Id; client_name: string; email: string; date: DateStr; start_time: string; minutes: number }
export interface VideoStatus { enabled: boolean; key_registered: boolean; server_denied?: boolean; meet_url: string }

export interface FinanceTotals {
  invoices: Money;
  extra: Money;
  income: Money;
  expenses: Money;
  result: Money;
}

export interface FinanceMonth {
  month: number;
  invoices: Money;
  extra: Money;
  income: Money;
  expenses: Money;
  result: Money;
}

export interface FinanceRateRow {
  rate: number;                  // tenths of a percent
  count: number;
  net: Money;
  vat: Money;
  gross: Money;
}

export interface FinanceTripsSummary {
  count: number;
  km_tenths: number;
  km_money: Money;
  per_diem: Money;
  after_trips: Money;
  over_limit: boolean;
}

export interface FinanceSummary {
  year: number;
  months: FinanceMonth[];
  total: FinanceTotals;
  trips: FinanceTripsSummary;
  income_rates: FinanceRateRow[];
  expense_rates: FinanceRateRow[];
  years: number[];
}

export interface FinanceVatQuarter {
  quarter: number;
  rates: FinanceRateRow[];
  net_sum: Money;
  vat_sum: Money;
  gross_sum: Money;
  expense_rates: FinanceRateRow[];
  expense_net_sum: Money;
  expense_vat_sum: Money;
  expense_gross_sum: Money;
  payable_vat: Money;
}

export interface FinanceVat {
  year: number;
  by_payment: boolean;
  quarters: FinanceVatQuarter[];
  rates: FinanceRateRow[];
  net_sum: Money;
  vat_sum: Money;
  gross_sum: Money;
  expense_rates: FinanceRateRow[];
  expense_net_sum: Money;
  expense_vat_sum: Money;
  expense_gross_sum: Money;
  payable_vat: Money;
}

export interface BankPreviewRow {
  line: number;
  date: DateStr;
  text: string;
  kind: "A" | "E";
  amount: Money;
  signed_amount: number;
  category_id: Id | null;
  invoice_match: number | null;
  duplicate: boolean;
  importable: boolean;
  checked: boolean;
  message: string;
}

export interface BankPreview {
  header: string[];
  text_column: number;
  amount_column: number;
  date_column: number;
  partner_column: number;
  rows: BankPreviewRow[];
  problems: string[];
  ok: number;
  importable: number;
  truncated: boolean;
}

export interface BankImportRow {
  kind?: "A" | "E";
  date: DateStr;
  amount: Money;
  text: string;
  category_id?: Id | null;
  payment_method?: PaymentMethod;
  vat_rate?: number;
}

export interface ReportPrefill {
  kind: ReportKind;
  title: string;
  date: DateStr;
  recipient: string;
  body: string;
}

export interface ReportReminderItem {
  client_id: Id;
  client_name: string;
  text: string;
  urgent: boolean;
  action: string;
  kind: "pending" | "expiring" | "quota" | "first";
  application_id: Id | null;
}

export interface ReportsReminders {
  items: ReportReminderItem[];
}

export interface ChronologyItem {
  date: DateStr;
  kind: string;
  title: string;
  detail: string;
  ref_type: RecordType;
  ref_id: Id;
}

export interface ChronologyResult {
  items: ChronologyItem[];
}

export interface RecordTypes {
  practice: Practice;
  session_field: SessionField;
  session_kind: SessionKind;
  session_duration: SessionDuration;
  mail_template: MailTemplate;
  client: Client;
  session: Session;
  invoice: Invoice;
  reminder: Reminder;
  appointment: Appointment;
  meet_room: MeetRoom;
  mail_log: MailLog;             // read-only for the UI
  supervision: Supervision;
  training: Training;
  booking_category: BookingCategory;
  booking: Booking;
  recurring_booking: RecurringBooking;
  mileage_rate: MileageRate;
  trip: Trip;
  report_template: ReportTemplate;
  report: Report;
  status_category: StatusCategory;
  status_finding: StatusFinding;
  test_catalog_entry: TestCatalogEntry;
  test_result: TestResult;
  insurance_application: InsuranceApplication;
  approved_quota: ApprovedQuota;
  insurer_form: InsurerForm;
  waitlist_entry: WaitlistEntry;
  client_group: ClientGroup;
  client_field: ClientField;
  client_event: ClientEvent;
}
export type RecordType = keyof RecordTypes;

// ---------- app state, setup, devices, sync ----------

export interface AppState {
  stage: "new" | "setup_pending" | "locked" | "unlocked";
  practice_name: string;         // "" until unlocked
  device_label: string;
  version: string;
  auto_lock_minutes: number;
}

export interface RecoveryInfo {
  practice_id: Id;
  groups: string[];              // 14 groups of 4 characters
  confirm: number[];             // 0-based indexes of the 2 groups the user must re-type
}

export interface Device {
  id: Id;
  label: string;
  role: "admin" | "member";
  this_device: boolean;
  added_at: string;
  revoked: boolean;
  version: string;               // app version it last synced with; "" = before 0.3
  outdated: boolean;             // has to update first, the sync server refuses it
}

export interface SyncStatus {
  server_url: string;            // "" = sync off
  state: "off" | "idle" | "syncing" | "offline" | "error";
  error: string;                 // German, for display
  last_sync: string | null;
  pending: number;               // local changes not yet pushed
  devices: number;
  epoch?: number;                // current practice key epoch (1, 2, …)
  update_needed: boolean;        // changes from a newer app version are waiting
  outdated: string[];            // labels of other devices that still have to update
}

export interface PairingOffer { code: string; qr_svg: string; expires_at: string }
export interface PairingState { state: "waiting" | "confirm" | "done" | "expired"; check_number: string }

export interface DiskWarning {
  kind: "root" | "home" | "data" | "swap" | "hibernation";
  title: string;                 // German
  detail: string;                // German, what to do
}
export interface DiskCheck { warnings: DiskWarning[]; acknowledged: boolean; supported: boolean }

/** Data import (Einstellungen → Datenimport): clients, or sessions / old invoices matched to existing clients by Kürzel, name or e-mail.
 *  Every row that can become a record comes in; values that don't fit are left out (warning). Errors = row skipped. */
export type ImportKind = "clients" | "sessions" | "invoices";
/** sessions: notes "field:<session field id>"; "nr" = running number of the session within its client (computed, as
 *  `Session.nr` before the import), used only with overwrite. `required` follows `overwrite`: with it only the identifying
 *  column (clients "kuerzel", or last + first name without a Kürzel column; invoices "number"; sessions "client" + "nr",
 *  or "date" without a Nr. column). A row that finds nothing then needs the usual required values to become a new record. */
export interface ImportField { name: string; label: string; required: boolean }
export interface ImportRow {
  line: number;                      // line in the source, header = 1
  values: Record<string, string>;    // field name -> value as it will be stored (dates ISO, amounts "90.00"; client: matched name)
  errors: string[];                  // the row is skipped
  warnings: string[];                // the row comes in, a value left out or changed
  fields: string[];                  // field names (columns) with an error or warning in this row
  update: boolean;                   // overwrites an existing record (only with overwrite)
}
export interface ImportPreview {
  kind: ImportKind;
  header: string[];
  mapping: (string | null)[];        // per header column: field name or null (left out)
  fields: ImportField[];
  rows: ImportRow[];
  problems: string[];                // whole-table problems (no rows, a required column missing)
  ok: number;
  updated: number;                   // of ok: rows that overwrite an existing record
  failed: number;
  truncated: boolean;                // more than 5000 rows: the rest is cut off
}
export interface ImportResult { created: number; updated: number; skipped: number; truncated: boolean }
/** Sessions and invoices: which client column the import reads (default Kürzel). */
export type ImportMatchBy = "kuerzel" | "name" | "email";
/** Payment import (Rechnungen → Zahlungen importieren): one line per bank booking. status: match, differs (amount),
 *  paid (already), several (numbers), double (invoice twice in the paste), not_found. Nothing of the text is stored. */
export type PaymentStatus = "match" | "differs" | "paid" | "several" | "double" | "not_found";
export interface PaymentRow {
  line: number;
  text: string;
  status: PaymentStatus;
  invoice_id: Id | "";
  number: number | null;
  client: string;
  amount: Money | "";            // of the invoice
  booked_amount: string;         // from the bank column (signed), "" without one
  paid_on: DateStr;              // booking date, else today (never in the future)
  importable: boolean;           // an open invoice, not twice
  checked: boolean;              // pre-ticked: match only
  message: string;
}
export interface PaymentPreview {
  header: string[];
  column: number;                // chosen reference / amount / date column (-1 = none)
  amount_column: number;
  date_column: number;
  rows: PaymentRow[];
  problems: string[];
  ok: number;                    // pre-ticked rows
  importable: number;
  truncated: boolean;
}
export interface WordFolder { folder: string; files: number; old_format: number }
export interface WordRow {
  file: string;
  kuerzel: string;
  client: string;                // full name of the matched client, else ""
  date: DateStr | "";
  chars: number;
  snippet: string;               // first words of the text
  action: "new" | "fill" | "";   // new session / text into an existing session of that day / skipped
  errors: string[];
  warnings: string[];
}
export interface WordPreview { folder: string; rows: WordRow[]; problems: string[]; ok: number; failed: number; truncated: boolean }
export interface WordResult { created: number; filled: number; skipped: number }

/** Einstellungen → Daten löschen: what `delete_all_data` removed. Final invoices are never deleted (§ 132 BAO, merge
 *  rule), so they and their clients stay and are counted as kept. */
export interface DeleteAllResult {
  clients: number; sessions: number; invoices: number; mail_log: number;
  supervisions: number; trainings: number;
  kept_clients: number; kept_invoices: number;
  settings: boolean;             // the practice settings were reset as well
}

/** "Daten vernichten": what `client_destroy` removed; `invoices` = final ones, kept anonymised. */
export interface DestroyResult { sessions: number; invoices: number; drafts: number; mail_log: number }

export interface InvoiceDefaults {
  date: DateStr; kind: InvoiceKind; units: Units; amount: Money; payment_method: PaymentMethod; due_on: DateStr | null;
  vat_rate: number;
  // prefill from the session's kind (without a session: built-in wording of `kind`)
  service: string; extra_text: string; print_diagnosis: boolean; print_svnr: boolean; print_address: boolean;
}

export interface MailPreview { to: string; subject: string; body: string; attachment: string; uses_invoice_pdf?: boolean }

// ---------- self-update (handled by the Tauri shell, src-tauri/src/update.rs, not by the core) ----------

export type UpdateChannel = "stable" | "rc";
export interface UpdateInfo {
  version: string;               // "0.2.0" or "0.2.0-rc.1" (only on the rc channel)
  prerelease: boolean;           // an rc (test version)
  notes: string;                 // release notes from latest.json, German, plain text (lines starting with "- " are a list)
  date: DateStr | null;
  installable: boolean;          // false: .deb or dev build, the user installs the new package by hand
}
export interface UpdateCheck { current: string; channel: UpdateChannel; available: UpdateInfo | null }
export interface UpdateStatus {
  phase: "idle" | "downloading" | "installing" | "error";
  downloaded: number;            // bytes so far
  total: number | null;          // bytes, if the server said
  error: string;                 // German, when phase is "error"
}

// ---------- commands ----------

export interface Commands {
  // state and vault
  app_state: { args: {}; result: AppState };
  /** Start setup: makes vault, keys and the recovery key; nothing counts until `setup_confirm`. */
  setup_begin: { args: { practice_name: string; passphrase: string; device_label: string }; result: RecoveryInfo };
  /** The recovery key again while stage is "setup_pending" (after a restart in the middle of setup). */
  setup_info: { args: {}; result: RecoveryInfo };
  setup_recovery_sheet: { args: {}; result: { pdf: string } };
  setup_confirm: { args: { answers: Record<number, string> }; result: AppState };
  setup_cancel: { args: {}; result: AppState };
  unlock: { args: { passphrase: string }; result: AppState };
  lock: { args: {}; result: AppState };
  change_passphrase: { args: { old: string; new: string }; result: {} };
  passphrase_strength: { args: { passphrase: string }; result: { score: 0 | 1 | 2 | 3 | 4; ok: boolean; hint: string } };
  set_auto_lock: { args: { minutes: number }; result: AppState };
  /** The UI calls this on user activity (at most once a minute) to push back the auto-lock. */
  touch: { args: {}; result: {} };

  // records
  list: { args: { type: RecordType; client_id?: Id; filter?: "active" | "ended" | "open" | "overdue" | "draft" }; result: unknown[] };
  get: { args: { type: RecordType; id?: Id }; result: unknown };
  /** Without id: create. `fields` may be partial on update. Answers the stored record. */
  save: { args: { type: RecordType; id?: Id; fields: Record<string, unknown> }; result: unknown };
  remove: { args: { type: RecordType; id: Id }; result: {} };
  /** purpose "file": an attachment, up to 20 MB; otherwise an image (logo, signature), up to 5 MB. */
  blob_put: { args: { name: string; mime: string; data: string; purpose?: "file" }; result: BlobRef };
  blob_get: { args: { id: Id }; result: { data: string; mime: string; name: string } };

  // data import (CSV file text or rows pasted from Excel; mapping omitted = guessed from the headers)
  /** Checks every row by the rules of the forms; writes nothing. */
  /** overwrite: existing clients (same name) and sessions (same client, same day) are updated instead of skipped; final invoices never. */
  import_preview: { args: { kind: ImportKind; text: string; mapping?: (string | null)[]; match_by?: ImportMatchBy; overwrite?: boolean }; result: ImportPreview };
  /** All rows in one transaction, or nothing (error code "invalid" when any row has an error). */
  import_run: { args: { kind: ImportKind; text: string; mapping?: (string | null)[]; match_by?: ImportMatchBy; overwrite?: boolean }; result: ImportResult };
  /** Pasted bank lines → which open invoice each pays (writes nothing). Columns column, amount_column, date_column: index, -1 = none, absent = guessed. */
  payment_preview: { args: { text: string; column?: number; amount_column?: number; date_column?: number }; result: PaymentPreview };
  /** Marks the ticked invoices paid, all or none (each must still be open, date not in the future). */
  payment_run: { args: { rows: { id: Id; paid_on: DateStr }[] }; result: { paid: number } };
  // Word files → session field. The shell opens the folder dialog and sets `path` (the page never names a path).
  import_word_folder: { args: {}; result: WordFolder };
  import_word_preview: { args: { pattern: string; field_id: Id }; result: WordPreview };
  import_word_run: { args: { pattern: string; field_id: Id }; result: WordResult };
  /** Deletes every client, session, draft invoice and mail-log entry (synced as deletions); `settings` also resets
   *  session fields/kinds/durations, mail templates and the practice record (name kept). `confirm` must be "ALLES LÖSCHEN". */
  delete_all_data: { args: { confirm: string; settings?: boolean }; result: DeleteAllResult };
  /** "Daten vernichten": deletes the client with sessions, files, drafts and mail log on every synced device, for good;
   *  final invoices stay anonymised, without PDF. Only when `retention_over` (else error "retention"). `confirm` must be
   *  "VERNICHTEN". With a sync server it needs a connection (error "offline"). */
  client_destroy: { args: { client_id: Id; confirm: string }; result: DestroyResult };

  // invoices
  invoice_defaults: { args: { client_id: Id; session_id?: Id; kind?: InvoiceKind; units?: Units }; result: InvoiceDefaults };
  /** The PDF as the client would get it, unencrypted, for the preview (draft: built fresh; final: the stored one). */
  invoice_pdf: { args: { id: Id }; result: { pdf: string; filename: string } };
  /** Subject and text from the client's template, the signature already appended: what the send dialog shows and edits. */
  invoice_mail_preview: { args: { id: Id }; result: MailPreview };
  /** "Bearbeiten" on a final invoice: a new version with its own PDF, the earlier ones stay (`versions`). Client, session,
   *  number and year stay. Error "already_sent" once it was sent or handed to the mail program. Imported: `save`. */
  invoice_edit: { args: { id: Id; fields: Record<string, unknown> }; result: Invoice };
  /** Final without mail ("Ohne E-Mail abschließen"). */
  invoice_finalize: { args: { id: Id }; result: Invoice };
  /** Creates a finalized Storno invoice cancelling a finalized non-Storno invoice. */
  invoice_cancel: { args: { id: Id; reason?: string }; result: Invoice };
  /** Finalise if still a draft, then send the encrypted PDF by mail; also "Erneut senden". subject + body (both or
   *  neither): the dialog's edited text, for this mail only (taken as is: it already carries the signature).
   *  An invoice already sent: error "already_sent" unless `again` (the UI asks first); every send is logged,
   *  sent_at/sent_to name the latest. */
  invoice_send: { args: { id: Id; again?: boolean; subject?: string; body?: string }; result: Invoice };
  /** "Als Mail öffnen": finalise if still a draft and hand the mail to the user's mail program: from = sender_email,
   *  to, subject, text with signature, the encrypted PDF attached (the app keeps no copy in a normal folder).
   *  Counts as sent; `again` as invoice_send. Error "unsupported" = no supported mail program (or the browser),
   *  checked before finalising; "mail_program" = final, but the program did not open. */
  invoice_mail_open: { args: { id: Id; again?: boolean }; result: Invoice };
  invoice_set_paid: { args: { id: Id; paid_on: DateStr | null }; result: Invoice };
  /** Saves the PDF where the user chooses: the shell opens the save dialog itself (the UI never passes a path);
   *  `filename` is only the suggested name. Error code "cancelled" = dialog closed, show nothing. */
  invoice_export: { args: { id: Id; filename: string; encrypted: boolean }; result: {} };
  // reminders (Zahlungserinnerungen)
  reminder_create: { args: { invoice_id: Id; fee?: Money | null; due_on?: DateStr | null; body?: string | null }; result: Reminder };
  reminder_pdf: { args: { id: Id }; result: { pdf: string; filename: string } };
  reminder_export: { args: { id: Id; filename?: string }; result: {} };
  reminder_mail_preview: { args: { id: Id }; result: MailPreview };
  reminder_send: { args: { id: Id; mode?: "smtp" | "program"; subject?: string; body?: string }; result: Reminder };
  reminder_mail_open: { args: { id: Id }; result: Reminder };
  /** Saves an attached file where the user chooses (the shell's save dialog; `filename` only a suggestion). */
  file_export: { args: { id: Id; filename: string }; result: {} };
  /** "Sitzungsprotokolle": all session notes of a client as a PDF, oldest first (built in memory, not stored). */
  client_notes_pdf: { args: { client_id: Id; public_only: boolean }; result: { pdf: string; filename: string } };
  /** The same PDF saved where the user chooses (the shell's save dialog; error code "cancelled" = closed). */
  client_notes_export: { args: { client_id: Id; public_only: boolean; filename: string }; result: {} };
  /** "Zeitbestätigung erstellen": PDF on the letterhead with stamp/signature (client name, date, time from `start` + the
   *  session's minutes, or the length alone; never diagnosis or treatment), stored as a new file of the session.
   *  start: "HH:MM" or "" (error "invalid" otherwise). Answers the saved session, the new file and the PDF (base64). */
  session_time_confirmation: { args: { session_id: Id; start?: string }; result: { session: Session; file: BlobRef; pdf: string } };
  /** "Informationen für Klient:in" as the PDF that goes into the ZIP (preview; error "invalid" when the text is empty). */
  client_info_pdf: { args: { client_id: Id }; result: { pdf: string; filename: string } };
  /** Sends the information as an AES-256 ZIP (password = invoice password) over the practice's SMTP, like an invoice;
   *  mail log kind "info". Errors as invoice_send: "no_email", "smtp_not_configured", "smtp_failed", "invalid". */
  client_info_send: { args: { client_id: Id }; result: { to: string } };
  /** "Als Mail öffnen": the encrypted ZIP attached in the mail program (as invoice_mail_open). */
  client_info_mail_open: { args: { client_id: Id }; result: { to: string } };
  /** Leistungsnachweis PDF (no prices/amounts) as base64 + session count. */
  client_statement_pdf: { args: { client_id: Id; from?: DateStr | null; to?: DateStr | null; all_sessions?: boolean; insurer?: boolean; diagnosis_titles?: Record<string, string> }; result: { pdf: string; filename: string; count: number } };
  client_statement_export: { args: { client_id: Id; from?: DateStr | null; to?: DateStr | null; all_sessions?: boolean; insurer?: boolean; diagnosis_titles?: Record<string, string>; filename?: string }; result: { count: number } };
  copy_invoice_password: { args: { client_id: Id }; result: {} };   // clipboard, cleared after 60 s
  smtp_test: { args: { to: string }; result: {} };
  smtp_detect: { args: { email: string }; result: SmtpDetection };
  spellcheck_check: { args: { text: string }; result: { errors: { word: string; start: number; end: number; suggestions: string[] }[] } };
  spellcheck_autocorrect: { args: { word: string }; result: { replacement: string | null } };

  // finance
  finance_summary: { args: { year?: number }; result: FinanceSummary };
  finance_vat: { args: { year?: number; by_payment?: boolean }; result: FinanceVat };
  finance_book_recurring: { args: { until?: DateStr }; result: { created: number } };
  finance_next_income_number: { args: { year?: number }; result: { number: number } };
  finance_export_xlsx: { args: { year?: number; filename?: string }; result: {} };
  finance_trips_pdf: { args: { year?: number }; result: { pdf: string; filename: string } };
  finance_trips_export: { args: { year?: number; filename?: string }; result: {} };
  finance_bank_preview: { args: { text: string; text_column?: number; amount_column?: number; date_column?: number; partner_column?: number }; result: BankPreview };
  finance_bank_import: { args: { rows: BankImportRow[] }; result: { imported: number } };

  // reports, status psychicus, insurer applications & reminders
  report_prefill: { args: { client_id: Id; template_id?: Id | null; kind?: ReportKind | null; date?: DateStr | null; from?: DateStr | null; to?: DateStr | null; day?: DateStr | null; time_from?: string | null; time_to?: string | null; status_id?: Id | null; diagnosis_titles?: Record<string, string> }; result: ReportPrefill };
  report_finalize: { args: { id: Id }; result: Report };
  report_pdf: { args: { id: Id }; result: { pdf: string; filename: string } };
  report_export: { args: { id: Id; filename?: string }; result: {} };
  status_compose: { args: { selections: Record<string, string[]> }; result: { text: string } };
  application_pdf: { args: { id: Id; diagnosis_titles?: Record<string, string> }; result: { pdf: string; filename: string } };
  application_export: { args: { id: Id; diagnosis_titles?: Record<string, string>; filename?: string }; result: {} };
  reports_reminders: { args: { today?: DateStr }; result: ReportsReminders };

  // waitlist, chronology & notes text
  waitlist_convert: { args: { id: Id }; result: Client };
  waitlist_reorder: { args: { ids: Id[] }; result: WaitlistEntry[] };
  client_chronology: { args: { client_id: Id }; result: ChronologyResult };
  client_notes_text: { args: { client_id: Id }; result: { text: string } };

  // sync and devices
  sync_status: { args: {}; result: SyncStatus };
  sync_configure: { args: { server_url: string; access_code?: string }; result: SyncStatus };  // access_code: only for a new practice on a server that requires one (error code "access_code")
  sync_now: { args: {}; result: SyncStatus };
  /** Replaces server history with a fresh encrypted snapshot of live records and drops unreferenced blobs (GDPR Art. 17). */
  sync_compact: { args: {}; result: { seq: number; dropped_envelopes: number; dropped_blobs: number } };
  devices: { args: {}; result: Device[] };
  device_rename: { args: { id: Id; label: string }; result: {} };
  /** Revokes another active device and rotates the practice key to epoch + 1 (needs recovery key). */
  device_revoke: { args: { id: Id; recovery_key: string }; result: { epoch: number } };
  /** Rotates the practice key to epoch + 1 without removing a device (needs recovery key). */
  rotate_key: { args: { recovery_key: string }; result: { epoch: number } };
  /** GDPR Art. 15/20 ZIP export (whole practice or one client); asks device passphrase again; shell picks path. */
  export_data: { args: { client_id?: Id; passphrase: string; filename?: string }; result: ExportResult };
  backup_status: { args: {}; result: BackupStatus };
  /** Creates an encrypted `.easyprax` backup file; shell picks path. */
  backup_create: { args: { filename?: string }; result: BackupResult };
  /** Lists daily auto-backup snapshots (local + Sync cloud). */
  backup_list: { args: {}; result: BackupListResult };
  /** Saves a historical auto-backup snapshot (local or Sync cloud) to disk; shell picks path. */
  backup_download: { args: { date: DateStr; filename?: string }; result: { date: DateStr; size: number } };
  /** Runs a daily auto-backup + cloud upload + GFS prune immediately (Sync practices). */
  backup_auto_run: { args: {}; result: AutoBackupRunResult };
  /** Restores a practice offline from `.easyprax` + recovery key; shell picks path (or browser passes base64 `data`). */
  backup_restore: { args: { path?: string; data?: string; recovery_key: string; passphrase: string; device_label: string }; result: AppState };
  /** Creates/updates single appointment or recurring series (`scope`: "one" | "following"). */
  appointment_save_series: { args: { id?: Id; fields: Partial<Appointment>; scope?: "one" | "following"; repeat?: { interval_weeks: number; count?: number; until?: DateStr } }; result: Appointment[] };
  appointment_remove_series: { args: { id: Id; scope?: "one" | "following" }; result: { removed: number } };
  calendar_ics: { args: { id?: Id; from?: DateStr; to?: DateStr; names?: "none" | "initials" | "full" }; result: { ics: string; filename: string; count: number } };
  calendar_export: { args: { id?: Id; from?: DateStr; to?: DateStr; names?: "none" | "initials" | "full"; filename?: string }; result: { count: number } };
  appointment_mail_preview: { args: { id: Id; kind: "invite" | "remind" | "cancel" }; result: MailPreview };
  appointment_mail_send: { args: { id: Id; kind: "invite" | "remind" | "cancel"; subject?: string; body?: string; mode?: "smtp" | "program" }; result: { to: string } };
  calendar_reminders_due: { args: {}; result: ReminderDue[] };
  calendar_reminders_send: { args: { ids?: Id[] }; result: { sent: number; failed: number; errors: string[] } };
  video_status: { args: {}; result: VideoStatus };
  video_client_create: { args: { client_id: Id }; result: VideoLinks & { key_registered: boolean; server_denied?: boolean } };
  video_client_remove: { args: { client_id: Id }; result: {} };
  video_client_send: { args: { client_id: Id; mode?: "smtp" | "program" }; result: { to: string } };
  video_room_create: { args: { title: string; days: 7 | 30 | 90 | 365 }; result: MeetRoom };
  video_room_remove: { args: { id: Id }; result: {} };
  video_rotate_key: { args: {}; result: { key_registered: boolean; server_denied?: boolean } };
  /** Opens a meet.easyprax.at video link in the system browser (shell strictly checks prefix). */
  open_meet: { args: { url: string }; result: Record<string, never> };
  /** On a device that is already set up: show the code for a new device. */
  pairing_start: { args: {}; result: PairingOffer };
  pairing_state: { args: {}; result: PairingState };
  pairing_confirm: { args: { accept: boolean }; result: PairingState };
  /** Drops a running pairing, on the offering or on the joining device (the joining device is back to stage "new"). */
  pairing_cancel: { args: {}; result: {} };
  /** On the new device (stage "new"): join with the code; then poll `pairing_state` until "done". */
  pairing_join: { args: { server_url: string; code: string; passphrase: string; device_label: string }; result: PairingState };
  /** On a new device with the recovery sheet. */
  recover: { args: { server_url: string; practice_id?: Id; recovery_key: string; passphrase: string; device_label: string }; result: AppState };
  /** Typing aid: takes the groups typed so far; `bad_group` = 0-based index of the first invalid or missing group, null when all 14 are there and the checksum fits (`ok`). */
  recovery_key_check: { args: { recovery_key: string }; result: { ok: boolean; bad_group: number | null } };

  // device security
  disk_check: { args: {}; result: DiskCheck };
  disk_check_ack: { args: {}; result: DiskCheck };

  // self-update (any stage; failures throw code "update_failed")
  /** Asks the releases server; remembers what it found for `update_install`. */
  /** Opens https://www.easyprax.at in the system browser (the shell; fixed address, no argument). */
  open_website: { args: {}; result: Record<string, never> };
  open_support: { args: {}; result: Record<string, never> };
  open_release_notes: { args: { version: string }; result: Record<string, never> };
  update_check: { args: {}; result: UpdateCheck };
  /** Starts download + signature check; then locks the vault, installs and restarts the app. Poll `update_status`. */
  update_install: { args: {}; result: {} };
  update_status: { args: {}; result: UpdateStatus };
  /** This device's update channel: file `channel` in the app data dir (`rc` = also test versions), default stable. */
  update_channel: { args: {}; result: { channel: UpdateChannel } };
  update_channel_set: { args: { channel: UpdateChannel }; result: { channel: UpdateChannel } };

  // dictation (Tauri shell + crate easyprax-speech; types in dictation.ts). Audio never leaves the device.
  dictation_models: { args: {}; result: DictationModels };
  /** Starts the download of a model in the background (pinned URL + SHA-256); poll `dictation_models`. */
  dictation_download: { args: { model: string }; result: DictationModels };
  dictation_download_cancel: { args: {}; result: DictationModels };
  dictation_delete: { args: { model: string }; result: DictationModels };
  dictation_select: { args: { model: string }; result: DictationModels };
  /** Opens the microphone (unlocked only); errors "no_model", "no_microphone", "busy", "cpu". */
  dictation_start: { args: {}; result: DictationState };
  /** Ends the recording, transcribes in the background; poll `dictation_state` until "done" / "error". */
  dictation_stop: { args: {}; result: DictationState };
  /** Stops recording or transcription and wipes audio and text. */
  dictation_cancel: { args: {}; result: DictationState };
  dictation_state: { args: {}; result: DictationState };
}

export interface ApiError { code: string; message: string }   // message is German, ready to show

const inTauri = typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;

// Development only (`npm run smoke:core`): a build made with VITE_CORE_BRIDGE=http://127.0.0.1:<port> talks to the
// real core through `easyprax-bridge` instead of the mock. `?bridge=<port>` picks another instance (second device).
const bridgeBase: string = import.meta.env.VITE_CORE_BRIDGE ?? "";

async function bridgeCall(cmd: string, args: unknown): Promise<unknown> {
  const port = new URLSearchParams(window.location.search).get("bridge");
  const base = port ? bridgeBase.replace(/:\d+$/, ":" + port) : bridgeBase;
  const headers = { "X-Bridge-Token": import.meta.env.VITE_CORE_BRIDGE_TOKEN ?? "" };
  const res = await fetch(base + "/core", { method: "POST", headers, body: JSON.stringify({ cmd, args }) });
  const answer = await res.json();
  if (answer.err) throw answer.err;
  return answer.ok;
}

export async function call<C extends keyof Commands>(cmd: C, args: Commands[C]["args"]): Promise<Commands[C]["result"]> {
  if (!inTauri && bridgeBase) return bridgeCall(cmd, args) as Promise<Commands[C]["result"]>;
  if (!inTauri) return mockCall(cmd, args) as Promise<Commands[C]["result"]>;
  return invoke("core", { cmd, args }) as Promise<Commands[C]["result"]>;
}

export function list<T extends RecordType>(type: T, opts: Omit<Commands["list"]["args"], "type"> = {}): Promise<RecordTypes[T][]> {
  return call("list", { type, ...opts }) as Promise<RecordTypes[T][]>;
}
export function get<T extends RecordType>(type: T, id?: Id): Promise<RecordTypes[T]> {
  return call("get", { type, id }) as Promise<RecordTypes[T]>;
}
export function save<T extends RecordType>(type: T, fields: Partial<RecordTypes[T]>, id?: Id): Promise<RecordTypes[T]> {
  return call("save", { type, id, fields: fields as Record<string, unknown> }) as Promise<RecordTypes[T]>;
}
export function remove(type: RecordType, id: Id): Promise<{}> {
  return call("remove", { type, id });
}

// PROPOSED: (by the UI) accepted and now part of the contract above: `setup_info`, `pairing_cancel`,
// `Client.salutation_text`, `recovery_key_check` on partial keys, optional `recover.practice_id`. Still open:
//
// - `invoice_send` failing after finalisation: the UI reads the invoice again after every failed action, so it
//   relies on `not_sent: true` being set whenever the error left a final invoice behind (design section 9).
