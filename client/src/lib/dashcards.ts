// Figures for the cards at the top of the dashboard (Stefan 2026-12-17): pure functions, tested without a page.
import type { Client, Invoice, Session } from "./api";

export interface ClientCard {
  /** Clients with a session in the calendar year. */
  thisYear: number;
  active: number;
  closed: number;
  total: number;
}

export function clientCard(clients: Client[], sessions: Session[], year: string): ClientCard {
  const seen = new Set(sessions.filter((s) => s.date.startsWith(`${year}-`)).map((s) => s.client_id));
  const known = new Set(clients.map((c) => c.id));
  const closed = clients.filter((c) => c.closed).length;
  return { thisYear: [...seen].filter((id) => known.has(id)).length, active: clients.length - closed, closed, total: clients.length };
}

export interface InvoiceCard {
  /** Final invoices dated in the calendar year. */
  thisYear: number;
  thisYearItems: Invoice[];
  open: Invoice[];
  overdue: Invoice[];
  /** Pie: this year's final invoices plus every invoice still open, each counted once. */
  paid: number;
  openNotOverdue: number;
  overdueCount: number;
}

export function invoiceCard(invoices: Invoice[], year: string): InvoiceCard {
  const open = invoices.filter((i) => i.is_open);
  const overdue = open.filter((i) => i.is_overdue);
  const mine = invoices.filter((i) => i.locked && i.date.startsWith(`${year}-`));
  const pool = new Map([...mine, ...open].map((i) => [i.id, i]));
  const all = [...pool.values()];
  return {
    thisYear: mine.length, thisYearItems: mine, open, overdue,
    paid: all.filter((i) => !i.is_open).length,
    openNotOverdue: all.filter((i) => i.is_open && !i.is_overdue).length,
    overdueCount: all.filter((i) => i.is_overdue).length,
  };
}

/** Done / still missing for a goal pie; over 100 % shows a full pie (nothing missing). */
export function goalSlices(done: number, needed: number): { done: number; missing: number; percent: number } {
  const target = needed > 0 ? needed : 0;
  return { done: Math.min(Math.max(done, 0), target || done), missing: Math.max(target - done, 0), percent: target > 0 ? Math.round((done / target) * 100) : 0 };
}
