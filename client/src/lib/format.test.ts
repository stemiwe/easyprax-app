import { describe, expect, it } from "vitest";
import { addDays, base64ToBytes, bytesToBase64, euro, formatDate, formatDateTime, formatMoney, isEmail, parseDate, parseMoney, sumMoney, today } from "./format";

describe("money", () => {
  it("shows decimal strings with a comma", () => {
    expect(formatMoney("90.00")).toBe("90,00");
    expect(formatMoney("90.5")).toBe("90,50");
    expect(formatMoney("1234.5")).toBe("1.234,50");
    expect(formatMoney("30295")).toBe("30.295,00");
    expect(formatMoney("1234567.8")).toBe("1.234.567,80");
    expect(parseMoney(formatMoney("30295"))).toBe("30295.00");
    expect(formatMoney(0)).toBe("0,00");
    expect(formatMoney("-12.3")).toBe("-12,30");
    expect(formatMoney("")).toBe("");
    expect(formatMoney(null)).toBe("");
    expect(formatMoney("abc")).toBe("");
    expect(euro("90.00")).toBe("90,00 €");
    expect(euro(null)).toBe("");
  });

  it("parses what people type", () => {
    expect(parseMoney("90")).toBe("90.00");
    expect(parseMoney("90,5")).toBe("90.50");
    expect(parseMoney("90,50")).toBe("90.50");
    expect(parseMoney("90.50")).toBe("90.50");
    expect(parseMoney(" 90,00 € ")).toBe("90.00");
    expect(parseMoney("€ 1.234,56")).toBe("1234.56");
    expect(parseMoney("1 234,56")).toBe("1234.56");
    expect(parseMoney("007,1")).toBe("7.10");
    expect(parseMoney("0")).toBe("0.00");
    expect(parseMoney("-5,5")).toBe("-5.50");
  });

  it("refuses what is no amount", () => {
    for (const bad of ["", "  ", "abc", "9,999", "1,2,3", "90,", ",5", "12e3", "90.123"]) expect(parseMoney(bad)).toBeNull();
  });

  it("round-trips", () => {
    for (const v of ["0.00", "0.05", "90.00", "110.10", "1234.56"]) expect(parseMoney(formatMoney(v))).toBe(v);
  });

  it("sums in cents", () => {
    expect(sumMoney(["0.10", "0.20"])).toBe("0.30");
    expect(sumMoney(["90.00", null, "110.50", undefined])).toBe("200.50");
    expect(sumMoney([])).toBe("0.00");
  });
});

describe("dates", () => {
  it("shows dd.mm.yyyy", () => {
    expect(formatDate("2026-11-23")).toBe("23.11.2026");
    expect(formatDate("2026-01-05T10:00:00Z")).toBe("05.01.2026");
    expect(formatDate(null)).toBe("");
    expect(formatDate("")).toBe("");
    expect(formatDate("23.11.2026")).toBe("");
  });

  it("parses German and ISO dates and refuses impossible ones", () => {
    expect(parseDate("23.11.2026")).toBe("2026-11-23");
    expect(parseDate("5.1.26")).toBe("2026-01-05");
    expect(parseDate("2026-11-23")).toBe("2026-11-23");
    expect(parseDate("29.02.2028")).toBe("2028-02-29");
    expect(parseDate("29.02.2026")).toBeNull();
    expect(parseDate("31.04.2026")).toBeNull();
    expect(parseDate("2026-13-01")).toBeNull();
    expect(parseDate("morgen")).toBeNull();
  });

  it("knows today and adds days", () => {
    expect(today(new Date(2026, 10, 3, 23, 59))).toBe("2026-11-03");
    expect(addDays("2026-12-25", 14)).toBe("2027-01-08");
    expect(addDays("2026-03-01", -1)).toBe("2026-02-28");
  });

  it("shows timestamps in local time", () => {
    const local = new Date(2026, 10, 23, 9, 5);
    expect(formatDateTime(local.toISOString())).toBe("23.11.2026 09:05");
    expect(formatDateTime(null)).toBe("");
    expect(formatDateTime("nope")).toBe("");
  });
});

describe("other helpers", () => {
  it("checks e-mail addresses roughly", () => {
    expect(isEmail("nina@example.at")).toBe(true);
    for (const bad of ["nina", "nina@", "@example.at", "nina@example", "ni na@example.at"]) expect(isEmail(bad)).toBe(false);
  });

  it("converts base64 and bytes both ways", () => {
    const bytes = Uint8Array.from({ length: 70000 }, (_, i) => i % 256);
    expect(base64ToBytes(bytesToBase64(bytes))).toEqual(bytes);
    expect(bytesToBase64(new Uint8Array([104, 105]))).toBe("aGk=");
  });
});
