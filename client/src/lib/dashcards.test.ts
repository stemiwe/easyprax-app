import { describe, expect, it } from "vitest";
import type { Client, Invoice, Session } from "./api";
import { clientCard, goalSlices, invoiceCard } from "./dashcards";

const c = (id: string, closed = false) => ({ id, closed }) as Client;
const s = (client_id: string, date: string) => ({ client_id, date }) as Session;
const inv = (id: string, o: Partial<Invoice>) => ({ id, locked: true, date: "2026-03-01", is_open: false, is_overdue: false, ...o }) as Invoice;

describe("clientCard", () => {
  it("counts clients with a session this year once", () => {
    const r = clientCard([c("a"), c("b", true), c("c")], [s("a", "2026-01-02"), s("a", "2026-02-02"), s("b", "2026-05-01"), s("c", "2025-05-01"), s("gone", "2026-05-01")], "2026");
    expect(r).toEqual({ thisYear: 2, active: 2, closed: 1, total: 3 });
  });
  it("handles no data", () => expect(clientCard([], [], "2026")).toEqual({ thisYear: 0, active: 0, closed: 0, total: 0 }));
});

describe("invoiceCard", () => {
  it("counts this year's final invoices plus every open one, once", () => {
    const r = invoiceCard([
      inv("1", {}), inv("2", { is_open: true }), inv("3", { is_open: true, is_overdue: true }),
      inv("4", { date: "2025-11-01", is_open: true, is_overdue: true }), inv("5", { date: "2025-01-01" }), inv("6", { locked: false }),
    ], "2026");
    expect(r.thisYear).toBe(3);
    expect([r.paid, r.openNotOverdue, r.overdueCount]).toEqual([1, 1, 2]);
    expect(r.open.length).toBe(3);
    expect(r.overdue.length).toBe(2);
  });
});

describe("goalSlices", () => {
  it("splits done and missing", () => expect(goalSlices(12.5, 50)).toEqual({ done: 12.5, missing: 37.5, percent: 25 }));
  it("shows more than 100 % as full", () => expect(goalSlices(60, 50)).toEqual({ done: 50, missing: 0, percent: 120 }));
  it("handles zero done and no goal", () => {
    expect(goalSlices(0, 10)).toEqual({ done: 0, missing: 10, percent: 0 });
    expect(goalSlices(3, 0)).toEqual({ done: 3, missing: 0, percent: 0 });
  });
});
