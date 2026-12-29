// Goal counters of the optional modules "Supervisionen" and "Ausbildungen" (0.3), for the dashboard cards: pure
// functions on the record lists, so they are tested without a page. Hours and ECTS have two decimals at most;
// sums are made in hundredths, so 1,1 + 2,2 is exactly 3,3.
import type { Supervision, Training } from "./api";
import { formatDate, today } from "./format";
import { formatUnits, unitsHundredths } from "./units";

export type SupervisionPeriod = "year" | "years" | "custom" | "training";

export interface SupervisionPeriodOpts {
  years?: number | null;
  from?: string | null;
  until?: string | null;
  now?: string;
}

export interface SupervisionCount {
  /** Hours counted so far. */
  done: number;
  /** Hours needed; null = no counter was asked for. */
  needed: number | null;
  /** 0–100, for the bar. */
  percent: number;
  reached: boolean;
  /** "12,5 von 50 Stunden" (or "12,5 Stunden" without a goal). */
  label: string;
  /** "in diesem Jahr (2026)" / "während der Ausbildung unter Supervision". */
  period: string;
}

const sum = (values: (number | null | undefined)[]): number => values.reduce<number>((a, v) => a + (v ? unitsHundredths(v) : 0), 0) / 100;
const percentOf = (done: number, needed: number | null): number => (needed && needed > 0 ? Math.max(0, Math.min(100, Math.floor((done / needed) * 100))) : 0);
const hours = (n: number) => `${formatUnits(n)} ${unitsHundredths(n) === 100 ? "Stunde" : "Stunden"}`;

function addYearsIso(iso: string, years: number): string {
  const y = Number(iso.slice(0, 4)) + years;
  const m = Number(iso.slice(5, 7));
  const d = Number(iso.slice(8, 10));
  const lastDay = new Date(Date.UTC(y, m, 0)).getUTCDate();
  return `${String(y).padStart(4, "0")}-${String(m).padStart(2, "0")}-${String(Math.min(d, lastDay)).padStart(2, "0")}`;
}

/** Counts supervision hours over calendar year ("year"), X years ("years"), custom date range ("custom"), or all ("training"). */
export function supervisionCount(
  items: Supervision[],
  needed: number | null,
  period: SupervisionPeriod,
  nowOrOpts: string | SupervisionPeriodOpts = today(),
): SupervisionCount {
  const opts: SupervisionPeriodOpts = typeof nowOrOpts === "string" ? { now: nowOrOpts } : nowOrOpts;
  const now = opts.now ?? today();
  const year = now.slice(0, 4);
  let counted: Supervision[];
  let periodLabel: string;
  if (period === "year") {
    counted = items.filter((s) => s.date.startsWith(year));
    periodLabel = `in diesem Jahr (${year})`;
  } else if (period === "years") {
    const n = Math.max(1, Math.min(20, Math.round(opts.years ?? 5)));
    if (opts.from) {
      const end = addYearsIso(opts.from, n);
      counted = items.filter((s) => s.date >= opts.from! && s.date <= end);
      periodLabel = `${formatDate(opts.from)} – ${formatDate(end)} (${n} ${n === 1 ? "Jahr" : "Jahre"})`;
    } else {
      const endYear = Number(year);
      const startYear = endYear - n + 1;
      const start = `${startYear}-01-01`;
      const end = `${endYear}-12-31`;
      counted = items.filter((s) => s.date >= start && s.date <= end);
      periodLabel = n === 1 ? `in diesem Jahr (${endYear})` : `${startYear}–${endYear} (${n} Jahre)`;
    }
  } else if (period === "custom") {
    const from = opts.from || null;
    const until = opts.until || null;
    counted = items.filter((s) => (!from || s.date >= from) && (!until || s.date <= until));
    if (from && until) periodLabel = `${formatDate(from)} – ${formatDate(until)}`;
    else if (from) periodLabel = `ab ${formatDate(from)}`;
    else if (until) periodLabel = `bis ${formatDate(until)}`;
    else periodLabel = "Eigener Zeitraum";
  } else {
    counted = items;
    periodLabel = "während der Ausbildung unter Supervision";
  }
  const done = sum(counted.map((s) => s.hours));
  const target = needed && needed > 0 ? needed : null;
  return {
    done, needed: target, percent: percentOf(done, target), reached: target !== null && unitsHundredths(done) >= unitsHundredths(target),
    label: target === null ? hours(done) : `${formatUnits(done)} von ${formatUnits(target)} Stunden`,
    period: periodLabel,
  };
}

export interface TrainingCount {
  count: number;
  /** Needed ECTS; null = no counter. */
  needed: number | null;
  until: string | null;
  /** ECTS of the counted trainings. */
  ects: number;
  percent: number;
  reached: boolean;
  /** The due date has passed. */
  expired: boolean;
  /** Whole days until the due date (negative once passed); null without a date. */
  daysLeft: number | null;
  /** "12,5 von 30 ECTS bis 30.06.2027" (or "12,5 ECTS" without a goal). */
  label: string;
  /** "Frist abgelaufen am 30.06.2026: es fehlen 17,5 ECTS" / "Ziel erreicht" / "". */
  state: string;
  /** "ok" | "warn" | "err" | "": the colour of the state. */
  tone: "ok" | "warn" | "err" | "";
}

/** Whole days from `from` to `to` (both YYYY-MM-DD). */
export function daysBetween(from: string, to: string): number {
  return Math.round((Date.parse(`${to}T00:00:00Z`) - Date.parse(`${from}T00:00:00Z`)) / 86400000);
}

/** Trainings dated from `from` (inclusive, empty = all) up to `until` (inclusive) count; goal tracks summed ECTS. */
export function trainingCount(items: Training[], needed: number | null, until: string | null, from: string | null, now: string = today()): TrainingCount {
  const counted = items.filter((t) => (!from || t.date >= from) && (!until || t.date <= until));
  const count = counted.length;
  const ects = sum(counted.map((t) => t.ects));
  const target = needed && needed > 0 ? needed : null;
  const reached = target !== null && unitsHundredths(ects) >= unitsHundredths(target);
  const expired = !!until && now > until;
  const daysLeft = until ? daysBetween(now, until) : null;
  const missing = target !== null ? Math.max(0, unitsHundredths(target) - unitsHundredths(ects)) / 100 : 0;
  const label = target === null ? `${formatUnits(ects)} ECTS` : `${formatUnits(ects)} von ${formatUnits(target)} ECTS${until ? ` bis ${formatDate(until)}` : ""}`;
  let state = "", tone: TrainingCount["tone"] = "";
  if (target !== null) {
    if (reached) { state = "Ziel erreicht"; tone = "ok"; }
    else if (expired) { state = `Frist abgelaufen am ${formatDate(until!)}: es fehlen ${formatUnits(missing)} ECTS`; tone = "err"; }
    else if (daysLeft !== null) { state = daysLeft === 0 ? "Frist endet heute" : `noch ${daysLeft} ${daysLeft === 1 ? "Tag" : "Tage"}`; tone = daysLeft <= 90 ? "warn" : ""; }
  }
  return { count, needed: target, until, ects, percent: percentOf(ects, target), reached, expired, daysLeft, label, state, tone };
}

/** Sum of hours / ECTS of any list, exactly. */
export const sumUnits = sum;

/** The supervisors named so far, for the suggestions in the form: most used first, then alphabetically. */
export function supervisorNames(items: Supervision[]): string[] {
  const used = new Map<string, number>();
  for (const s of items) { const n = s.supervisor.trim(); if (n) used.set(n, (used.get(n) ?? 0) + 1); }
  return [...used.entries()].sort((a, b) => b[1] - a[1] || a[0].localeCompare(b[0], "de")).map(([n]) => n);
}
