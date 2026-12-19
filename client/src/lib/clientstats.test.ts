import { describe, expect, it } from "vitest";
import type { Client, Session } from "./api";
import { clientFigures, median, num } from "./clientstats";

const cl = (id: string, closed: boolean, unit_total: number, sitting_count: number) => ({ id, closed, unit_total, sitting_count }) as unknown as Client;
const se = (client_id: string, date: string) => ({ client_id, date }) as unknown as Session;

describe("clientFigures", () => {
  it("counts, averages and frequency", () => {
    const sessions = ["01", "08", "15", "22", "29"].map((d) => se("a", `2026-01-${d}`)).concat(se("a", "2026-02-05"), se("b", "2026-01-01"), se("b", "2026-03-01"));
    const f = clientFigures([cl("a", true, 6, 6), cl("b", false, 2, 2)], sessions);
    expect(f).toMatchObject({ total: 2, running: 1, closed: 1, avgUnits: 4, avgUnitsClosed: 6, avgSessions: 4, frequencyClients: 1, avgGapDays: 7 });
    expect(f.perMonth).toBeCloseTo(30.44 / 7);
    expect(f.medianMonthsClosed).toBeCloseTo(35 / 30.44);
  });
  it("is empty-safe", () => {
    const f = clientFigures([], []);
    expect(f.avgUnits).toBeNull();
    expect(f.perMonth).toBeNull();
  });
  it("median and format", () => {
    expect(median([3, 1, 2])).toBe(2);
    expect(median([1, 2, 3, 4])).toBe(2.5);
    expect(num(12.5)).toBe("12,5");
    expect(num(null)).toBe("–");
  });
});
