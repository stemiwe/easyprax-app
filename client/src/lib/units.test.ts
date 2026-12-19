import { describe, expect, it } from "vitest";
import { formatUnits, hasTwoPlaces, parseUnits, timesUnits, unitsLabel, unitsMinutes } from "./units";
import { kindLabel } from "./kinds";

describe("units", () => {
  it("shows a German comma without trailing zeros", () => {
    expect(formatUnits(2)).toBe("2");
    expect(formatUnits(1.5)).toBe("1,5");
    expect(formatUnits(1.25)).toBe("1,25");
    expect(formatUnits(0.05)).toBe("0,05");
    expect(formatUnits(1.1)).toBe("1,1");
    expect(formatUnits(null)).toBe("");
    expect(unitsLabel(1)).toBe("1 Einheit");
    expect(unitsLabel(1.5)).toBe("1,5 Einheiten");
  });
  it("parses comma and point decimals", () => {
    expect(parseUnits("1,5")).toBe(1.5);
    expect(parseUnits("1.25")).toBe(1.25);
    expect(parseUnits(" 2 ")).toBe(2);
    expect(parseUnits("")).toBeNull();
    for (const bad of ["1,255", "-1", "x", "1,", ",5"]) expect(parseUnits(bad)).toBeNaN();
    expect(parseUnits(formatUnits(1.25))).toBe(1.25);
    expect(hasTwoPlaces(1.1) && hasTwoPlaces(2) && !hasTwoPlaces(1.255)).toBe(true);
  });
  it("multiplies like the core", () => {
    expect(timesUnits(9000, 1.5)).toBe(13500);
    expect(timesUnits(9000, 1.25)).toBe(11250);
    expect(timesUnits(8550, 1.25)).toBe(10688);
    expect(unitsMinutes(1.25, 50)).toBe(63);
  });
});

describe("kindLabel", () => {
  it("prefers the label, else the first line of the name", () => {
    expect(kindLabel({ name: "Psychotherapie\n(Einzel)", label: "PT" })).toBe("PT");
    expect(kindLabel({ name: "Psychotherapie\n(Einzel)", label: "" })).toBe("Psychotherapie");
    expect(kindLabel({ name: "Erstgespräch" })).toBe("Erstgespräch");
    expect(kindLabel(null)).toBe("");
  });
});
