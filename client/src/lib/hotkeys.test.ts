import { describe, expect, it } from "vitest";
import { assignKeys, hint, hotkeyOf, splitLabel } from "./hotkeys";

const press = (key: string, o: Partial<{ altKey: boolean; ctrlKey: boolean; metaKey: boolean; shiftKey: boolean }> = {}) =>
  ({ key, altKey: false, ctrlKey: false, metaKey: false, shiftKey: false, ...o });

describe("assignKeys", () => {
  it("uses first letters, then the next free letter", () => {
    const labels = ["Dashboard", "Klient:innen", "Kalender", "Sitzungen", "Rechnungen", "Finanzen", "Einstellungen", "Hilfe", "Supervisionen", "Ausbildungen"];
    const keys = assignKeys(labels).map((i, n) => [...labels[n]][i]);
    expect(keys).toEqual(["D", "K", "a", "S", "R", "F", "E", "H", "u", "b"]);
    expect(new Set(keys.map((k) => k.toLowerCase())).size).toBe(labels.length);
  });
  it("skips taken letters, also case-insensitive and in the middle", () => {
    expect(assignKeys(["Klient:innen", "Patient:innen"]).map((i, n) => [...["Klient:innen", "Patient:innen"][n]][i])).toEqual(["K", "P"]);
    expect(assignKeys(["Sitzungen", "Supervisionen"])).toEqual([0, 1]);
  });
  it("gives -1 when nothing is left", () => {
    expect(assignKeys(["ab", "ba", "ab"])).toEqual([0, 0, -1]);
  });
});

describe("splitLabel", () => {
  it("splits around the key", () => {
    expect(splitLabel("Supervisionen", 1)).toEqual(["S", "u", "pervisionen"]);
    expect(splitLabel("Hilfe", -1)).toEqual(["Hilfe", "", ""]);
  });
});

describe("hotkeyOf", () => {
  it("takes Alt + letter, ignoring case", () => {
    expect(hotkeyOf(press("k", { altKey: true }), false)).toBe("k");
    expect(hotkeyOf(press("K", { altKey: true }), false)).toBe("k");
  });
  it("ignores plain letters, Shift and non-letters", () => {
    expect(hotkeyOf(press("k"), false)).toBeNull();
    expect(hotkeyOf(press("k", { altKey: true, shiftKey: true }), false)).toBeNull();
    expect(hotkeyOf(press("ArrowLeft", { altKey: true }), false)).toBeNull();
    expect(hotkeyOf(press("1", { altKey: true }), false)).toBeNull();
  });
  it("leaves AltGr (Ctrl + Alt) and Meta alone", () => {
    expect(hotkeyOf(press("€", { altKey: true, ctrlKey: true }), false)).toBeNull();
    expect(hotkeyOf(press("e", { altKey: true, ctrlKey: true }), false)).toBeNull();
    expect(hotkeyOf(press("k", { altKey: true, metaKey: true }), false)).toBeNull();
  });
  it("does nothing while a modal dialog is open", () => {
    expect(hotkeyOf(press("k", { altKey: true }), true)).toBeNull();
    expect(hotkeyOf(press("F1"), true)).toBeNull();
  });
  it("F1 is Hilfe", () => {
    expect(hotkeyOf(press("F1"), false)).toBe("F1");
    expect(hotkeyOf(press("F1", { ctrlKey: true }), false)).toBeNull();
  });
});

describe("hint", () => {
  it("reads Alt + K", () => expect(hint("k")).toBe("Alt + K"));
});
