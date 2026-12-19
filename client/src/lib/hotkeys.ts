// Hotkeys of the main menu: Alt + a letter of the label, F1 for Hilfe. Pure logic, so it can be tested;
// components/Nav.svelte does the wiring.

const isLetter = (c: string) => /^\p{L}$/u.test(c);

/** For every label the index of the character that is its hotkey (the first letter not yet taken by an earlier
 *  label), or -1 when all its letters are taken. Case-insensitive; labels are given in priority order. */
export function assignKeys(labels: string[]): number[] {
  const taken = new Set<string>();
  return labels.map((label) => {
    const chars = [...label];
    const i = chars.findIndex((c) => isLetter(c) && !taken.has(c.toLowerCase()));
    if (i >= 0) taken.add(chars[i].toLowerCase());
    return i;
  });
}

/** Splits a label around its hotkey character: [before, key, after]; no key = [label, "", ""]. */
export function splitLabel(label: string, index: number): [string, string, string] {
  const chars = [...label];
  if (index < 0 || index >= chars.length) return [label, "", ""];
  return [chars.slice(0, index).join(""), chars[index], chars.slice(index + 1).join("")];
}

export interface KeyLike { key: string; altKey: boolean; ctrlKey: boolean; metaKey: boolean; shiftKey: boolean }

/** The hotkey a key press stands for: a lower-case letter (Alt + letter) or "F1"; null when it is none.
 *  Ctrl or Meta cancel it: on German keyboards AltGr sends Ctrl + Alt (AltGr + E is "€"), and that must still
 *  type. A modal dialog open also cancels it. */
export function hotkeyOf(e: KeyLike, modalOpen: boolean): string | null {
  if (modalOpen || e.ctrlKey || e.metaKey) return null;
  if (e.key === "F1") return e.altKey || e.shiftKey ? null : "F1";
  if (!e.altKey || e.shiftKey || [...e.key].length !== 1 || !isLetter(e.key)) return null;
  return e.key.toLowerCase();
}

/** "Alt + K" for the tooltip. */
export const hint = (char: string): string => `Alt + ${char.toUpperCase()}`;
