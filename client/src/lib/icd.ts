// The ICD-10 catalogue ([[code, title, [synonyms…]], …], BMASGPK alphabetical index; same file as the Django app).
// It is a lazily loaded script chunk, not a fetch: the app's CSP allows no fetch of local files (connect-src).

export type IcdEntry = [code: string, title: string, search: string];

let catalog: Promise<IcdEntry[]> | null = null;

export function loadIcd(): Promise<IcdEntry[]> {
  catalog ??= import("../assets/icd10.json?raw").then((m) =>
    (JSON.parse(m.default) as [string, string, string[]?][]).map(
      ([code, title, syns]): IcdEntry => [code, title, `${title}|${(syns ?? []).join("|")}`.toLowerCase()],
    ),
  );
  return catalog;
}

/** Up to 30 hits: codes that start with the query, then titles, then synonyms; chapter F first. */
export function searchIcd(entries: IcdEntry[], query: string): [string, string][] {
  const q = query.trim().toLowerCase();
  if (q.length < 2) return [];
  const byCode: [string, string][] = [], byTitle: [string, string][] = [], bySynonym: [string, string][] = [];
  const words = q.split(/\s+/);
  for (const [code, title, text] of entries) {
    if (code.toLowerCase().startsWith(q)) byCode.push([code, title]);
    else if (words.every((w) => title.toLowerCase().includes(w))) byTitle.push([code, title]);
    else if (words.every((w) => text.includes(w))) bySynonym.push([code, title]);
    if (byCode.length >= 30) break;
  }
  const fFirst = (a: [string, string], b: [string, string]) => Number(b[0][0] === "F") - Number(a[0][0] === "F");
  byTitle.sort(fFirst);
  bySynonym.sort(fFirst);
  return [...byCode, ...byTitle, ...bySynonym].slice(0, 30);
}
