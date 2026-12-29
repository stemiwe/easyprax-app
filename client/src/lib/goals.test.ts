import { describe, expect, it } from "vitest";
import type { Supervision, Training } from "./api";
import { daysBetween, supervisionCount, supervisorNames, trainingCount } from "./goals";

const sup = (date: string, hours: number, supervisor = "Dr. Beispiel"): Supervision => ({ id: date + hours, supervisor, date, hours, session_id: null, created_at: "", updated_at: "" });
const tr = (date: string, ects: number | null = null): Training => ({ id: date, title: "Kurs", date, remarks: "", ects, files: [], created_at: "", updated_at: "" });

describe("supervisionCount", () => {
  const items = [sup("2026-03-01", 1.1), sup("2026-05-01", 2.2), sup("2025-11-01", 10)];
  it("counts the calendar year", () => {
    const c = supervisionCount(items, 50, "year", "2026-12-17");
    expect(c.done).toBe(3.3);
    expect(c.label).toBe("3,3 von 50 Stunden");
    expect(c.percent).toBe(6);
    expect(c.reached).toBe(false);
  });
  it("counts everything during the training", () => {
    const c = supervisionCount(items, 13.3, "training", "2026-12-17");
    expect(c.done).toBe(13.3);
    expect(c.reached).toBe(true);
    expect(c.percent).toBe(100);
  });
  it("without a goal there is no bar", () => {
    const c = supervisionCount(items, null, "year", "2026-12-17");
    expect(c.needed).toBeNull();
    expect(c.percent).toBe(0);
    expect(c.label).toBe("3,3 Stunden");
    expect(supervisionCount([sup("2026-01-01", 1)], null, "year", "2026-12-17").label).toBe("1 Stunde");
  });
  it("caps the bar at 100", () => expect(supervisionCount([sup("2026-01-01", 30)], 10, "year", "2026-02-01").percent).toBe(100));
  it("counts X rolling calendar years and X years from a start date", () => {
    const many = [sup("2021-06-01", 5), sup("2022-03-01", 4), sup("2025-11-01", 10), sup("2026-05-01", 2.5)];
    const rolling = supervisionCount(many, 20, "years", { years: 5, now: "2026-12-17" });
    expect(rolling.done).toBe(16.5);
    expect(rolling.period).toBe("2022–2026 (5 Jahre)");
    const fromStart = supervisionCount(many, 20, "years", { years: 2, from: "2025-01-01", now: "2026-12-17" });
    expect(fromStart.done).toBe(12.5);
    expect(fromStart.period).toBe("01.01.2025 – 01.01.2027 (2 Jahre)");
  });
  it("counts a custom date range", () => {
    const custom = supervisionCount(items, 15, "custom", { from: "2025-10-01", until: "2026-04-01", now: "2026-12-17" });
    expect(custom.done).toBe(11.1);
    expect(custom.period).toBe("01.10.2025 – 01.04.2026");
  });
});

describe("trainingCount", () => {
  const items = [tr("2026-01-10", 6), tr("2026-06-01", 4.5), tr("2026-11-01"), tr("2027-03-01", 3)];
  it("counts summed ECTS from the start date up to the due date", () => {
    const c = trainingCount(items, 10, "2026-12-31", "2026-03-01", "2026-12-17");
    expect(c.count).toBe(2);
    expect(c.ects).toBe(4.5);
    expect(c.percent).toBe(45);
    expect(c.label).toBe("4,5 von 10 ECTS bis 31.12.2026");
    expect(c.expired).toBe(false);
    expect(c.daysLeft).toBe(14);
    expect(c.state).toBe("noch 14 Tage");
    expect(c.tone).toBe("warn");
  });
  it("says clearly when the date has passed with missing ECTS", () => {
    const c = trainingCount(items, 15, "2026-12-31", null, "2027-01-02");
    expect(c.count).toBe(3);
    expect(c.ects).toBe(10.5);
    expect(c.expired).toBe(true);
    expect(c.state).toBe("Frist abgelaufen am 31.12.2026: es fehlen 4,5 ECTS");
    expect(c.tone).toBe("err");
  });
  it("reached stays reached after the date", () => {
    const c = trainingCount(items, 10.5, "2026-12-31", null, "2027-05-01");
    expect(c.reached).toBe(true);
    expect(c.tone).toBe("ok");
  });
  it("no goal: just the ECTS and count", () => {
    const c = trainingCount(items, null, null, null, "2026-12-17");
    expect(c.label).toBe("13,5 ECTS");
    expect(c.ects).toBe(13.5);
    expect(c.state).toBe("");
  });
  it("counts days", () => expect(daysBetween("2026-12-17", "2026-12-18")).toBe(1));
});

describe("supervisorNames", () => {
  it("most used first", () => expect(supervisorNames([sup("2026-01-01", 1, "B"), sup("2026-01-02", 1, "A"), sup("2026-01-03", 1, "B"), sup("2026-01-04", 1, " ")])).toEqual(["B", "A"]));
});
