import { describe, expect, it } from "vitest";
import { term } from "./term";
import { cleanIcd, fill, unknownVariables } from "./texts";

describe("term()", () => {
  it("leaves texts alone for Klient:in", () => {
    expect(term("Klient:innen", "K")).toBe("Klient:innen");
    expect(term("Klient:in", null)).toBe("Klient:in");
    expect(term("Klient:in", undefined)).toBe("Klient:in");
  });

  it("rewords every form for Patient:in", () => {
    expect(term("Klient:in", "P")).toBe("Patient:in");
    expect(term("Klient:innen", "P")).toBe("Patient:innen");
    expect(term("der Klientin / dem Klienten persönlich mitteilen", "P")).toBe("der Patientin / dem Patienten persönlich mitteilen");
    expect(term("aktive Klient:innen ohne Klient", "P")).toBe("aktive Patient:innen ohne Patient");
    expect(term("Sitzungen", "P")).toBe("Sitzungen");
  });
});

describe("text variables", () => {
  it("finds unknown names in both forms", () => {
    expect(unknownVariables("${anrede}, Rechnung {nummer} ${foo} {bar}")).toEqual(["bar", "foo"]);
    expect(unknownVariables("{bar}", undefined, false)).toEqual([]);
    expect(unknownVariables("ohne Variablen")).toEqual([]);
  });

  it("fills known names and leaves the rest", () => {
    expect(fill("${a} {b} ${c} {{d}}", { a: "1", b: "2", d: "4" })).toBe("1 2 ${c} {{d}}");
    expect(fill("{b}", { b: "2" }, false)).toBe("{b}");
  });

  it("cleans ICD-10 codes like the Django form", () => {
    expect(cleanIcd("f32.1; F41.1 f32.1")).toEqual({ value: "F32.1, F41.1", error: "" });
    expect(cleanIcd("")).toEqual({ value: "", error: "" });
    expect(cleanIcd("F32.1, Depression").error).toContain("„DEPRESSION“ ist kein ICD-10-Code");
  });
});
