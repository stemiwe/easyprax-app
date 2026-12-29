import { describe, expect, it } from "vitest";
import { rowSignature, type OrderedRow } from "./ordered";

const row: OrderedRow = { text: "Feld", counts: true, key: "", invoice_text: "", diag: false, title: "", sit: true, pub: false, req: false, nrows: 12 };

describe("rowSignature", () => {
  it("changes when only the rows count changes", () => {
    expect(rowSignature({ ...row, nrows: 20 }, 1)).not.toBe(rowSignature(row, 1));
  });
  it("treats a cleared rows input like the default", () => {
    expect(rowSignature({ ...row, nrows: null }, 1)).toBe(rowSignature(row, 1));
  });
  it("changes with the position", () => {
    expect(rowSignature(row, 2)).not.toBe(rowSignature(row, 1));
  });
  it("changes when fieldType, optionsText, or fee changes", () => {
    expect(rowSignature({ ...row, fieldType: "select" }, 1)).not.toBe(rowSignature(row, 1));
    expect(rowSignature({ ...row, fieldType: "select", optionsText: "A\nB" }, 1)).not.toBe(rowSignature({ ...row, fieldType: "select", optionsText: "A" }, 1));
    expect(rowSignature({ ...row, fee: "85,00" }, 1)).not.toBe(rowSignature(row, 1));
  });
});
