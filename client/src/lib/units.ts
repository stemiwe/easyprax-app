// Units (Einheiten) with up to two decimals (Stefan 2026-12-08: 1,5 and 1,25 must be possible). The core sends a
// whole number as an integer (2) and anything else as a decimal number (1.5); the UI shows a German comma.

/** Hundredths, so no float noise: 1.1 → 110. */
export function unitsHundredths(units: number): number {
  return Math.round(units * 100);
}

/** True for a number of units with at most two decimals (no float noise like 1.1000000001 counts as more). */
export function hasTwoPlaces(units: number): boolean {
  return Number.isFinite(units) && Math.abs(units * 100 - Math.round(units * 100)) < 1e-6;
}

/** 2 → "2", 1.5 → "1,5", 1.25 → "1,25"; null/undefined → "". */
export function formatUnits(units: number | null | undefined): string {
  if (units === null || units === undefined || !Number.isFinite(units)) return "";
  const h = unitsHundredths(units);
  const sign = h < 0 ? "-" : "";
  const abs = Math.abs(h);
  const whole = Math.floor(abs / 100);
  const frac = abs % 100;
  if (frac === 0) return `${sign}${whole}`;
  return `${sign}${whole},${frac % 10 === 0 ? String(frac / 10) : String(frac).padStart(2, "0")}`;
}

/** "1,5", "1.25", " 2 " → number; "" → null; anything else (also a third decimal or a sign) → NaN. */
export function parseUnits(text: string): number | null {
  const t = text.trim().replace(",", ".");
  if (!t) return null;
  if (!/^\d+(\.\d{1,2})?$/.test(t)) return NaN;
  return unitsHundredths(Number(t)) / 100;
}

/** "1 Einheit", "1,5 Einheiten", "2 Einheiten". */
export function unitsLabel(units: number): string {
  return `${formatUnits(units)} ${unitsHundredths(units) === 100 ? "Einheit" : "Einheiten"}`;
}

/** cents × units, rounded to whole cents half up (as the core): 90 € × 1,25 = 112,50 €. */
export function timesUnits(cents: number, units: number): number {
  const product = cents * unitsHundredths(units);
  return Math.sign(product) * Math.floor((Math.abs(product) + 50) / 100);
}

/** Minutes for these units at `perUnit` minutes a unit, rounded half up. */
export function unitsMinutes(units: number, perUnit: number): number {
  return Math.floor((unitsHundredths(units) * perUnit + 50) / 100);
}
