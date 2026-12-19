import { describe, expect, it } from "vitest";
import { currentYear, inYear, yearOptions } from "./year";

describe("year filter", () => {
  it("offers data years plus the current one, newest first", () => {
    const cur = Number(currentYear());
    expect(yearOptions(["2019-03-01", "2021-12-31", "2019-05-05", "x"])).toEqual([String(cur), "2021", "2019"].sort().reverse());
    expect(yearOptions([])).toEqual([currentYear()]);
  });
  it("matches by year, empty = all", () => {
    expect(inYear("2024-05-01", "2024")).toBe(true);
    expect(inYear("2024-05-01", "2023")).toBe(false);
    expect(inYear("2024-05-01", "")).toBe(true);
  });
});
