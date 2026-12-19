// Typing helpers for the recovery key (14 groups of 4) and the pairing code (8 groups of 4). Both use Crockford
// Base32: digits and letters without I, L, O, U; the letters people confuse are mapped while typing.
// Checksums are checked by the core (`recovery_key_check`), never here.

export const RECOVERY_GROUPS = 14;
export const PAIRING_GROUPS = 8;
export const GROUP_LENGTH = 4;
const ALPHABET = "0123456789ABCDEFGHJKMNPQRSTVWXYZ";

/** Upper-case, O -> 0, I and L -> 1, everything that is no letter or digit removed. */
export function normalizeKeyText(input: string): string {
  return input
    .toUpperCase()
    .replace(/[^0-9A-Z]/g, "")
    .replace(/O/g, "0")
    .replace(/[IL]/g, "1");
}

/** One group as typed: normalised and cut to 4 characters. */
export function normalizeGroup(input: string): string {
  return normalizeKeyText(input).slice(0, GROUP_LENGTH);
}

/** A pasted key (with or without dashes, spaces, line breaks) cut into groups of 4, at most `count`. */
export function splitGroups(input: string, count: number): string[] {
  const text = normalizeKeyText(input);
  const out: string[] = [];
  for (let i = 0; i < text.length && out.length < count; i += GROUP_LENGTH) out.push(text.slice(i, i + GROUP_LENGTH));
  return out;
}

/** True when the group has 4 characters of the alphabet (U is not in it). */
export function groupLooksValid(group: string): boolean {
  return group.length === GROUP_LENGTH && [...group].every((c) => ALPHABET.includes(c));
}

/** Groups joined the way the core expects them: "ABCD-EFGH-…". */
export function joinGroups(groups: string[]): string {
  return groups.join("-");
}

export function allComplete(groups: string[], count: number): boolean {
  return groups.length === count && groups.every((g) => g.length === GROUP_LENGTH);
}
