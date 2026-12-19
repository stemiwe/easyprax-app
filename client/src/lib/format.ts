// Formatting and parsing for money, dates and small display helpers. Money is stored as a decimal string with a
// dot ("90.00") and shown and typed with a comma ("90,00 €"); dates are stored "YYYY-MM-DD" and shown dd.mm.yyyy.

/** "90.5" -> "90,50", "30295" -> "30.295,00" (dot between thousands); anything that is no number -> "". */
export function formatMoney(value: string | number | null | undefined): string {
  if (value === null || value === undefined || value === "") return "";
  const n = typeof value === "number" ? value : Number(value);
  if (!Number.isFinite(n)) return "";
  const neg = n < 0;
  const cents = Math.round(Math.abs(n) * 100);
  const whole = Math.floor(cents / 100).toString().replace(/\B(?=(\d{3})+(?!\d))/g, ".");
  const frac = (cents % 100).toString().padStart(2, "0");
  return `${neg && cents ? "-" : ""}${whole},${frac}`;
}

/** "90.00" -> "90,00 €". */
export function euro(value: string | number | null | undefined): string {
  const s = formatMoney(value);
  return s ? `${s} €` : "";
}

/**
 * What the user typed -> decimal string with dot and 2 places, or null when it is no amount.
 * Accepts "90", "90,5", "90.50", "1.234,56", "1 234,56", "€ 90,00", "90,00 €". Empty input -> null.
 */
export function parseMoney(input: string): string | null {
  let s = input.replace(/[€\s ]/g, "");
  if (!s) return null;
  if (s.includes(",")) {
    if (s.indexOf(",") !== s.lastIndexOf(",")) return null;
    s = s.replace(/\./g, "").replace(",", ".");
  }
  if (!/^-?\d+(\.\d{1,2})?$/.test(s)) return null;
  const neg = s.startsWith("-");
  const [whole, frac = ""] = s.replace("-", "").split(".");
  const out = `${whole.replace(/^0+(?=\d)/, "")}.${frac.padEnd(2, "0")}`;
  return neg && Number(out) !== 0 ? `-${out}` : out;
}

/** Sum of decimal strings, exact in cents. */
export function sumMoney(values: (string | null | undefined)[]): string {
  let cents = 0;
  for (const v of values) if (v) cents += Math.round(Number(v) * 100);
  return (cents / 100).toFixed(2);
}

const DATE = /^(\d{4})-(\d{2})-(\d{2})$/;

/** "2026-11-23" -> "23.11.2026"; null or anything else -> "". */
export function formatDate(value: string | null | undefined): string {
  const m = value ? DATE.exec(value.slice(0, 10)) : null;
  return m ? `${m[3]}.${m[2]}.${m[1]}` : "";
}

/** "23.11.2026" or "23.11.26" or "2026-11-23" -> "2026-11-23"; null when it is no real date. */
export function parseDate(input: string): string | null {
  const s = input.trim();
  let y: number, mo: number, d: number;
  let m = DATE.exec(s);
  if (m) [y, mo, d] = [Number(m[1]), Number(m[2]), Number(m[3])];
  else if ((m = /^(\d{1,2})\.(\d{1,2})\.(\d{2}|\d{4})$/.exec(s))) {
    [d, mo, y] = [Number(m[1]), Number(m[2]), Number(m[3])];
    if (y < 100) y += 2000;
  } else return null;
  const date = new Date(Date.UTC(y, mo - 1, d));
  if (date.getUTCFullYear() !== y || date.getUTCMonth() !== mo - 1 || date.getUTCDate() !== d) return null;
  return `${String(y).padStart(4, "0")}-${String(mo).padStart(2, "0")}-${String(d).padStart(2, "0")}`;
}

/** ISO timestamp -> "23.11.2026 14:05" in local time. */
export function formatDateTime(value: string | null | undefined): string {
  if (!value) return "";
  const t = new Date(value);
  if (Number.isNaN(t.getTime())) return "";
  const p = (n: number) => String(n).padStart(2, "0");
  return `${p(t.getDate())}.${p(t.getMonth() + 1)}.${t.getFullYear()} ${p(t.getHours())}:${p(t.getMinutes())}`;
}

/** Today's local date as "YYYY-MM-DD". */
export function today(now: Date = new Date()): string {
  const p = (n: number) => String(n).padStart(2, "0");
  return `${now.getFullYear()}-${p(now.getMonth() + 1)}-${p(now.getDate())}`;
}

/** date + days, both "YYYY-MM-DD". */
export function addDays(date: string, days: number): string {
  const [y, m, d] = date.split("-").map(Number);
  return new Date(Date.UTC(y, m - 1, d + days)).toISOString().slice(0, 10);
}

export function isEmail(value: string): boolean {
  return /^[^\s@]+@[^\s@]+\.[^\s@]+$/.test(value);
}

export function fileSize(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(0)} KB`;
  return `${(bytes / 1024 / 1024).toFixed(1).replace(".", ",")} MB`;
}

export function truncate(text: string, max: number): string {
  return text.length > max ? `${text.slice(0, max - 1)}…` : text;
}

// ---- base64 <-> bytes (PDFs and images travel as base64) ----

export function base64ToBytes(b64: string): Uint8Array {
  const bin = atob(b64);
  const out = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i++) out[i] = bin.charCodeAt(i);
  return out;
}

export function bytesToBase64(bytes: Uint8Array): string {
  let bin = "";
  for (let i = 0; i < bytes.length; i += 0x8000) bin += String.fromCharCode(...bytes.subarray(i, i + 0x8000));
  return btoa(bin);
}
