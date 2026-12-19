// Figures about the clients for the Statistiken page, computed on this device from the client and session lists.
import type { Client, Session } from "./api";

export interface ClientFigures {
  total: number;
  running: number;
  closed: number;
  avgUnits: number | null;          // Ø units per client (clients without sessions count as 0)
  avgUnitsClosed: number | null;    // Ø units per closed client
  avgSessions: number | null;       // Ø counting sessions per client
  frequencyClients: number;         // clients with more than 5 sessions
  avgGapDays: number | null;        // Ø days between two sessions, per client first to last, then averaged
  perMonth: number | null;          // the same as sessions per month (30,44 days)
  medianMonthsClosed: number | null; // median therapy length of closed clients with 2+ sessions, in months
}

const DAY = 86400000;
const days = (a: string, b: string) => Math.round((Date.parse(b) - Date.parse(a)) / DAY);
const mean = (xs: number[]) => (xs.length ? xs.reduce((a, b) => a + b, 0) / xs.length : null);

export function median(xs: number[]): number | null {
  if (!xs.length) return null;
  const s = [...xs].sort((a, b) => a - b);
  const m = s.length >> 1;
  return s.length % 2 ? s[m] : (s[m - 1] + s[m]) / 2;
}

export function clientFigures(clients: Client[], sessions: Session[], minSessions = 6): ClientFigures {
  const dates = new Map<string, string[]>();
  for (const s of sessions) (dates.get(s.client_id) ?? dates.set(s.client_id, []).get(s.client_id)!).push(s.date);
  for (const d of dates.values()) d.sort();
  const closed = clients.filter((c) => c.closed);
  const gaps: number[] = [];
  const lengths: number[] = [];
  for (const c of clients) {
    const d = dates.get(c.id) ?? [];
    if (d.length >= minSessions) gaps.push(days(d[0], d[d.length - 1]) / (d.length - 1));
    if (c.closed && d.length >= 2) lengths.push(days(d[0], d[d.length - 1]) / 30.44);
  }
  const avgGapDays = mean(gaps);
  return {
    total: clients.length,
    running: clients.length - closed.length,
    closed: closed.length,
    avgUnits: mean(clients.map((c) => Number(c.unit_total ?? 0))),
    avgUnitsClosed: mean(closed.map((c) => Number(c.unit_total ?? 0))),
    avgSessions: mean(clients.map((c) => c.sitting_count ?? c.session_count ?? 0)),
    frequencyClients: gaps.length,
    avgGapDays,
    perMonth: avgGapDays && avgGapDays > 0 ? 30.44 / avgGapDays : null,
    medianMonthsClosed: median(lengths),
  };
}

/** German number with at most `digits` decimals ("12,5"); null → "–". */
export function num(v: number | null, digits = 1): string {
  return v === null ? "–" : v.toLocaleString("de-AT", { maximumFractionDigits: digits });
}
