import { describe, expect, it } from "vitest";
import { extractWordBefore, isTriggerChar } from "./autocorrect";

describe("autocorrect helpers", () => {
  it("recognises space and sentence punctuation as triggers", () => {
    for (const ch of [" ", "\n", ".", ",", ";", ":", "!", "?", ")"]) {
      expect(isTriggerChar(ch)).toBe(true);
    }
    for (const ch of ["a", "ä", "-", "", "ab"]) {
      expect(isTriggerChar(ch)).toBe(false);
    }
  });

  it("extracts trailing alphabetic words and skips variables or mid-token punctuation", () => {
    expect(extractWordBefore("udn ", 3)).toEqual({ word: "udn", start: 0, end: 3 });
    expect(extractWordBefore("Hallo nciht.", 11)).toEqual({ word: "nciht", start: 6, end: 11 });
    expect(extractWordBefore("„THerapie ", 9)).toEqual({ word: "THerapie", start: 1, end: 9 });
    expect(extractWordBefore("${datum} ", 7)).toBeNull();
    expect(extractWordBefore("Klient:in ", 9)).toBeNull();
    expect(extractWordBefore("a ", 1)).toBeNull();
  });
});
