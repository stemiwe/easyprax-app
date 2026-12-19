// "Jahr" filter of the invoice and session lists (Stefan 2026-12-08): default = the current year, "" = Alle.
import { today } from "./format";

export const currentYear = (): string => today().slice(0, 4);

/** Years to offer: those present in the data plus the current year, newest first. */
export function yearOptions(dates: string[]): string[] {
  const set = new Set(dates.map((d) => d.slice(0, 4)).filter((y) => /^\d{4}$/.test(y)));
  set.add(currentYear());
  return [...set].sort().reverse();
}

/** Whether a date (YYYY-MM-DD) is in the chosen year ("" = every year). */
export const inYear = (date: string, year: string): boolean => !year || date.startsWith(year);
