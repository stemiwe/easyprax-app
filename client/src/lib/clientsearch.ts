// Type-to-filter for client pickers (Stefan 2026-12-14): every word typed must be the start of the first name,
// last name or Kürzel (case and accents ignored); with one word, matches inside a name count too, after those.
import type { Client } from "./api";

export type Pickable = Pick<Client, "id" | "first_name" | "last_name" | "kuerzel"> & { closed?: boolean };

const fold = (s: string) => s.normalize("NFD").replace(/[̀-ͯ]/g, "").toLowerCase();

export function clientLabel(c: Pickable): string {
  return `${c.last_name} ${c.first_name}`.trim();
}

export function filterClients<T extends Pickable>(clients: T[], query: string): T[] {
  const words = fold(query).split(/\s+/).filter(Boolean);
  if (!words.length) return clients;
  const parts = (c: T) => [c.first_name, c.last_name, c.kuerzel].map((p) => fold(p ?? "")).flatMap((p) => [p, ...p.split(/[\s-]+/)]);
  const starts: T[] = [], inside: T[] = [];
  for (const c of clients) {
    const ps = parts(c);
    if (words.every((w) => ps.some((p) => p.startsWith(w)))) starts.push(c);
    else if (words.every((w) => ps.some((p) => p.includes(w)))) inside.push(c);
  }
  return [...starts, ...inside];
}
