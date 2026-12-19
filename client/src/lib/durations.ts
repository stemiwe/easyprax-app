// Session lengths to choose from (Einstellungen → Sitzungen → Sitzungsdauer). Without any, 1–4 units of the practice's
// minutes per unit are offered, as before durations existed.
import type { SessionDuration } from "./api";
import { unitsLabel } from "./units";

export interface DurationChoice { units: number; minutes: number }

export function durationChoices(durations: SessionDuration[], minutesPerUnit: number): DurationChoice[] {
  if (durations.length) return durations.map((d) => ({ units: d.units, minutes: d.minutes }));
  return [1, 2, 3, 4].map((u) => ({ units: u, minutes: u * minutesPerUnit }));
}

export function durationLabel(c: DurationChoice): string {
  return `${unitsLabel(c.units)} (${c.minutes} Minuten)`;
}
