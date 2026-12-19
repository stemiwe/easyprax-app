import { describe, expect, it } from "vitest";
import { PAIRING_GROUPS, RECOVERY_GROUPS, allComplete, groupLooksValid, joinGroups, normalizeGroup, normalizeKeyText, splitGroups } from "./recovery";

describe("recovery key input", () => {
  it("normalises what is typed", () => {
    expect(normalizeKeyText("ab-cd ef\ngh")).toBe("ABCDEFGH");
    expect(normalizeKeyText("o0Il")).toBe("0011");
    expect(normalizeKeyText("  7x.k_9  ")).toBe("7XK9");
    expect(normalizeGroup("abcde")).toBe("ABCD");
    expect(normalizeGroup("a-b")).toBe("AB");
  });

  it("spreads a pasted key over the groups", () => {
    const key = Array.from({ length: RECOVERY_GROUPS }, (_, i) => `A${String(i).padStart(2, "0")}Z`);
    expect(splitGroups(key.join("-"), RECOVERY_GROUPS)).toEqual(key);
    expect(splitGroups(key.join(" ").toLowerCase(), RECOVERY_GROUPS)).toEqual(key);
    expect(splitGroups(key.join(""), RECOVERY_GROUPS)).toEqual(key);
    expect(splitGroups(`${key.join("-")}-EXTRA`, RECOVERY_GROUPS)).toHaveLength(RECOVERY_GROUPS);
    expect(splitGroups("ABCD-EF", PAIRING_GROUPS)).toEqual(["ABCD", "EF"]);
    expect(splitGroups("", 14)).toEqual([]);
  });

  it("knows the alphabet (no U; I, L, O are mapped before)", () => {
    expect(groupLooksValid("7XK9")).toBe(true);
    expect(groupLooksValid("7XU9")).toBe(false);
    expect(groupLooksValid("7XK")).toBe(false);
    expect(groupLooksValid(normalizeGroup("oIl0"))).toBe(true);
  });

  it("joins and checks completeness", () => {
    expect(joinGroups(["ABCD", "EFGH"])).toBe("ABCD-EFGH");
    expect(allComplete(["ABCD", "EFGH"], 2)).toBe(true);
    expect(allComplete(["ABCD", "EFG"], 2)).toBe(false);
    expect(allComplete(["ABCD"], 2)).toBe(false);
  });
});
